package store_test

import (
	"context"
	"errors"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func decision(scope, subject, status, comment string) store.ReportDecision {
	return store.ReportDecision{
		Scope: scope, Subject: subject, Status: status, Comment: comment, Author: "admin",
	}
}

func TestReportDecisionsCRUD(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()

	first, err := s.CreateReportDecision(ctx, decision("principal", "alice", "revisado", "  looks fine  "))
	if err != nil {
		t.Fatalf("create first: %v", err)
	}
	if first.ID == "" || first.CreatedAt.IsZero() {
		t.Fatalf("created decision = %+v, want id and created_at", first)
	}
	if first.Comment != "looks fine" {
		t.Fatalf("comment = %q, want trimmed", first.Comment)
	}

	rangeFrom := time.Date(2026, 2, 1, 0, 0, 0, 0, time.UTC)
	rangeTo := rangeFrom.Add(24 * time.Hour)
	second, err := s.CreateReportDecision(ctx, store.ReportDecision{
		Scope: "principal", Subject: "alice", Status: "requiere_accion",
		Comment: "review the failed logins", Author: "admin",
		RangeFrom: &rangeFrom, RangeTo: &rangeTo,
	})
	if err != nil {
		t.Fatalf("create second: %v", err)
	}
	if _, err := s.CreateReportDecision(ctx, decision("instance", "i1", "justificado", "")); err != nil {
		t.Fatalf("create instance: %v", err)
	}

	latest, err := s.LatestReportDecision(ctx, "principal", "alice")
	if err != nil || latest == nil || latest.ID != second.ID {
		t.Fatalf("latest = %+v, %v, want %s", latest, err, second.ID)
	}
	if latest.RangeFrom == nil || !latest.RangeFrom.Equal(rangeFrom) || latest.RangeTo == nil || !latest.RangeTo.Equal(rangeTo) {
		t.Fatalf("latest range = %v..%v, want %v..%v", latest.RangeFrom, latest.RangeTo, rangeFrom, rangeTo)
	}
	if none, err := s.LatestReportDecision(ctx, "principal", "nobody"); err != nil || none != nil {
		t.Fatalf("latest unknown = %+v, %v, want nil", none, err)
	}

	items, total, err := s.ListReportDecisions(ctx, store.ReportDecisionFilter{Scope: "principal", Subject: "alice"})
	if err != nil || total != 2 || len(items) != 2 {
		t.Fatalf("list principal = %d/%d, %v", len(items), total, err)
	}
	if items[0].ID != second.ID {
		t.Fatalf("list order = %s first, want newest %s", items[0].ID, second.ID)
	}

	pending, total, err := s.ListReportDecisions(ctx, store.ReportDecisionFilter{Pending: true})
	if err != nil || total != 1 || len(pending) != 1 || pending[0].ID != second.ID {
		t.Fatalf("pending = %+v (%d), %v, want only %s", pending, total, err, second.ID)
	}
	if _, err := s.CreateReportDecision(ctx, decision("principal", "alice", "justificado", "later")); err != nil {
		t.Fatalf("create third: %v", err)
	}
	pending, total, err = s.ListReportDecisions(ctx, store.ReportDecisionFilter{Pending: true})
	if err != nil || total != 0 || len(pending) != 0 {
		t.Fatalf("pending after resolving = %+v (%d), %v, want empty", pending, total, err)
	}

	filtered, total, err := s.ListReportDecisions(ctx, store.ReportDecisionFilter{Status: "justificado"})
	if err != nil || total != 2 || len(filtered) != 2 {
		t.Fatalf("status filter = %d/%d, %v", len(filtered), total, err)
	}

	if err := s.DeleteReportDecision(ctx, first.ID); err != nil {
		t.Fatalf("delete: %v", err)
	}
	if err := s.DeleteReportDecision(ctx, first.ID); !errors.Is(err, store.ErrReportDecisionNotFound) {
		t.Fatalf("delete again = %v, want not found", err)
	}
}

func TestReportDecisionValidation(t *testing.T) {
	s, _ := openTemp(t)
	ctx := context.Background()
	from := time.Date(2026, 2, 2, 0, 0, 0, 0, time.UTC)
	to := from.Add(-time.Hour)
	tests := []struct {
		name string
		d    store.ReportDecision
	}{
		{"missing scope", store.ReportDecision{Subject: "alice", Status: "revisado"}},
		{"bad scope", decision("database", "alice", "revisado", "")},
		{"missing subject", decision("principal", "  ", "revisado", "")},
		{"bad status", decision("principal", "alice", "open", "")},
		{"long comment", decision("principal", "alice", "revisado", strings.Repeat("x", store.MaxReportDecisionComment+1))},
		{"missing author", store.ReportDecision{Scope: "principal", Subject: "alice", Status: "revisado"}},
		{"reversed range", store.ReportDecision{Scope: "principal", Subject: "alice", Status: "revisado", Author: "admin", RangeFrom: &from, RangeTo: &to}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if _, err := s.CreateReportDecision(ctx, tt.d); !errors.Is(err, store.ErrInvalidReportDecision) {
				t.Fatalf("create = %v, want ErrInvalidReportDecision", err)
			}
		})
	}
	before, total, err := s.ListReportDecisions(ctx, store.ReportDecisionFilter{})
	if err != nil || total != 0 || len(before) != 0 {
		t.Fatalf("invalid creates left data: %+v %d %v", before, total, err)
	}
}
