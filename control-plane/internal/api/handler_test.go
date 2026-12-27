package api_test

import (
	"net/http"
	"net/http/httptest"
	"regexp"
	"strings"
	"testing"
)

const wantCSP = "default-src 'self'; script-src 'self'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'"

func TestSecurityHeadersOnEveryResponse(t *testing.T) {
	h, _ := newTestHandler(t)
	index := get(t, h, "/")
	if index.Code != http.StatusOK {
		t.Fatalf("GET / = %d, want 200", index.Code)
	}
	m := regexp.MustCompile(`(?:src|href)="(/assets/[^"]+)"`).FindStringSubmatch(index.Body.String())
	if m == nil {
		t.Fatal("index.html references no /assets/ file")
	}
	cases := []struct {
		name   string
		target string
	}{
		{"API response", "/api/events"},
		{"index.html", "/"},
		{"static asset", m[1]},
	}
	headers := []struct {
		name string
		want string
	}{
		{"Content-Security-Policy", wantCSP},
		{"X-Content-Type-Options", "nosniff"},
		{"Referrer-Policy", "no-referrer"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			rec := get(t, h, tc.target)
			if rec.Code != http.StatusOK {
				t.Fatalf("GET %s = %d, want 200", tc.target, rec.Code)
			}
			for _, header := range headers {
				if got := rec.Header().Get(header.name); got != header.want {
					t.Errorf("%s: %s = %q, want %q", tc.target, header.name, got, header.want)
				}
			}
		})
	}
}

func TestStaticAssetRangeRequestPreserved(t *testing.T) {
	h, _ := newTestHandler(t)
	index := get(t, h, "/")
	m := regexp.MustCompile(`(?:src|href)="(/assets/[^"]+)"`).FindStringSubmatch(index.Body.String())
	if m == nil {
		t.Fatal("index.html references no /assets/ file")
	}
	req := httptest.NewRequest(http.MethodGet, m[1], nil)
	req.Host = "127.0.0.1:8080"
	req.Header.Set("Range", "bytes=0-3")
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)
	if rec.Code != http.StatusPartialContent {
		t.Fatalf("GET %s with Range = %d, want 206", m[1], rec.Code)
	}
	if rec.Body.Len() != 4 {
		t.Fatalf("range body length = %d, want 4", rec.Body.Len())
	}
	if got := rec.Header().Get("Content-Range"); !strings.HasPrefix(got, "bytes 0-3/") {
		t.Fatalf("Content-Range = %q, want bytes 0-3/*", got)
	}
}
