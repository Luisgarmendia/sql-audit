package health_test

import (
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/health"
	"github.com/sqlaudit/control-plane/internal/store"
)

func ptr[T any](v T) *T { return &v }

const (
	mb = int64(1) << 20
	gb = int64(1) << 30
)

func started() store.AuditHealth {
	return store.AuditHealth{Path: "D:\\a\\*.sqlaudit", Enabled: ptr(true), StatusDesc: ptr("STARTED")}
}

func with(f func(a *store.AuditHealth)) store.AuditHealth {
	a := started()
	f(&a)
	return a
}

func codes(r health.Result) []string {
	var out []string
	for _, x := range r.Reasons {
		out = append(out, x.Code)
	}
	return out
}

func TestEvaluate(t *testing.T) {
	tests := []struct {
		name   string
		audits []store.AuditHealth
		online bool
		status string
		codes  []string
	}{
		{"no audits is unknown", nil, true, health.StatusUnknown, []string{"no_data"}},
		{"healthy audit", []store.AuditHealth{started()}, true, health.StatusOK, nil},
		{"unmeasured fields are ok", []store.AuditHealth{{Path: "p"}}, true, health.StatusOK, nil},
		{"audit disabled is critical", []store.AuditHealth{with(func(a *store.AuditHealth) { a.Enabled = ptr(false) })}, true, health.StatusCritical, []string{"audit_disabled"}},
		{"disabled and stopped reports disabled once", []store.AuditHealth{with(func(a *store.AuditHealth) { a.Enabled = ptr(false); a.StatusDesc = ptr("STOPPED") })}, true, health.StatusCritical, []string{"audit_disabled"}},
		{"status not started is critical", []store.AuditHealth{with(func(a *store.AuditHealth) { a.StatusDesc = ptr("FAILED") })}, true, health.StatusCritical, []string{"audit_stopped"}},
		{"status compare ignores case", []store.AuditHealth{with(func(a *store.AuditHealth) { a.StatusDesc = ptr("started") })}, true, health.StatusOK, nil},
		{"read error code is critical", []store.AuditHealth{with(func(a *store.AuditHealth) { a.LastErrorCode = ptr(int32(33224)) })}, true, health.StatusCritical, []string{"read_error"}},
		{"read error message is critical", []store.AuditHealth{with(func(a *store.AuditHealth) { a.LastErrorMessage = ptr("boom") })}, true, health.StatusCritical, []string{"read_error"}},
		{"lag at 15 min is ok", []store.AuditHealth{with(func(a *store.AuditHealth) { a.LagSeconds = ptr(int64(900)) })}, true, health.StatusOK, nil},
		{"lag over 15 min warns", []store.AuditHealth{with(func(a *store.AuditHealth) { a.LagSeconds = ptr(int64(901)) })}, true, health.StatusWarn, []string{"lag"}},
		{"lag at 60 min still warns", []store.AuditHealth{with(func(a *store.AuditHealth) { a.LagSeconds = ptr(int64(3600)) })}, true, health.StatusWarn, []string{"lag"}},
		{"lag over 60 min is critical", []store.AuditHealth{with(func(a *store.AuditHealth) { a.LagSeconds = ptr(int64(3601)) })}, true, health.StatusCritical, []string{"lag"}},
		{"offline agent ignores lag", []store.AuditHealth{with(func(a *store.AuditHealth) { a.LagSeconds = ptr(int64(99999)) })}, false, health.StatusOK, nil},
		{"offline agent keeps critical states", []store.AuditHealth{with(func(a *store.AuditHealth) { a.Enabled = ptr(false) })}, false, health.StatusCritical, []string{"audit_disabled"}},
		{"disk at 2 GB is ok", []store.AuditHealth{with(func(a *store.AuditHealth) { a.DiskFreeBytes = ptr(2 * gb) })}, true, health.StatusOK, nil},
		{"disk under 2 GB warns", []store.AuditHealth{with(func(a *store.AuditHealth) { a.DiskFreeBytes = ptr(2*gb - 1) })}, true, health.StatusWarn, []string{"disk_low"}},
		{"disk at 512 MB warns", []store.AuditHealth{with(func(a *store.AuditHealth) { a.DiskFreeBytes = ptr(512 * mb) })}, true, health.StatusWarn, []string{"disk_low"}},
		{"disk under 512 MB is critical", []store.AuditHealth{with(func(a *store.AuditHealth) { a.DiskFreeBytes = ptr(512*mb - 1) })}, true, health.StatusCritical, []string{"disk_low"}},
		{"disk low applies offline", []store.AuditHealth{with(func(a *store.AuditHealth) { a.DiskFreeBytes = ptr(mb) })}, false, health.StatusCritical, []string{"disk_low"}},
		{"multiple reasons worst first", []store.AuditHealth{with(func(a *store.AuditHealth) { a.LagSeconds = ptr(int64(1000)); a.DiskFreeBytes = ptr(mb) })}, true, health.StatusCritical, []string{"disk_low", "lag"}},
		{"worst across audits", []store.AuditHealth{with(func(a *store.AuditHealth) { a.LagSeconds = ptr(int64(1000)) }), with(func(a *store.AuditHealth) { a.Path = "E:\\b"; a.Enabled = ptr(false) })}, true, health.StatusCritical, []string{"audit_disabled", "lag"}},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			r := health.Evaluate(tc.audits, tc.online)
			if r.Status != tc.status {
				t.Fatalf("status = %q, want %q (%+v)", r.Status, tc.status, r.Reasons)
			}
			got := codes(r)
			if strings.Join(got, ",") != strings.Join(tc.codes, ",") {
				t.Fatalf("codes = %v, want %v", got, tc.codes)
			}
			for _, x := range r.Reasons {
				if x.Message == "" {
					t.Fatalf("reason %q has no message", x.Code)
				}
			}
		})
	}
}

