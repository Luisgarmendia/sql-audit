package store

import (
	"context"
	"fmt"
	"strings"
	"testing"
	"time"
)

func partStmt(s string) *string { return &s }

// insertPart stores one audit event of the split-statement tests.
func insertPart(t *testing.T, s *Store, id, session string, at time.Time, seq uint64, stmt *string) Event {
	t.Helper()
	e := Event{
		ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server",
		Category: "dml", Action: "SELECT", Principal: "p", Success: true, Severity: "info",
		SessionID: session, SequenceNo: seq, Raw: "{}", Statement: stmt,
	}
	if err := s.Insert(context.Background(), e); err != nil {
		t.Fatalf("insert %s: %v", id, err)
	}
	return e
}

// fullPart is a statement that filled its audit record, so another part follows.
func fullPart(s string) *string { return partStmt(s + strings.Repeat(" ", statementRecordChars)) }

func insertGroupPart(t *testing.T, s *Store, id string, at time.Time, n int) Event {
	t.Helper()
	e := Event{ID: id, OccurredAt: at, ReceivedAt: at, InstanceID: "i1", Engine: "sql_server", Category: "dml",
		Action: "SELECT", Principal: "p", Success: true, Severity: "info", SessionID: "s1", SequenceNo: uint64(n),
		Raw: fmt.Sprintf(`{"sequence_group_id":"0a","sequence_number":%d}`, n), Statement: partStmt("line")}
	if err := s.Insert(context.Background(), e); err != nil {
		t.Fatal(err)
	}
	return e
}

func partIDs(parts EventParts) string {
	ids := make([]string, len(parts.Parts))
	for i, p := range parts.Parts {
		ids[i] = p.ID
	}
	return strings.Join(ids, ",")
}

func TestEventPartsGroupContiguousSessionEvents(t *testing.T) {
	ctx := context.Background()
	t0 := time.Date(2026, 4, 1, 10, 0, 0, 0, time.UTC)
	t1 := t0.Add(time.Second)
	s := openAlarmStore(t)
	insertPart(t, s, "a", "s1", t0, 1, fullPart("SELECT *"))
	b := insertPart(t, s, "b", "s1", t0, 2, fullPart("FROM t"))
	insertPart(t, s, "c", "s1", t0, 3, partStmt("WHERE x = 1"))
	d := insertPart(t, s, "d", "s1", t1, 4, partStmt("other time"))
	e := insertPart(t, s, "e", "s1", t0, 5, partStmt("after the break"))
	insertPart(t, s, "x", "s2", t0, 6, partStmt("other session"))
	single := insertPart(t, s, "z", "s9", t0, 7, partStmt("single"))

	tests := []struct {
		name     string
		event    Event
		wantIDs  string
		wantJoin string
	}{
		{"split run", b, "a,b,c", *fullPart("SELECT *") + *fullPart("FROM t") + "WHERE x = 1"},
		{"different time", d, "d", "other time"},
		{"non-contiguous", e, "e", "after the break"},
		{"single part", single, "z", "single"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, err := s.EventParts(ctx, tt.event)
			if err != nil {
				t.Fatal(err)
			}
			if ids := partIDs(got); ids != tt.wantIDs {
				t.Fatalf("parts = %s, want %s", ids, tt.wantIDs)
			}
			if got.JoinedStatement != tt.wantJoin {
				t.Fatalf("joined = %q, want %q", got.JoinedStatement, tt.wantJoin)
			}
			marked := 0
			for _, p := range got.Parts {
				if p.IsThis {
					marked++
					if p.ID != tt.event.ID {
						t.Fatalf("is_this on %s, want %s", p.ID, tt.event.ID)
					}
				}
			}
			if marked != 1 {
				t.Fatalf("is_this count = %d, want 1", marked)
			}
		})
	}
}

func TestEventPartsNilStatementJoinsEmpty(t *testing.T) {
	s := openAlarmStore(t)
	at := time.Date(2026, 4, 1, 10, 0, 0, 0, time.UTC)
	e := insertPart(t, s, "n1", "s1", at, 1, nil)
	got, err := s.EventParts(context.Background(), e)
	if err != nil {
		t.Fatal(err)
	}
	if len(got.Parts) != 1 || got.JoinedStatement != "" || got.Parts[0].Statement != nil {
		t.Fatalf("parts = %+v joined %q", got.Parts, got.JoinedStatement)
	}
}

