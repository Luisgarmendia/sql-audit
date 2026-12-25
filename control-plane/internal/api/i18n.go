package api

import "github.com/sqlaudit/control-plane/internal/i18n"

// WithLanguage sets the language of user-facing API text. Without it the
// handler resolves SQLAUDIT_LANG, defaulting to Spanish.
func WithLanguage(lang i18n.Lang) Option {
	return func(o *handlerOptions) { o.lang = lang }
}

// language resolves the operator-facing language: explicit option first, then
// SQLAUDIT_LANG, defaulting to Spanish.
func (s *server) language() i18n.Lang {
	if s.lang != "" {
		return s.lang
	}
	return i18n.FromEnv()
}
