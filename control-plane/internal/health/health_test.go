package health_test

import (
	"strings"
	"testing"
	"time"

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

var evalNow = time.Date(2026, 5, 1, 12, 0, 0, 0, time.UTC)

func TestEvaluateOffline(t *testing.T) {
	lagging := []store.AuditHealth{with(func(a *store.AuditHealth) { a.LagSeconds = ptr(int64(99999)) })}
	tests := []struct {
		name     string
		audits   []store.AuditHealth
		lastSeen time.Time
		status   string
		codes    []string
		message  string
	}{
		{"online ok", []store.AuditHealth{started()}, evalNow.Add(-time.Minute), health.StatusOK, nil, ""},
		{"offline 4 min keeps previous logic", lagging, evalNow.Add(-4 * time.Minute), health.StatusOK, nil, ""},
		{"exactly 5 min is not offline yet", lagging, evalNow.Add(-5 * time.Minute), health.StatusOK, nil, ""},
		{"offline 6 min is critical", lagging, evalNow.Add(-6 * time.Minute), health.StatusCritical, []string{"agent_offline"}, "Agente sin reportar desde hace 6 min"},
		{"offline 6.9 min truncates to whole minutes", lagging, evalNow.Add(-6*time.Minute - 59*time.Second), health.StatusCritical, []string{"agent_offline"}, "Agente sin reportar desde hace 6 min"},
		{"offline without health report is still critical", nil, evalNow.Add(-10 * time.Minute), health.StatusCritical, []string{"agent_offline"}, "Agente sin reportar desde hace 10 min"},
		{"offline keeps other critical reasons after offline", []store.AuditHealth{with(func(a *store.AuditHealth) { a.Enabled = ptr(false) })}, evalNow.Add(-6 * time.Minute), health.StatusCritical, []string{"agent_offline", "audit_disabled"}, "Agente sin reportar desde hace 6 min"},
		{"never sent a heartbeat is unknown", nil, time.Time{}, health.StatusUnknown, []string{"no_data"}, ""},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			r := health.Evaluate(tc.audits, tc.lastSeen, evalNow, nil)
			if r.Status != tc.status || strings.Join(codes(r), ",") != strings.Join(tc.codes, ",") {
				t.Fatalf("got %q %v, want %q %v", r.Status, codes(r), tc.status, tc.codes)
			}
			if tc.message != "" && r.Reasons[0].Message != tc.message {
				t.Fatalf("message = %q, want %q", r.Reasons[0].Message, tc.message)
			}
		})
	}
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
			lastSeen := evalNow
			if !tc.online {
				lastSeen = evalNow.Add(-3 * time.Minute)
			}
			r := health.Evaluate(tc.audits, lastSeen, evalNow, nil)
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
	r := health.Evaluate([]store.AuditHealth{with(func(a *store.AuditHealth) { a.DiskFreeBytes = ptr(gb); a.DiskTotalBytes = ptr(4 * gb) })}, evalNow, evalNow, nil)
	if len(r.Reasons) != 1 || r.Reasons[0].Path != started().Path {
		t.Fatalf("reasons = %+v, want one with the audit path", r.Reasons)
	}
	if !strings.Contains(r.Reasons[0].Message, "25 %") {
		t.Fatalf("message %q lacks the percentage when the total is known", r.Reasons[0].Message)
	}
	r = health.Evaluate([]store.AuditHealth{with(func(a *store.AuditHealth) { a.DiskFreeBytes = ptr(gb) })}, evalNow, evalNow, nil)
	if strings.Contains(r.Reasons[0].Message, "%") {
		t.Fatalf("message %q has a percentage without a total", r.Reasons[0].Message)
	}
	if u := health.Evaluate(nil, evalNow, evalNow, nil); u.Reasons[0].Message != "sin datos de salud" {
		t.Fatalf("unknown message = %q", u.Reasons[0].Message)
	}
}

func TestEvaluateAuditNotice(t *testing.T) {
	notice := "1 registro de auditoría ilegible en D:\\a\\x.sqlaudit; se continuó leyendo el resto"
	onlyNotice := with(func(a *store.AuditHealth) { a.Notice = notice })
	r := health.Evaluate([]store.AuditHealth{onlyNotice}, evalNow, evalNow, nil)
	if r.Status != health.StatusWarn || strings.Join(codes(r), ",") != "audit_notice" {
		t.Fatalf("got %q %v, want warn [audit_notice]", r.Status, codes(r))
	}
	got, ok := reasonByCode(r, health.CodeAuditNotice)
	if !ok || got.Message != "Aviso de lectura de auditoría: "+notice || got.Path != onlyNotice.Path {
		t.Fatalf("notice reason = %+v (found %v), want localized prefix and audit path", got, ok)
	}
	if _, ok := reasonByCode(r, health.CodeReadError); ok {
		t.Fatal("an informational notice must not produce read_error")
	}

	if r := health.Evaluate([]store.AuditHealth{with(func(a *store.AuditHealth) { a.Notice = "" })}, evalNow, evalNow, nil); r.Status != health.StatusOK {
		t.Fatalf("empty notice = %q %v, want ok without reasons", r.Status, codes(r))
	}

	// A real read error and a notice coexist with distinct codes and messages.
	n := int32(33224)
	both := with(func(a *store.AuditHealth) {
		a.Notice = notice
		a.LastErrorCode = &n
		a.LastErrorMessage = ptr("boom")
	})
	r = health.Evaluate([]store.AuditHealth{both}, evalNow, evalNow, nil)
	if r.Status != health.StatusCritical || strings.Join(codes(r), ",") != "read_error,audit_notice" {
		t.Fatalf("got %q %v, want critical [read_error audit_notice]", r.Status, codes(r))
	}
	readErr, _ := reasonByCode(r, health.CodeReadError)
	if strings.Contains(readErr.Message, notice) || readErr.Message != "Error al leer los archivos de auditoría (código 33224: boom)" {
		t.Fatalf("read_error message = %q, want only the real error details", readErr.Message)
	}
	noticeReason, _ := reasonByCode(r, health.CodeAuditNotice)
	if noticeReason.Message != "Aviso de lectura de auditoría: "+notice || noticeReason.Path != both.Path {
		t.Fatalf("notice reason = %+v, want independent localized notice", noticeReason)
	}
}

func TestEvaluateErrorCodeZeroWithoutMessageIsNoError(t *testing.T) {
	r := health.Evaluate([]store.AuditHealth{with(func(a *store.AuditHealth) { a.LastErrorCode = ptr(int32(0)); a.LastErrorMessage = ptr("") })}, evalNow, evalNow, nil)
	if r.Status != health.StatusOK {
		t.Fatalf("status = %q, want ok (%+v)", r.Status, r.Reasons)
	}
	r = health.Evaluate([]store.AuditHealth{with(func(a *store.AuditHealth) { a.LastErrorCode = ptr(int32(0)); a.LastErrorMessage = ptr("boom") })}, evalNow, evalNow, nil)
	if r.Status != health.StatusCritical {
		t.Fatalf("code 0 with a message must stay critical, got %q", r.Status)
	}
}
