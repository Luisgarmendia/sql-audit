package api_test

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/auth"
	"github.com/sqlaudit/control-plane/internal/store"
)

type certsBody struct {
	InstanceID    string  `json:"instance_id"`
	Revoked       bool    `json:"revoked"`
	RevokedAt     *string `json:"revoked_at"`
	RevokedReason *string `json:"revoked_reason"`
	Certificates  []struct {
		Serial        string  `json:"serial"`
		Kind          string  `json:"kind"`
		Identity      string  `json:"identity"`
		NotBefore     string  `json:"not_before"`
		NotAfter      string  `json:"not_after"`
		IssuedAt      string  `json:"issued_at"`
		RevokedAt     *string `json:"revoked_at"`
		RevokedReason *string `json:"revoked_reason"`
	} `json:"certificates"`
}

func (e factoryEnv) seedInstanceWithBinary(t *testing.T) {
	t.Helper()
	if err := os.WriteFile(filepath.Join(e.binDir, "agent-bin"), []byte(fakeBinary), 0o600); err != nil {
		t.Fatal(err)
	}
	if w := e.do("POST", "/api/instances", "application/json", validBody); w.Code != http.StatusCreated {
		t.Fatalf("seed status = %d body=%s", w.Code, w.Body)
	}
}

func (e factoryEnv) asViewer(t *testing.T, method, target, body string) *httptest.ResponseRecorder {
	t.Helper()
	token := "viewer-session-" + strings.ReplaceAll(method+target, "/", "-")
	now := time.Now().UTC()
	if err := e.st.CreateSession(t.Context(), store.Session{
		TokenHash: auth.HashToken(token), Username: "bob", DisplayName: "Bob", Role: auth.RoleViewer,
		CreatedAt: now, ExpiresAt: now.Add(time.Hour), LastSeenAt: now,
	}); err != nil {
		t.Fatal(err)
	}
	r := httptest.NewRequest(method, target, strings.NewReader(body))
	r.Host = "localhost:8080"
	r.Header.Set("Authorization", "Bearer "+token)
	r.Header.Set("Content-Type", "application/json")
	w := httptest.NewRecorder()
	e.h.ServeHTTP(w, r)
	return w
}

func decodeCerts(t *testing.T, w *httptest.ResponseRecorder) certsBody {
	t.Helper()
	var got certsBody
	if err := json.Unmarshal(w.Body.Bytes(), &got); err != nil {
		t.Fatalf("decode %q: %v", w.Body.String(), err)
	}
	return got
}

func TestIssuancePathsAreRecordedInRegistry(t *testing.T) {
	e := newFactoryEnv(t)
	e.seedInstanceWithBinary(t)

	if w := e.do("GET", "/api/instances/sql-01/agent-bundle?os=linux", "", ""); w.Code != http.StatusOK {
		t.Fatalf("bundle status = %d body=%s", w.Code, w.Body)
	}
	if w := e.do("GET", "/api/instances/sql-01/agent-installer?os=linux", "", ""); w.Code != http.StatusOK {
		t.Fatalf("installer status = %d body=%s", w.Code, w.Body)
	}
	w := e.do("GET", "/api/instances/sql-01/certificates", "", "")
	if w.Code != http.StatusOK {
		t.Fatalf("certificates status = %d body=%s", w.Code, w.Body)
	}
	got := decodeCerts(t, w)
	if got.InstanceID != "sql-01" || got.Revoked || len(got.Certificates) != 2 {
		t.Fatalf("registry = %+v, want 2 active client certificates", got)
	}
	for _, c := range got.Certificates {
		if c.Kind != "client" || c.Identity != "sql-01" || c.Serial == "" || c.RevokedAt != nil ||
			c.NotBefore == "" || c.NotAfter == "" || c.IssuedAt == "" {
			t.Errorf("bad registry entry %+v", c)
		}
	}
	if got.Certificates[0].Serial == got.Certificates[1].Serial {
		t.Fatal("two issuances share a serial")
	}
}

