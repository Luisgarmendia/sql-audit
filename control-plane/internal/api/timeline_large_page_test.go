package api_test

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func TestTimelineLargePageReturns200(t *testing.T) {
	h, st := newTestHandler(t)
	base := time.Now().UTC().Truncate(time.Second).Add(-2 * time.Hour)
	for i := 0; i < 1005; i++ {
		at := base.Add(time.Duration(i) * time.Second)
		db, obj := "db1", "dbo.t"
		host := "1.2.3.4"
		if err := st.Insert(context.Background(), store.Event{
			ID: fmt.Sprintf("large-%04d", i), OccurredAt: at, ReceivedAt: at,
			InstanceID: "inst1", DatabaseName: &db, Engine: "sql_server", Category: "dml",
			Action: "SELECT", Principal: "alice", ClientHost: &host, ObjectName: &obj,
			Success: true, Severity: "info", SessionID: "s1", SequenceNo: uint64(i + 1), Raw: "{}",
		}); err != nil {
			t.Fatal(err)
		}
	}
	for _, tc := range []struct {
		limit, wantLen int
	}{
		{500, 500},
		{999, 999},
		{1000, 1000},
		{5000, 1000},
	} {
		t.Run(fmt.Sprintf("limit %d", tc.limit), func(t *testing.T) {
			r := httptest.NewRequest(http.MethodGet, fmt.Sprintf("/api/timeline?principal=alice&limit=%d", tc.limit), nil)
			r.Host = "127.0.0.1:8080"
			r.Header.Set("Authorization", "Bearer "+testAdminToken)
			w := httptest.NewRecorder()
			h.ServeHTTP(w, r)
			if w.Code != http.StatusOK {
				t.Fatalf("status = %d, body %s", w.Code, w.Body)
			}
			page := decode[struct {
				Items []map[string]any `json:"items"`
				Total int              `json:"total"`
				Trunc bool             `json:"truncated"`
			}](t, w)
			if len(page.Items) != tc.wantLen || page.Total != 1005 || !page.Trunc {
				t.Fatalf("len=%d total=%d truncated=%v, want len %d total 1005 truncated true",
					len(page.Items), page.Total, page.Trunc, tc.wantLen)
			}
			if _, ok := page.Items[0]["split_part"]; !ok {
				t.Fatalf("timeline item missing split_part: %v", page.Items[0])
			}
			if page.Items[0]["id"] != "large-0000" {
				t.Fatalf("first item = %v, want large-0000", page.Items[0]["id"])
			}
		})
	}
}
