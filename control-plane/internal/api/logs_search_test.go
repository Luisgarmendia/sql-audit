package api_test

import (
	"net/http"
	"net/url"
	"strings"
	"testing"
)

func TestLogsEndpointSearch(t *testing.T) {
	h, st := newTestHandler(t)
	seedLogStore(t, st)
	search := func(q string) (int, string) {
		rec := get(t, h, "/api/logs?q="+url.QueryEscape(q))
		return rec.Code, rec.Body.String()
	}

	rec := get(t, h, "/api/logs?q=%20%20BOOM%20")
	page := decodeLogs(t, rec.Body.Bytes())
	if rec.Code != http.StatusOK || page.Total != 1 || len(page.Items) != 1 || page.Items[0]["message"] != "boom" {
		t.Fatalf("trimmed search = %d %s", rec.Code, rec.Body)
	}
	// The echo tells a client that the server applied the search.
	if !strings.Contains(rec.Body.String(), `"q":"BOOM"`) {
		t.Errorf("response misses the applied search: %s", rec.Body)
	}
	for _, path := range []string{"/api/logs", "/api/logs?q=%20%20"} {
		body := get(t, h, path).Body.String()
		if decodeLogs(t, []byte(body)).Total != 3 || strings.Contains(body, `"q":`) {
			t.Errorf("%s = %s, want unfiltered without q", path, body)
		}
	}

	if code, body := search(strings.Repeat("á", 200)); code != http.StatusOK {
		t.Errorf("200 characters = %d %s, want 200", code, body)
	}
	code, body := search(strings.Repeat("á", 201))
	if code != http.StatusBadRequest || !strings.Contains(body, "q must be at most 200 characters") {
		t.Errorf("201 characters = %d %s, want 400", code, body)
	}
	if got := decodeLogs(t, get(t, h, "/api/logs").Body.Bytes()).Total; got != 3 {
		t.Errorf("rejected search changed the data: total %d", got)
	}
}
