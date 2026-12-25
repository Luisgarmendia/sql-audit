package i18n_test

import (
	"testing"

	"github.com/sqlaudit/control-plane/internal/i18n"
)

func TestParse(t *testing.T) {
	tests := map[string]i18n.Lang{
		"":      i18n.ES,
		"es":    i18n.ES,
		"ES":    i18n.ES,
		" es ":  i18n.ES,
		"en":    i18n.EN,
		"EN":    i18n.EN,
		" en ":  i18n.EN,
		"fr":    i18n.ES,
		"en-US": i18n.ES,
		"es-ES": i18n.ES,
	}
	for value, want := range tests {
		if got := i18n.Parse(value); got != want {
			t.Errorf("Parse(%q) = %q, want %q", value, got, want)
		}
	}
}

func TestFromEnv(t *testing.T) {
	tests := map[string]i18n.Lang{
		"":   i18n.ES,
		"es": i18n.ES,
		"en": i18n.EN,
		"EN": i18n.EN,
		"fr": i18n.ES,
	}
	for value, want := range tests {
		t.Run(value, func(t *testing.T) {
			t.Setenv("SQLAUDIT_LANG", value)
			if got := i18n.FromEnv(); got != want {
				t.Fatalf("FromEnv() with SQLAUDIT_LANG=%q = %q, want %q", value, got, want)
			}
		})
	}
}

func TestPick(t *testing.T) {
	tests := []struct {
		name string
		lang i18n.Lang
		want string
	}{
		{"zero is Spanish", "", "hola"},
		{"explicit Spanish", i18n.ES, "hola"},
		{"English", i18n.EN, "hello"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if got := i18n.Pick(tt.lang, "hola", "hello"); got != tt.want {
				t.Errorf("Pick(%q) = %q, want %q", tt.lang, got, tt.want)
			}
			if got := tt.lang.Pick("hola", "hello"); got != tt.want {
				t.Errorf("Lang(%q).Pick() = %q, want %q", tt.lang, got, tt.want)
			}
		})
	}
	if !i18n.EN.IsEN() || i18n.ES.IsEN() || i18n.Lang("").IsEN() {
		t.Error("IsEN must be true only for EN")
	}
}
