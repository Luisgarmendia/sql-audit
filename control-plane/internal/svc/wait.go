package svc

import (
	"context"
	"fmt"
	"io"
	"net/http"
	"time"
)

const (
	// serviceStartLimit bounds the wait while the service stays running:
	// database migrations run before controld listens.
	serviceStartLimit = 30 * time.Minute
	stateInterval     = 2 * time.Second
	progressInterval  = 30 * time.Second
)

// serviceWait waits for a just-started service to answer HTTP 401.
type serviceWait struct {
	probe     func(context.Context) (int, error)
	state     func(context.Context) (ServiceState, error)
	now       func() time.Time
	sleep     func(context.Context, time.Duration) error
	out       io.Writer
	url, hint string
}

// run fails as soon as the service is no longer running. Past
// serviceStartTimeout it keeps waiting, up to serviceStartLimit, only while the
// service manager confirms that it is running.
func (w serviceWait) run(ctx context.Context) error {
	start := w.now()
	var nextState time.Duration
	nextProgress := serviceStartTimeout
	var state ServiceState
	var stateErr error
	for {
		code, err := w.probe(ctx)
		if err == nil && code == http.StatusUnauthorized {
			return nil
		}
		elapsed := w.now().Sub(start)
		if elapsed >= nextState {
			state, stateErr = w.state(ctx)
			nextState = elapsed + stateInterval
		}
		alive := stateErr == nil && (state.Running || state.State == "start_pending")
		switch {
		case ctx.Err() != nil:
			return fmt.Errorf("wait for service at %s: %w", w.url, ctx.Err())
		case stateErr == nil && !alive:
			return fmt.Errorf("service is %s: %w", state.State, w.unanswered(code, err, elapsed))
		case !alive && elapsed >= serviceStartTimeout:
			return w.unanswered(code, err, serviceStartTimeout)
		case elapsed >= serviceStartLimit:
			return fmt.Errorf("the service is still running and may still be preparing the database; %s: %w",
				w.hint, w.unanswered(code, err, serviceStartLimit))
		case elapsed >= nextProgress:
			fmt.Fprintf(w.out, "Still waiting for the service to answer (%s elapsed); it may be preparing the database.\n",
				elapsed.Round(time.Second))
			nextProgress = elapsed + progressInterval
		}
		if err := w.sleep(ctx, probeInterval); err != nil {
			return fmt.Errorf("wait for service at %s: %w", w.url, err)
		}
	}
}

func (w serviceWait) unanswered(code int, err error, within time.Duration) error {
	within = within.Round(time.Second)
	if err != nil {
		return fmt.Errorf("service did not answer HTTP 401 at %s within %s: %w", w.url, within, err)
	}
	return fmt.Errorf("service answered HTTP %d at %s, expected 401 within %s", code, w.url, within)
}

// startHint says where to look when the start limit expires. The Windows
// service writes no log file, so it points at the state command.
func startHint(windows bool) string {
	look := "check `journalctl -u sql-audit-platform`"
	if windows {
		look = "check `controld status`"
	}
	return look + " and see \"First start after an upgrade\" in docs/operations/deploy-and-rollback.md"
}
