package archive

import (
	"compress/gzip"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// ReadEvents calls fn with every event of a day (or late segment) file, in
// file order, streaming the gzip so memory stays bounded. Callers verify the
// file first.
func ReadEvents(dest, day string, segment int, fn func(store.Event) error) error {
	gzPath, _, _ := Paths(dest, day, segment)
	f, err := os.Open(gzPath)
	if err != nil {
		return err
	}
	defer f.Close()
	zr, err := gzip.NewReader(f)
	if err != nil {
		return fmt.Errorf("open gzip: %w", err)
	}
	dec := json.NewDecoder(zr)
	for {
		var r record
		if err := dec.Decode(&r); err == io.EOF {
			return nil
		} else if err != nil {
			return fmt.Errorf("read archived event: %w", err)
		}
		e, err := r.event()
		if err != nil {
			return err
		}
		if err := fn(e); err != nil {
			return err
		}
	}
}

func (r record) event() (store.Event, error) {
	occ, err := time.Parse(eventTimeLayout, r.OccurredAt)
	if err != nil {
		return store.Event{}, fmt.Errorf("archived event %s: occurred_at: %w", r.ID, err)
	}
	rec, err := time.Parse(eventTimeLayout, r.ReceivedAt)
	if err != nil {
		return store.Event{}, fmt.Errorf("archived event %s: received_at: %w", r.ID, err)
	}
	return store.Event{
		ID: r.ID, OccurredAt: occ, ReceivedAt: rec, InstanceID: r.InstanceID, DatabaseName: r.DatabaseName, Engine: r.Engine,
		Category: r.Category, Action: r.Action, Principal: r.Principal, ClientHost: r.ClientHost, ObjectName: r.ObjectName,
		Success: r.Success, Severity: r.Severity, SessionID: r.SessionID, SequenceNo: r.SequenceNo, Raw: r.Raw,
		ApplicationName: r.ApplicationName, Statement: r.Statement,
	}, nil
}
