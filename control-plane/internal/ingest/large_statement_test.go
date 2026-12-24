package ingest_test

import (
	"context"
	"encoding/json"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/store"
)

// A full audit record of three-byte characters is stored, listed, searched and
// shown whole.
func TestLargestStatementIsAcceptedEndToEnd(t *testing.T) {
	ctx := context.Background()
	c, st := setup(t)
	statement := strings.Repeat("漢", 3988) + " needleatend"
	raw, err := json.Marshal(map[string]any{"statement": statement})
	if err != nil {
		t.Fatal(err)
	}
	e := ev("big", 1)
	e.Statement, e.Raw = &statement, string(raw)
	stream, err := c.ReportEvents(ctx)
	if err != nil {
		t.Fatal(err)
	}
	if err := stream.Send(e); err != nil {
		t.Fatal(err)
	}
	if sum, err := stream.CloseAndRecv(); err != nil || sum.Accepted != 1 || sum.Rejected != 0 {
		t.Fatalf("summary %v err %v", sum, err)
	}
	found, total, err := st.QueryEvents(ctx, store.EventFilter{StatementQuery: "needleatend", Limit: 10})
	if err != nil || total != 1 || len(found) != 1 || found[0].Statement == nil || *found[0].Statement != statement {
		t.Fatalf("search: total %d err %v", total, err)
	}
	parts, err := st.EventParts(ctx, found[0])
	if err != nil || parts.JoinedStatement != statement {
		t.Fatalf("joined %d bytes, want %d: %v", len(parts.JoinedStatement), len(statement), err)
	}
}
