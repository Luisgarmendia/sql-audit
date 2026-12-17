package store_test

import (
	"context"
	"database/sql"
	"errors"
	"sync"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
	_ "modernc.org/sqlite"
)

func TestRecordRenewedClientCertInserts(t *testing.T) {
	ctx := context.Background()
	st, _ := openTemp(t)
	base := time.Date(2026, 4, 5, 6, 7, 8, 0, time.UTC)
	if err := st.SaveInstance(ctx, store.InstanceRecord{ID: "a", Name: "a", Engine: "sqlserver", Host: "h", Port: 1}); err != nil {
		t.Fatal(err)
	}
	in := cert("r1", store.CertKindClient, "a", base)
	if err := st.RecordRenewedClientCert(ctx, in); err != nil {
		t.Fatalf("record renewal: %v", err)
	}
	got, err := st.ListCertificates(ctx, "a")
	if err != nil || len(got) != 1 {
		t.Fatalf("list = %+v err %v, want 1 row", got, err)
	}
	c := got[0]
	if c.Serial != "r1" || c.Kind != store.CertKindClient || c.Identity != "a" ||
		!c.NotBefore.Equal(in.NotBefore) || !c.NotAfter.Equal(in.NotAfter) ||
		!c.IssuedAt.Equal(in.IssuedAt) || !c.RevokedAt.IsZero() || c.RevokedReason != "" {
		t.Fatalf("recorded cert = %+v, want %+v", c, in)
	}
	status, err := st.CertificateStatus(ctx, "r1", "a")
	if err != nil || !status.Known || status.Revoked || status.IdentityRevoked {
		t.Fatalf("status = %+v err %v, want known active", status, err)
	}
	inst, err := st.GetInstance(ctx, "a")
	if err != nil || !inst.RevokedAt.IsZero() || inst.RevokedReason != "" {
		t.Fatalf("instance = %+v err %v, want not revoked", inst, err)
	}
}

func TestRecordRenewedClientCertRejectsRevoked(t *testing.T) {
	ctx := context.Background()
	base := time.Date(2026, 4, 5, 6, 7, 8, 0, time.UTC)

	t.Run("instance", func(t *testing.T) {
		st, _ := openTemp(t)
		if err := st.SaveInstance(ctx, store.InstanceRecord{ID: "a", Name: "a", Engine: "sqlserver", Host: "h", Port: 1}); err != nil {
			t.Fatal(err)
		}
		revokedAt := base.Add(time.Minute)
		if err := st.RevokeInstance(ctx, "a", "stolen", revokedAt); err != nil {
			t.Fatal(err)
		}
		err := st.RecordRenewedClientCert(ctx, cert("new", store.CertKindClient, "a", base.Add(time.Hour)))
		if !errors.Is(err, store.ErrRenewalRevoked) {
			t.Fatalf("renewal err = %v, want ErrRenewalRevoked", err)
		}
		if got, err := st.ListCertificates(ctx, "a"); err != nil || len(got) != 0 {
			t.Fatalf("certificates after rejected renewal = %+v err %v, want none", got, err)
		}
		inst, err := st.GetInstance(ctx, "a")
		if err != nil || !inst.RevokedAt.Equal(revokedAt) || inst.RevokedReason != "stolen" {
			t.Fatalf("instance after rejected renewal = %+v err %v, want revocation unchanged", inst, err)
		}
		if status, err := st.CertificateStatus(ctx, "ff", "a"); err != nil || !status.IdentityRevoked {
			t.Fatalf("legacy revocation after rejected renewal = %+v err %v, want still revoked", status, err)
		}
	})

	t.Run("legacy identity", func(t *testing.T) {
		st, _ := openTemp(t)
		if err := st.SaveInstance(ctx, store.InstanceRecord{ID: "a", Name: "a", Engine: "sqlserver", Host: "h", Port: 1}); err != nil {
			t.Fatal(err)
		}
		if err := st.RevokeInstance(ctx, "a", "legacy", base); err != nil {
			t.Fatal(err)
		}
		// Re-preparing clears instances.revoked_at but leaves legacy_revoked_at.
		if err := st.RecordCertificate(ctx, cert("old", store.CertKindClient, "a", base)); err != nil {
			t.Fatal(err)
		}
		if inst, err := st.GetInstance(ctx, "a"); err != nil || !inst.RevokedAt.IsZero() {
			t.Fatalf("instance before renewal = %+v err %v, want revoked_at cleared", inst, err)
		}
		err := st.RecordRenewedClientCert(ctx, cert("new", store.CertKindClient, "a", base.Add(time.Hour)))
		if !errors.Is(err, store.ErrRenewalRevoked) {
			t.Fatalf("renewal err = %v, want ErrRenewalRevoked", err)
		}
		got, err := st.ListCertificates(ctx, "a")
		if err != nil || len(got) != 1 || got[0].Serial != "old" {
			t.Fatalf("certificates after rejected renewal = %+v err %v, want only old", got, err)
		}
		if status, err := st.CertificateStatus(ctx, "ff", "a"); err != nil || !status.IdentityRevoked {
			t.Fatalf("legacy revocation after rejected renewal = %+v err %v, want still revoked", status, err)
		}
	})
}

