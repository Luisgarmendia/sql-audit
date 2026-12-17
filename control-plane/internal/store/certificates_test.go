package store_test

import (
	"context"
	"database/sql"
	"errors"
	"path/filepath"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func openCertStore(t *testing.T) *store.Store {
	t.Helper()
	st, err := store.Open(filepath.Join(t.TempDir(), "c.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = st.Close() })
	return st
}

func cert(serial, kind, identity string, at time.Time) store.IssuedCert {
	return store.IssuedCert{Serial: serial, Kind: kind, Identity: identity,
		NotBefore: at.Add(-5 * time.Minute), NotAfter: at.Add(time.Hour), IssuedAt: at}
}

func TestCertificateRegistryLifecycle(t *testing.T) {
	ctx := context.Background()
	st := openCertStore(t)
	base := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	if err := st.SaveInstance(ctx, store.InstanceRecord{ID: "a", Name: "a", Engine: "sqlserver", Host: "h", Port: 1}); err != nil {
		t.Fatal(err)
	}
	for _, c := range []store.IssuedCert{
		cert("01", store.CertKindClient, "a", base),
		cert("02", store.CertKindClient, "a", base.Add(time.Minute)),
		cert("03", store.CertKindClient, "other", base),
		cert("04", store.CertKindServer, "localhost", base),
	} {
		if err := st.RecordCertificate(ctx, c); err != nil {
			t.Fatal(err)
		}
	}
	if err := st.RecordCertificate(ctx, cert("01", store.CertKindClient, "a", base)); err == nil {
		t.Fatal("duplicate serial accepted")
	}

	got, err := st.ListCertificates(ctx, "a")
	if err != nil || len(got) != 2 || got[0].Serial != "02" || got[1].Serial != "01" {
		t.Fatalf("list = %+v err %v, want serials 02,01", got, err)
	}
	if !got[1].NotBefore.Equal(base.Add(-5*time.Minute)) || !got[1].IssuedAt.Equal(base) || !got[1].RevokedAt.IsZero() {
		t.Fatalf("entry roundtrip wrong: %+v", got[1])
	}

	status := func(serial, identity string) store.CertStatus {
		s, err := st.CertificateStatus(ctx, serial, identity)
		if err != nil {
			t.Fatal(err)
		}
		return s
	}
	if s := status("01", "a"); !s.Known || s.Revoked {
		t.Fatalf("active cert status = %+v", s)
	}
	if s := status("ff", "a"); s.Known || s.IdentityRevoked {
		t.Fatalf("unknown serial status = %+v", s)
	}

	revokedAt := base.Add(time.Hour)
	if err := st.RevokeInstance(ctx, "a", "stolen", revokedAt); err != nil {
		t.Fatal(err)
	}
	if s := status("01", "a"); !s.Known || !s.Revoked {
		t.Fatalf("revoked cert status = %+v", s)
	}
	if s := status("ff", "a"); s.Known || !s.IdentityRevoked {
		t.Fatalf("unknown serial of revoked identity = %+v", s)
	}
	if s := status("03", "other"); !s.Known || s.Revoked {
		t.Fatalf("other identity affected by revoke: %+v", s)
	}
	if s := status("04", "localhost"); !s.Known || s.Revoked {
		t.Fatalf("server cert affected by revoke: %+v", s)
	}
	inst, err := st.GetInstance(ctx, "a")
	if err != nil || !inst.RevokedAt.Equal(revokedAt) || inst.RevokedReason != "stolen" {
		t.Fatalf("instance = %+v err %v", inst, err)
	}

	// Revoking again keeps the first time and reason.
	if err := st.RevokeInstance(ctx, "a", "again", revokedAt.Add(time.Hour)); err != nil {
		t.Fatal(err)
	}
	if inst, _ = st.GetInstance(ctx, "a"); !inst.RevokedAt.Equal(revokedAt) || inst.RevokedReason != "stolen" {
		t.Fatalf("second revoke changed state: %+v", inst)
	}

	// A new client certificate clears the instance state; old serials stay revoked.
	if err := st.RecordCertificate(ctx, cert("05", store.CertKindClient, "a", base.Add(2*time.Hour))); err != nil {
		t.Fatal(err)
	}
	if inst, _ = st.GetInstance(ctx, "a"); !inst.RevokedAt.IsZero() || inst.RevokedReason != "" {
		t.Fatalf("instance still revoked after fresh cert: %+v", inst)
	}
	if s := status("05", "a"); !s.Known || s.Revoked {
		t.Fatalf("fresh cert status = %+v", s)
	}
	// The legacy revocation is sticky: unregistered serials of the identity
	// stay denied after the fresh certificate cleared the instance state.
	if s := status("ff", "a"); s.Known || !s.IdentityRevoked {
		t.Fatalf("legacy revocation cleared by RecordCertificate: %+v", s)
	}
	if s := status("01", "a"); !s.Revoked {
		t.Fatalf("old serial no longer revoked: %+v", s)
	}
}

func TestRevokeInstanceUnknownAndListsExposeRevoked(t *testing.T) {
	ctx := context.Background()
	st := openCertStore(t)
	if err := st.RevokeInstance(ctx, "nope", "x", time.Now()); !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("unknown instance err = %v, want sql.ErrNoRows", err)
	}
	if err := st.SaveInstance(ctx, store.InstanceRecord{ID: "a", Name: "a", Engine: "sqlserver", Host: "h", Port: 1}); err != nil {
		t.Fatal(err)
	}
	if err := st.UpsertAgent(ctx, "a", "a", "1", time.Now()); err != nil {
		t.Fatal(err)
	}
	ls, _ := st.ListInstances(ctx)
	ag, _ := st.ListAgents(ctx)
	if len(ls) != 1 || !ls[0].RevokedAt.IsZero() || len(ag) != 1 || !ag[0].RevokedAt.IsZero() {
		t.Fatalf("not revoked yet: %+v %+v", ls, ag)
	}
	if err := st.RevokeInstance(ctx, "a", "x", time.Now()); err != nil {
		t.Fatal(err)
	}
	ls, _ = st.ListInstances(ctx)
	ag, _ = st.ListAgents(ctx)
	if ls[0].RevokedAt.IsZero() || ag[0].RevokedAt.IsZero() {
		t.Fatalf("revoked state missing: %+v %+v", ls, ag)
	}
}
