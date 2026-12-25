// Package i18n provides the ES/EN language selector shared by the control
// plane's operator-facing text. Spanish is the default and invalid values fall
// back to it.
package i18n

import (
	"os"
	"strings"
)

// Lang is a console language.
type Lang string

// Supported languages.
const (
	ES Lang = "es"
	EN Lang = "en"
)

// Parse normalises es or en (case-insensitive, trimmed). Any other value,
// including empty, falls back to Spanish.
func Parse(value string) Lang {
	switch strings.ToLower(strings.TrimSpace(value)) {
	case "en":
		return EN
	default:
		return ES
	}
}

// FromEnv reads SQLAUDIT_LANG; absent or invalid values resolve to Spanish.
func FromEnv() Lang {
	return Parse(os.Getenv("SQLAUDIT_LANG"))
}

// IsEN reports whether l selects English. The zero value is Spanish.
func (l Lang) IsEN() bool { return l == EN }

// Pick returns es unless lang selects English.
func Pick(lang Lang, es, en string) string {
	if lang == EN {
		return en
	}
	return es
}

// Pick returns es unless l selects English.
func (l Lang) Pick(es, en string) string { return Pick(l, es, en) }
