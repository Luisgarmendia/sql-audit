package reports

import (
	"net/url"
	"testing"
	"time"
)

func TestParseRange(t *testing.T) {
	tests := []struct {
		name, from, to   string
		wantFrom, wantTo time.Time
		wantErr          string
	}{
		{
			name: "RFC3339 boundaries are exact",
			from: "2026-02-01T00:00:00Z", to: "2026-02-02T03:04:05Z",
			wantFrom: time.Date(2026, 2, 1, 0, 0, 0, 0, time.UTC),
			wantTo:   time.Date(2026, 2, 2, 3, 4, 5, 0, time.UTC),
		},
		{
			name: "date only from starts the day and to ends it",
			from: "2026-02-01", to: "2026-02-02",
			wantFrom: time.Date(2026, 2, 1, 0, 0, 0, 0, time.UTC),
			wantTo:   time.Date(2026, 2, 3, 0, 0, 0, 0, time.UTC),
		},
		{name: "from required", to: "2026-02-02", wantErr: "from is required"},
		{name: "to required", from: "2026-02-01", wantErr: "to is required"},
		{name: "bad from", from: "yesterday", to: "2026-02-02", wantErr: "from must be RFC3339 or YYYY-MM-DD"},
		{name: "bad to", from: "2026-02-01", to: "tomorrow", wantErr: "to must be RFC3339 or YYYY-MM-DD"},
		{name: "reversed", from: "2026-02-02", to: "2026-02-01", wantErr: "to must be after from"},
		{name: "too long", from: "2025-01-01", to: "2026-02-01", wantErr: "range must be at most 366 days"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, err := ParseRange(tt.from, tt.to)
			if tt.wantErr != "" {
				if err == nil || err.Error() != tt.wantErr {
					t.Fatalf("ParseRange(%q, %q) error = %v, want %q", tt.from, tt.to, err, tt.wantErr)
				}
				return
			}
			if err != nil {
				t.Fatalf("ParseRange(%q, %q): %v", tt.from, tt.to, err)
			}
			if !got.From.Equal(tt.wantFrom) || !got.To.Equal(tt.wantTo) {
				t.Fatalf("range = %v..%v, want %v..%v", got.From, got.To, tt.wantFrom, tt.wantTo)
			}
		})
	}
}

func TestValidatePrincipal(t *testing.T) {
	for _, ok := range []string{"alice", "svc_*", "CONTOSO\\bob", "a?[[]b"} {
		if err := ValidatePrincipal(ok); err != nil {
			t.Errorf("ValidatePrincipal(%q) = %v, want nil", ok, err)
		}
	}
	for _, bad := range []string{"", "   ", "a\x01b"} {
		if err := ValidatePrincipal(bad); err == nil {
			t.Errorf("ValidatePrincipal(%q) = nil, want error", bad)
		}
	}
}

func TestValidatePreset(t *testing.T) {
	for _, p := range Presets {
		if err := ValidatePreset(p); err != nil {
			t.Errorf("ValidatePreset(%q) = %v", p, err)
		}
	}
	if err := ValidatePreset("nope"); err == nil {
		t.Fatal("ValidatePreset(nope) = nil, want error")
	}
}

func TestLocation(t *testing.T) {
	loc, name, err := Location("")
	if err != nil || loc == nil || name == "" {
		t.Fatalf("Location(\"\") = %v, %q, %v", loc, name, err)
	}
	loc, name, err = Location("UTC")
	if err != nil || name != "UTC" || loc != time.UTC {
		t.Fatalf("Location(UTC) = %v, %q, %v", loc, name, err)
	}
	if _, _, err := Location("Mars/Olympus"); err == nil {
		t.Fatal("Location(Mars/Olympus) = nil error, want error")
	}
}

func TestDBAPrincipals(t *testing.T) {
	got := DBAPrincipals(" dba1, dba2 ,, DBA1 ")
	want := []string{"dba1", "dba2", "DBA1"}
	if len(got) != len(want) {
		t.Fatalf("DBAPrincipals = %v, want %v", got, want)
	}
	for i := range want {
		if got[i] != want[i] {
			t.Fatalf("DBAPrincipals = %v, want %v", got, want)
		}
	}
}

func TestRejectUnknown(t *testing.T) {
	q := url.Values{"from": {"x"}, "to": {"y"}, "bogus": {"1"}}
	if err := RejectUnknown(q, "from", "to"); err == nil || err.Error() != "unknown parameter: bogus" {
		t.Fatalf("RejectUnknown = %v, want unknown parameter: bogus", err)
	}
	if err := RejectUnknown(url.Values{"from": {"x"}}, "from", "to"); err != nil {
		t.Fatalf("RejectUnknown known = %v", err)
	}
}

func TestPercentChange(t *testing.T) {
	if v := PercentChange(0, 5); v != nil {
		t.Fatalf("PercentChange(0,5) = %v, want nil", *v)
	}
	if v := PercentChange(4, 5); v == nil || *v != 25 {
		t.Fatalf("PercentChange(4,5) = %v, want 25", v)
	}
	if v := PercentChange(5, 4); v == nil || *v != -20 {
		t.Fatalf("PercentChange(5,4) = %v, want -20", v)
	}
}