func TestEventPartsBounds(t *testing.T) {
	ctx := context.Background()
	at := time.Date(2026, 4, 1, 10, 0, 0, 0, time.UTC)
	t.Run("part count", func(t *testing.T) {
		s := openAlarmStore(t)
		var target Event
		for i := 1; i <= 70; i++ {
			e := insertGroupPart(t, s, fmt.Sprintf("p%d", i), at, i)
			if i == 35 {
				target = e
			}
		}
		got, err := s.EventParts(ctx, target)
		if err != nil {
			t.Fatal(err)
		}
		if len(got.Parts) > MaxStatementParts {
			t.Fatalf("parts = %d, want at most %d", len(got.Parts), MaxStatementParts)
		}
		if len(got.Parts) != MaxStatementParts {
			t.Fatalf("parts = %d, want %d around the target", len(got.Parts), MaxStatementParts)
		}
	})
	t.Run("joined bytes", func(t *testing.T) {
		s := openAlarmStore(t)
		long := strings.Repeat("x", 4096)
		var target Event
		for i := 1; i <= 64; i++ {
			e := insertPart(t, s, fmt.Sprintf("q%d", i), "s1", at, uint64(i), partStmt(long))
			if i == 32 {
				target = e
			}
		}
		got, err := s.EventParts(ctx, target)
		if err != nil {
			t.Fatal(err)
		}
		if len(got.JoinedStatement) > MaxJoinedStatementBytes {
			t.Fatalf("joined = %d bytes, want at most %d", len(got.JoinedStatement), MaxJoinedStatementBytes)
		}
		marked := false
		for _, p := range got.Parts {
			marked = marked || p.IsThis
		}
		if !marked {
			t.Fatal("the bounded window dropped the target part")
		}
	})
}

func TestSplitPartIDs(t *testing.T) {
	ctx := context.Background()
	t0 := time.Date(2026, 4, 1, 10, 0, 0, 0, time.UTC)
	t1 := t0.Add(time.Second)
	s := openAlarmStore(t)
	a := insertPart(t, s, "a", "s1", t0, 1, fullPart("one"))
	b := insertPart(t, s, "b", "s1", t0, 2, partStmt("two"))
	c := insertPart(t, s, "c", "s1", t1, 3, partStmt("other time"))
	d := insertPart(t, s, "d", "s2", t0, 4, partStmt("other session"))

	got, err := s.SplitPartIDs(ctx, []Event{a, b, c, d})
	if err != nil {
		t.Fatal(err)
	}
	if !got[a.ID] || !got[b.ID] || got[c.ID] || got[d.ID] {
		t.Fatalf("split ids = %v, want a and b only", got)
	}
	empty, err := s.SplitPartIDs(ctx, nil)
	if err != nil || len(empty) != 0 {
		t.Fatalf("empty page = %v, %v", empty, err)
	}
}

func TestSplitPartIDsLargePage(t *testing.T) {
	ctx := context.Background()
	base := time.Date(2026, 4, 1, 10, 0, 0, 0, time.UTC)
	s := openAlarmStore(t)
	events := make([]Event, 0, 1002)
	for i := 1; i <= 1000; i++ {
		e := insertPart(t, s, fmt.Sprintf("single-%04d", i), "s1", base.Add(time.Duration(i)*time.Second), uint64(i), partStmt("single"))
		events = append(events, e)
	}
	splitAt := base.Add(2000 * time.Second)
	a := insertPart(t, s, "split-a", "s1", splitAt, 2001, fullPart("one"))
	b := insertPart(t, s, "split-b", "s1", splitAt, 2002, partStmt("two"))
	events = append(events, a, b)

	got, err := s.SplitPartIDs(ctx, events)
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 2 || !got[a.ID] || !got[b.ID] {
		t.Fatalf("split ids = %v, want only split-a and split-b", got)
	}
}
