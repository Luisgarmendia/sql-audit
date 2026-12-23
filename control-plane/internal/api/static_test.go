package api_test

import (
	"net/http"
	"regexp"
	"strings"
	"testing"
)

// The web console is compiled into the binary (go:embed static), so a bare
// controld on any OS serves it without files next to the executable.
func TestEmbeddedConsoleServed(t *testing.T) {
	h, _ := newTestHandler(t)

	index := get(t, h, "/")
	if index.Code != http.StatusOK {
		t.Fatalf("GET / = %d, want 200", index.Code)
	}
	if ct := index.Header().Get("Content-Type"); !strings.HasPrefix(ct, "text/html") {
		t.Fatalf("GET / content type = %q, want text/html", ct)
	}
	body := index.Body.String()
	if !strings.Contains(strings.ToLower(body), "<!doctype html>") {
		t.Fatalf("GET / is not the embedded index.html: %.80q", body)
	}

	m := regexp.MustCompile(`(?:src|href)="(/assets/[^"]+)"`).FindStringSubmatch(body)
	if m == nil {
		t.Fatal("index.html references no /assets/ file")
	}
	asset := get(t, h, m[1])
	if asset.Code != http.StatusOK {
		t.Fatalf("GET %s = %d, want 200", m[1], asset.Code)
	}
	if asset.Body.Len() == 0 {
		t.Fatalf("GET %s returned an empty body", m[1])
	}
}
