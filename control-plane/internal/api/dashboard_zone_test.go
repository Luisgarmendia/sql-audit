package api_test

import (
	"context"
	"net/http"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/api"
)

// The dashboard days follow the saved platform zone, Tegucigalpa when unset,
// and a change applies to the next request.
func TestDashboardFollowsPlatformZone(t *testing.T) {
	now := time.Date(2026, 3, 8, 12, 0, 0, 0, time.UTC)
	h, st := newTestHandler(t, api.WithClock(func() time.Time { return now }))
	for _, tc := range []struct {
		zone, from, to, lastT, lastEnd string
	}{
		{"", "2026-02-07T06:00:00Z", "2026-03-09T06:00:00Z", "2026-03-08T06:00:00Z", "2026-03-09T06:00:00Z"},
		{"America/New_York", "2026-02-07T05:00:00Z", "2026-03-09T04:00:00Z", "2026-03-08T05:00:00Z", "2026-03-09T04:00:00Z"},
		{"Asia/Kolkata", "2026-02-06T18:30:00Z", "2026-03-08T18:30:00Z", "2026-03-07T18:30:00Z", "2026-03-08T18:30:00Z"},
	} {
		t.Run("zone "+tc.zone, func(t *testing.T) {
			if tc.zone != "" {
				if err := st.SaveTimeZone(context.Background(), tc.zone); err != nil {
					t.Fatal(err)
				}
			}
			w := alarmReq(h, "GET", "/api/dashboard?range=30d", "")
			if w.Code != http.StatusOK {
				t.Fatalf("status = %d body=%s", w.Code, w.Body)
			}
			body := decode[dashBody](t, w)
			last := body.Series[len(body.Series)-1]
			if body.Range.From != tc.from || body.Range.To != tc.to || body.Range.BucketSeconds != 86400 ||
				len(body.Series) != 30 || last["t"] != tc.lastT || last["end"] != tc.lastEnd {
				t.Errorf("range = %+v, %d buckets, last = %v", body.Range, len(body.Series), last)
			}
		})
	}
}