func TestRecordRenewedClientCertRateLimited(t *testing.T) {
	ctx := context.Background()
	st, _ := openTemp(t)
	base := time.Date(2026, 4, 5, 6, 7, 8, 0, time.UTC)
	for _, id := range []string{"a", "b"} {
		if err := st.SaveInstance(ctx, store.InstanceRecord{ID: id, Name: id, Engine: "sqlserver", Host: "h", Port: 1}); err != nil {
			t.Fatal(err)
		}
	}
	if err := st.RecordRenewedClientCert(ctx, cert("r1", store.CertKindClient, "a", base)); err != nil {
		t.Fatalf("first renewal: %v", err)
	}
	err := st.RecordRenewedClientCert(ctx, cert("r2", store.CertKindClient, "a", base.Add(23*time.Hour+59*time.Minute)))
	if !errors.Is(err, store.ErrRenewalRateLimited) {
		t.Fatalf("renewal within 24h err = %v, want ErrRenewalRateLimited", err)
	}
	if got, err := st.ListCertificates(ctx, "a"); err != nil || len(got) != 1 || got[0].Serial != "r1" {
		t.Fatalf("certificates after rate limit = %+v err %v, want only r1", got, err)
	}
	if err := st.RecordRenewedClientCert(ctx, cert("b1", store.CertKindClient, "b", base.Add(time.Hour))); err != nil {
		t.Fatalf("renewal of other identity: %v", err)
	}
	if err := st.RecordRenewedClientCert(ctx, cert("r3", store.CertKindClient, "a", base.Add(24*time.Hour))); err != nil {
		t.Fatalf("renewal at 24h: %v", err)
	}
	err = st.RecordRenewedClientCert(ctx, cert("r4", store.CertKindClient, "a", base.Add(25*time.Hour)))
	if !errors.Is(err, store.ErrRenewalRateLimited) {
		t.Fatalf("second renewal within 24h err = %v, want ErrRenewalRateLimited", err)
	}
	got, err := st.ListCertificates(ctx, "a")
	if err != nil || len(got) != 2 || got[0].Serial != "r3" || got[1].Serial != "r1" {
		t.Fatalf("certificates of a = %+v err %v, want r3,r1", got, err)
	}
	if got, err := st.ListCertificates(ctx, "b"); err != nil || len(got) != 1 || got[0].Serial != "b1" {
		t.Fatalf("certificates of b = %+v err %v, want b1", got, err)
	}
}

func TestRecordRenewedClientCertRollsBackOnInsertFailure(t *testing.T) {
	ctx := context.Background()
	st, path := openTemp(t)
	base := time.Date(2026, 4, 5, 6, 7, 8, 0, time.UTC)
	if err := st.SaveInstance(ctx, store.InstanceRecord{ID: "a", Name: "a", Engine: "sqlserver", Host: "h", Port: 1}); err != nil {
		t.Fatal(err)
	}
	raw, err := sql.Open("sqlite", path+"?_pragma=busy_timeout(15000)")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := raw.Exec(`CREATE TRIGGER fail_boom BEFORE INSERT ON issued_certificates
		WHEN NEW.serial = 'boom' BEGIN SELECT RAISE(ABORT, 'boom'); END`); err != nil {
		t.Fatalf("create trigger: %v", err)
	}
	if err := raw.Close(); err != nil {
		t.Fatal(err)
	}
	in := cert("boom", store.CertKindClient, "a", base)
	if err := st.RecordRenewedClientCert(ctx, in); err == nil {
		t.Fatal("renewal with failing insert returned nil")
	}
	if got, err := st.ListCertificates(ctx, "a"); err != nil || len(got) != 0 {
		t.Fatalf("certificates after failed insert = %+v err %v, want none", got, err)
	}
	raw, err = sql.Open("sqlite", path+"?_pragma=busy_timeout(15000)")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := raw.Exec(`DROP TRIGGER fail_boom`); err != nil {
		t.Fatalf("drop trigger: %v", err)
	}
	if err := raw.Close(); err != nil {
		t.Fatal(err)
	}
	if err := st.RecordRenewedClientCert(ctx, in); err != nil {
		t.Fatalf("retry after rollback: %v", err)
	}
	if got, err := st.ListCertificates(ctx, "a"); err != nil || len(got) != 1 || got[0].Serial != "boom" {
		t.Fatalf("certificates after retry = %+v err %v, want boom", got, err)
	}
}

func TestRecordRenewedClientCertConcurrent(t *testing.T) {
	ctx := context.Background()
	st, _ := openTemp(t)
	base := time.Date(2026, 4, 5, 6, 7, 8, 0, time.UTC)
	if err := st.SaveInstance(ctx, store.InstanceRecord{ID: "a", Name: "a", Engine: "sqlserver", Host: "h", Port: 1}); err != nil {
		t.Fatal(err)
	}
	serials := []string{"c1", "c2"}
	errs := make([]error, len(serials))
	start := make(chan struct{})
	var wg sync.WaitGroup
	for i, serial := range serials {
		wg.Add(1)
		go func(i int, serial string) {
			defer wg.Done()
			<-start
			errs[i] = st.RecordRenewedClientCert(ctx, cert(serial, store.CertKindClient, "a", base))
		}(i, serial)
	}
	close(start)
	wg.Wait()
	success, limited := 0, 0
	for _, err := range errs {
		switch {
		case err == nil:
			success++
		case errors.Is(err, store.ErrRenewalRateLimited):
			limited++
		default:
			t.Fatalf("unexpected concurrent renewal err: %v", err)
		}
	}
	if success != 1 || limited != 1 {
		t.Fatalf("concurrent renewals success=%d limited=%d errs=%v, want 1 and 1", success, limited, errs)
	}
	if got, err := st.ListCertificates(ctx, "a"); err != nil || len(got) != 1 {
		t.Fatalf("certificates after concurrent renewals = %+v err %v, want 1", got, err)
	}
}
