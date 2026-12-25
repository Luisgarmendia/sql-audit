package api

import (
	"net/http"
	"strings"

	"github.com/sqlaudit/control-plane/internal/i18n"
)

// WithLanguage sets the language of user-facing API text. Without it the
// handler resolves Accept-Language, then SQLAUDIT_LANG, defaulting to Spanish.
func WithLanguage(lang i18n.Lang) Option {
	return func(o *handlerOptions) { o.lang = lang }
}

// language resolves the operator-facing language without a request: explicit
// option first, then SQLAUDIT_LANG, defaulting to Spanish. It is used by
// background work that carries no HTTP request.
func (s *server) language() i18n.Lang {
	return s.resolveLanguage("")
}

// languageFor resolves the operator-facing language for one request: explicit
// option first, then Accept-Language, then SQLAUDIT_LANG, defaulting to
// Spanish.
func (s *server) languageFor(r *http.Request) i18n.Lang {
	header := ""
	if r != nil {
		header = r.Header.Get("Accept-Language")
	}
	return s.resolveLanguage(header)
}

func (s *server) resolveLanguage(acceptLanguage string) i18n.Lang {
	if s.lang != "" {
		return s.lang
	}
	if lang, ok := parseAcceptLanguage(acceptLanguage); ok {
		return lang
	}
	return i18n.FromEnv()
}

// parseAcceptLanguage returns the first supported language tag in the header
// ("en*" or "es*"), ignoring case and any parameters. Unsupported tags are
// skipped; an absent or unrecognised header reports false so the caller falls
// back to SQLAUDIT_LANG.
func parseAcceptLanguage(header string) (i18n.Lang, bool) {
	for _, item := range strings.Split(header, ",") {
		tag := strings.TrimSpace(strings.SplitN(item, ";", 2)[0])
		tag = strings.ToLower(tag)
		switch {
		case strings.HasPrefix(tag, "en"):
			return i18n.EN, true
		case strings.HasPrefix(tag, "es"):
			return i18n.ES, true
		}
	}
	return "", false
}
