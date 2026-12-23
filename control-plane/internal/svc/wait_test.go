package svc

import (
	"bytes"
	"context"
	"errors"
	"net/http"
	"strings"
	"testing"
	"time"
)

// fakeStart simulates a starting service on a clock that only sleep advances.
type fakeStart struct {
	elapsed  time.Duration
	answerAt time.Duration // HTTP answers 401 from here on; 0 means never
	code     int           // status answered before answerAt; 0 means refused
	state    func(time.Duration) (ServiceState, error)
	out      bytes.Buffer
}

func (f *fakeStart) wait(ctx context.Context) error {
	origin := time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
	return serviceWait{
		probe: func(context.Context) (int, error) {
			if f.answerAt > 0 && f.elapsed >= f.answerAt {
				return http.StatusUnauthorized, nil
			}
			if f.code != 0 {
				return f.code, nil
			}
			return 0, errors.New("connection refused")
		},
		state: func(context.Context) (ServiceState, error) { return f.state(f.elapsed) },
		now:   func() time.Time { return origin.Add(f.elapsed) },
		sleep: func(ctx context.Context, d time.Duration) error {
			f.elapsed += d
			return ctx.Err()
		},
		out:  &f.out,
		url:  "http://127.0.0.1:8080/api/session",
		hint: "look here",
	}.run(ctx)
}

func inState(name string, running bool) func(time.Duration) (ServiceState, error) {
	return func(time.Duration) (ServiceState, error) {
		return ServiceState{Installed: true, Running: running, State: name}, nil
	}
}

func TestServiceWaitReturnsWhenHTTPAnswers(t *testing.T) {
	for _, tc := range []struct {
		name     string
		answerAt time.Duration
		state    func(time.Duration) (ServiceState, error)
		progress bool
	}{
		{"normal start", 900 * time.Millisecond, inState("running", true), false},
		{"long first start", 10 * time.Minute, inState("running", true), true},
		{"still start pending", time.Minute, inState("start_pending", false), true},
		{"unreadable state within the start timeout", 10 * time.Second,
			func(time.Duration) (ServiceState, error) { return ServiceState{}, errors.New("sc failed") }, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := &fakeStart{answerAt: tc.answerAt, state: tc.state}
			if err := f.wait(context.Background()); err != nil {
				t.Fatalf("wait: %v", err)
			}
			if f.elapsed < tc.answerAt || f.elapsed > tc.answerAt+probeInterval {
				t.Fatalf("returned at %s, HTTP answered at %s", f.elapsed, tc.answerAt)
			}
			lines := strings.Count(f.out.String(), "\n")
			if !tc.progress {
				if lines != 0 {
					t.Fatalf("unexpected output: %q", f.out.String())
				}
				return
			}
			most := int(tc.answerAt/progressInterval) + 1
			if lines < 1 || lines > most || !strings.Contains(f.out.String(), "Still waiting") {
				t.Fatalf("progress = %d lines, want 1..%d: %q", lines, most, f.out.String())
			}
		})
	}
}

func TestServiceWaitFails(t *testing.T) {
	stopsAt := func(at time.Duration, name string) func(time.Duration) (ServiceState, error) {
		return func(elapsed time.Duration) (ServiceState, error) {
			if elapsed < at {
				return ServiceState{Installed: true, Running: true, State: "running"}, nil
			}
			return ServiceState{Installed: true, State: name}, nil
		}
	}
	unreadable := func(time.Duration) (ServiceState, error) { return ServiceState{}, errors.New("sc failed") }
	const refused = "did not answer HTTP 401 at http://127.0.0.1:8080/api/session"
	for _, tc := range []struct {
		name  string
		code  int
		state func(time.Duration) (ServiceState, error)
		at    time.Duration
		want  []string
	}{
		{"fails to start", 0, stopsAt(0, "stopped"), 0, []string{refused, "service is stopped", "connection refused"}},
		{"stops during a long start", 0, stopsAt(time.Minute, "stopped"), time.Minute, []string{refused, "service is stopped"}},
		{"systemd auto-restart", 0, stopsAt(0, "activating"), 0, []string{refused, "service is activating"}},
		{"unreadable state", 0, unreadable, serviceStartTimeout, []string{refused, "within 20s", "connection refused"}},
		{"unreadable state, wrong status", http.StatusOK, unreadable, serviceStartTimeout, []string{"answered HTTP 200", "expected 401"}},
		{"limit with the service running", 0, inState("running", true), serviceStartLimit,
			[]string{refused, "within 30m0s", "still running and may still be preparing the database", "look here", "connection refused"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := &fakeStart{code: tc.code, state: tc.state}
			err := f.wait(context.Background())
			if err == nil {
				t.Fatal("wait succeeded")
			}
			if f.elapsed < tc.at || f.elapsed > tc.at+stateInterval+probeInterval {
				t.Fatalf("failed at %s, want about %s: %v", f.elapsed, tc.at, err)
			}
			for _, want := range tc.want {
				if !strings.Contains(err.Error(), want) {
					t.Errorf("error %q lacks %q", err, want)
				}
			}
			if tc.at < serviceStartLimit && strings.Contains(err.Error(), "preparing the database") {
				t.Errorf("error blames the database: %q", err)
			}
		})
	}
}

func TestServiceWaitHonorsCancellation(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	f := &fakeStart{state: inState("running", true)}
	if err := f.wait(ctx); !errors.Is(err, context.Canceled) {
		t.Fatalf("err = %v, want canceled", err)
	}
}

func TestStartHintSaysWhereToLook(t *testing.T) {
	for windows, want := range map[bool]string{true: "controld status", false: "journalctl -u sql-audit-platform"} {
		if got := startHint(windows); !strings.Contains(got, want) || !strings.Contains(got, "deploy-and-rollback.md") {
			t.Errorf("startHint(%v) = %q, want %q and the guide", windows, got, want)
		}
	}
}