func TestEvaluateReasonDetails(t *testing.T) {
	r := health.Evaluate([]store.AuditHealth{with(func(a *store.AuditHealth) { a.DiskFreeBytes = ptr(gb); a.DiskTotalBytes = ptr(4 * gb) })}, true)
	if len(r.Reasons) != 1 || r.Reasons[0].Path != started().Path {
		t.Fatalf("reasons = %+v, want one with the audit path", r.Reasons)
	}
	if !strings.Contains(r.Reasons[0].Message, "25 %") {
		t.Fatalf("message %q lacks the percentage when the total is known", r.Reasons[0].Message)
	}
	r = health.Evaluate([]store.AuditHealth{with(func(a *store.AuditHealth) { a.DiskFreeBytes = ptr(gb) })}, true)
	if strings.Contains(r.Reasons[0].Message, "%") {
		t.Fatalf("message %q has a percentage without a total", r.Reasons[0].Message)
	}
	if u := health.Evaluate(nil, true); u.Reasons[0].Message != "sin datos de salud" {
		t.Fatalf("unknown message = %q", u.Reasons[0].Message)
	}
}

func TestEvaluateErrorCodeZeroWithoutMessageIsNoError(t *testing.T) {
	r := health.Evaluate([]store.AuditHealth{with(func(a *store.AuditHealth) { a.LastErrorCode = ptr(int32(0)); a.LastErrorMessage = ptr("") })}, true)
	if r.Status != health.StatusOK {
		t.Fatalf("status = %q, want ok (%+v)", r.Status, r.Reasons)
	}
	r = health.Evaluate([]store.AuditHealth{with(func(a *store.AuditHealth) { a.LastErrorCode = ptr(int32(0)); a.LastErrorMessage = ptr("boom") })}, true)
	if r.Status != health.StatusCritical {
		t.Fatalf("code 0 with a message must stay critical, got %q", r.Status)
	}
}
