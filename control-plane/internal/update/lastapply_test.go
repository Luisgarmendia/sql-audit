package update

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func writeSetupLog(t *testing.T, content string) string {
	t.Helper()
	dir := t.TempDir()
	if err := os.MkdirAll(filepath.Join(dir, "logs"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "logs", SetupLogName), []byte(content), 0o644); err != nil {
		t.Fatal(err)
	}
	return dir
}

func TestReadLastApply(t *testing.T) {
	loc := time.FixedZone("UTC-3", -3*3600)
	tests := []struct {
		name string
		log  string
		want *LastApply
	}{
		{
			name: "ok result",
			log: "2026-12-18 11:55:50 [INFO] ===== SQL Audit Platform Setup =====\r\n" +
				"2026-12-18 11:55:57 [OK] result: success\r\n",
			want: &LastApply{Result: "ok", At: "2026-12-18T14:55:57Z"},
		},
		{
			name: "failed result carries the last failure reason",
			log: "2026-12-18 11:55:55 [FAIL] cannot copy a.exe -> b.exe: os error 5\n" +
				"2026-12-18 11:55:56 [FAIL] cannot copy C:\\x\\sql-audit-desktop.exe to C:\\y\\sql-audit-desktop.exe: El proceso no tiene acceso (os error 32)\n" +
				"2026-12-18 11:55:57 [FAIL] result: failed\n",
			want: &LastApply{Result: "failed", At: "2026-12-18T14:55:57Z",
				Error: "cannot copy C:\\x\\sql-audit-desktop.exe to C:\\y\\sql-audit-desktop.exe: El proceso no tiene acceso (os error 32)"},
		},
		{
			name: "only the last run counts",
			log: "2026-12-17 10:00:00 [FAIL] boom\n2026-12-17 10:00:01 [FAIL] result: failed\n" +
				"2026-12-18 11:00:00 [OK] copied x\n2026-12-18 11:00:05 [OK] result: success\n",
			want: &LastApply{Result: "ok", At: "2026-12-18T14:00:05Z"},
		},
		{
			name: "failed without a reason line",
			log:  "2026-12-18 11:55:57 [FAIL] result: failed\n",
			want: &LastApply{Result: "failed", At: "2026-12-18T14:55:57Z", Error: "installer failed"},
		},
		{
			name: "older installer without a result line",
			log:  "2026-12-18 11:55:50 [INFO] ===== Setup =====\n2026-12-18 11:55:51 [OK] copied a\n",
			want: nil,
		},
		{
			name: "garbage",
			log:  "not a log\n\x00\x01 result: failed\n",
			want: nil,
		},
		{
			name: "long reason is bounded",
			log:  "2026-12-18 11:55:56 [FAIL] " + strings.Repeat("x", 1000) + "\n2026-12-18 11:55:57 [FAIL] result: failed\n",
			want: &LastApply{Result: "failed", At: "2026-12-18T14:55:57Z", Error: strings.Repeat("x", maxReasonLen-1) + "…"},
		},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			got := ReadLastApply(writeSetupLog(t, tc.log), loc)
			switch {
			case tc.want == nil && got != nil:
				t.Fatalf("got %+v, want nil", *got)
			case tc.want != nil && (got == nil || *got != *tc.want):
				t.Fatalf("got %+v, want %+v", got, *tc.want)
			}
		})
	}
}

func TestReadLastApplyMissingLog(t *testing.T) {
	if got := ReadLastApply(t.TempDir(), time.UTC); got != nil {
		t.Fatalf("missing log: got %+v", got)
	}
	if got := ReadLastApply("", time.UTC); got != nil {
		t.Fatalf("empty data dir: got %+v", got)
	}
	// A directory where the file should be is unreadable.
	dir := t.TempDir()
	if err := os.MkdirAll(filepath.Join(dir, "logs", SetupLogName), 0o755); err != nil {
		t.Fatal(err)
	}
	if got := ReadLastApply(dir, time.UTC); got != nil {
		t.Fatalf("unreadable log: got %+v", got)
	}
}

func TestReadLastApplyReadsOnlyTheTail(t *testing.T) {
	big := strings.Repeat("2026-12-18 11:00:00 [INFO] filler line\n", 20000)
	log := "2026-12-17 10:00:00 [FAIL] result: failed\n" + big + "2026-12-18 11:55:57 [OK] result: success\n"
	got := ReadLastApply(writeSetupLog(t, log), time.UTC)
	if got == nil || got.Result != "ok" || got.At != "2026-12-18T11:55:57Z" {
		t.Fatalf("got %+v", got)
	}
}