func TestRevokeInstanceEndpoint(t *testing.T) {
	e := newFactoryEnv(t)
	e.seedInstanceWithBinary(t)
	if w := e.do("GET", "/api/instances/sql-01/agent-bundle?os=linux", "", ""); w.Code != http.StatusOK {
		t.Fatalf("bundle status = %d", w.Code)
	}
	if err := e.st.UpsertAgent(t.Context(), "sql-01", "sql-01", "1.0.0", time.Now()); err != nil {
		t.Fatal(err)
	}

	w := e.do("POST", "/api/instances/sql-01/revoke", "application/json", `{"reason":"  laptop stolen "}`)
	if w.Code != http.StatusOK {
		t.Fatalf("revoke status = %d body=%s", w.Code, w.Body)
	}
	got := decodeCerts(t, w)
	if !got.Revoked || got.RevokedAt == nil || got.RevokedReason == nil || *got.RevokedReason != "laptop stolen" ||
		len(got.Certificates) != 1 || got.Certificates[0].RevokedAt == nil || got.Certificates[0].RevokedReason == nil {
		t.Fatalf("revoke response = %+v", got)
	}

	// Additive revoked fields on the instances and agents lists.
	var instances []struct {
		ID        string  `json:"id"`
		Revoked   bool    `json:"revoked"`
		RevokedAt *string `json:"revoked_at"`
	}
	if err := json.Unmarshal(e.do("GET", "/api/instances", "", "").Body.Bytes(), &instances); err != nil {
		t.Fatal(err)
	}
	if len(instances) != 1 || !instances[0].Revoked || instances[0].RevokedAt == nil {
		t.Fatalf("instances = %+v, want revoked", instances)
	}
	var agents []struct {
		Revoked   bool    `json:"revoked"`
		RevokedAt *string `json:"revoked_at"`
	}
	if err := json.Unmarshal(e.do("GET", "/api/agents", "", "").Body.Bytes(), &agents); err != nil {
		t.Fatal(err)
	}
	if len(agents) != 1 || !agents[0].Revoked || agents[0].RevokedAt == nil {
		t.Fatalf("agents = %+v, want revoked", agents)
	}

	// Re-preparing issues a fresh certificate and clears the revoked state; the
	// old serial stays revoked.
	if w := e.do("GET", "/api/instances/sql-01/agent-bundle?os=linux", "", ""); w.Code != http.StatusOK {
		t.Fatalf("re-prepare status = %d", w.Code)
	}
	after := decodeCerts(t, e.do("GET", "/api/instances/sql-01/certificates", "", ""))
	if after.Revoked || after.RevokedAt != nil || len(after.Certificates) != 2 {
		t.Fatalf("after re-prepare = %+v", after)
	}
	revokedCount := 0
	for _, c := range after.Certificates {
		if c.RevokedAt != nil {
			revokedCount++
		}
	}
	if revokedCount != 1 {
		t.Fatalf("revoked certificates after re-prepare = %d, want 1 (the old one)", revokedCount)
	}
	if err := json.Unmarshal(e.do("GET", "/api/instances", "", "").Body.Bytes(), &instances); err != nil || instances[0].Revoked || instances[0].RevokedAt != nil {
		t.Fatalf("instances after re-prepare = %+v (%v), want not revoked", instances, err)
	}
}

func TestRevokeInstanceValidation(t *testing.T) {
	e := newFactoryEnv(t)
	e.seedInstanceWithBinary(t)
	for _, tt := range []struct {
		name, method, target, ct, body string
		want                           int
	}{
		{"unknown instance", "POST", "/api/instances/nope/revoke", "application/json", `{"reason":"x"}`, http.StatusNotFound},
		{"unknown instance certificates", "GET", "/api/instances/nope/certificates", "", "", http.StatusNotFound},
		{"reason missing", "POST", "/api/instances/sql-01/revoke", "application/json", `{}`, http.StatusBadRequest},
		{"reason blank", "POST", "/api/instances/sql-01/revoke", "application/json", `{"reason":"   "}`, http.StatusBadRequest},
		{"reason too long", "POST", "/api/instances/sql-01/revoke", "application/json", `{"reason":"` + strings.Repeat("é", 201) + `"}`, http.StatusBadRequest},
		{"unknown field", "POST", "/api/instances/sql-01/revoke", "application/json", `{"reason":"x","extra":1}`, http.StatusBadRequest},
		{"wrong content type", "POST", "/api/instances/sql-01/revoke", "text/plain", `{"reason":"x"}`, http.StatusUnsupportedMediaType},
		{"GET revoke", "GET", "/api/instances/sql-01/revoke", "", "", http.StatusMethodNotAllowed},
		{"POST certificates", "POST", "/api/instances/sql-01/certificates", "application/json", `{}`, http.StatusMethodNotAllowed},
	} {
		t.Run(tt.name, func(t *testing.T) {
			if w := e.do(tt.method, tt.target, tt.ct, tt.body); w.Code != tt.want {
				t.Fatalf("status = %d, want %d body=%s", w.Code, tt.want, w.Body)
			}
		})
	}
	// Rejected requests revoke nothing.
	if got := decodeCerts(t, e.do("GET", "/api/instances/sql-01/certificates", "", "")); got.Revoked {
		t.Fatal("rejected revoke request revoked the instance")
	}
	// Exactly 200 characters is accepted.
	if w := e.do("POST", "/api/instances/sql-01/revoke", "application/json", `{"reason":"`+strings.Repeat("é", 200)+`"}`); w.Code != http.StatusOK {
		t.Fatalf("200-char reason status = %d body=%s", w.Code, w.Body)
	}
}

func TestRevokeAndCertificatesAreAdminOnly(t *testing.T) {
	e := newFactoryEnv(t)
	e.seedInstanceWithBinary(t)
	if w := e.asViewer(t, "POST", "/api/instances/sql-01/revoke", `{"reason":"x"}`); w.Code != http.StatusForbidden {
		t.Fatalf("viewer revoke = %d, want 403", w.Code)
	}
	if w := e.asViewer(t, "GET", "/api/instances/sql-01/certificates", ""); w.Code != http.StatusForbidden {
		t.Fatalf("viewer certificates = %d, want 403", w.Code)
	}
	if got := decodeCerts(t, e.do("GET", "/api/instances/sql-01/certificates", "", "")); got.Revoked {
		t.Fatal("viewer request revoked the instance")
	}
}
