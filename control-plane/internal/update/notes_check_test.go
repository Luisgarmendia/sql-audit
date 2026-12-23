package update_test

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/sqlaudit/control-plane/internal/update"
)

func TestCheckerNotesNeverBlockAnUpdate(t *testing.T) {
	const valid = `{"version":"0.1.43","date":"2026-05-02","groups":[{"title":"Mejoras","items":["a"]}]}`
	tests := map[string]struct {
		field string
		want  int
	}{
		"valid":          {`,"notes":[` + valid + `]`, 1},
		"unknown fields": {`,"notes":[{"version":"0.1.43","date":"2026-05-02","x":1,"groups":[{"title":"Seguridad","items":["a"]}]}]`, 1},
		"missing":        {``, 0},
		"null":           {`,"notes":null`, 0},
		"wrong type":     {`,"notes":"texto"`, 0},
		"bad entry":      {`,"notes":[` + valid + `,{"version":"x"}]`, 0},
		"no groups":      {`,"notes":[{"version":"0.1.43","date":"2026-05-02","groups":[]}]`, 0},
		"empty item":     {`,"notes":[{"version":"0.1.43","date":"2026-05-02","groups":[{"title":"Mejoras","items":[""]}]}]`, 0},
		"too large":      {`,"notes":[{"version":"0.1.43","date":"2026-05-02","groups":[{"title":"Mejoras","items":["` + strings.Repeat("x", update.MaxNotesBytes) + `"]}]}]`, 0},
	}
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	for name, tc := range tests {
		t.Run(name, func(t *testing.T) {
			payload := []byte(`{"version":"0.1.43","installer":"s.exe","sha256":"ab","manifest":"m.json"` + tc.field + `}`)
			env, err := update.Sign(priv, payload, "k")
			if err != nil {
				t.Fatal(err)
			}
			sig, _ := env.JSON()
			srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				if strings.HasSuffix(r.URL.Path, ".sig") {
					_, _ = w.Write(sig)
					return
				}
				_, _ = w.Write(payload)
			}))
			defer srv.Close()
			st := update.Checker{URL: srv.URL + "/latest.json", PublicKey: pub, KeyID: "k"}.Check(context.Background())
			if st.Err != "" || st.LatestVersion != "0.1.43" || st.Installer != "s.exe" || len(st.Notes) != tc.want {
				t.Fatalf("status = %+v, want %d notes", st, tc.want)
			}
		})
	}
}
