package ca

import (
	"bytes"
	"context"
	"crypto/tls"
	"encoding/pem"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

type renewFixture struct {
	c     *CA
	rec   *memRec
	dir   string
	hosts []string
	now   time.Time
	logs  *bytes.Buffer
	sc    *ServerCerts
}

func newRenewFixture(t *testing.T) *renewFixture {
	t.Helper()
	f := &renewFixture{
		c: newCA(t), rec: &memRec{}, dir: t.TempDir(),
		hosts: []string{"localhost", "127.0.0.1"},
		now:   time.Now().Truncate(time.Second), logs: &bytes.Buffer{},
	}
	f.c.now = func() time.Time { return f.now }
	var err error
	f.sc, err = f.c.NewServerCerts(context.Background(), f.rec, f.dir, f.hosts, slog.New(slog.NewTextHandler(f.logs, nil)))
	if err != nil {
		t.Fatal(err)
	}
	return f
}

func (f *renewFixture) servedSerial(t *testing.T) string {
	t.Helper()
	pair, err := f.sc.GetCertificate(&tls.ClientHelloInfo{})
	if err != nil || pair == nil {
		t.Fatalf("GetCertificate = %v, %v", pair, err)
	}
	return SerialHex(parse(t, pemOf(pair.Certificate[0])))
}

func (f *renewFixture) fileSerial(t *testing.T) string {
	t.Helper()
	data, err := os.ReadFile(filepath.Join(f.dir, "server.crt"))
	if err != nil {
		t.Fatal(err)
	}
	return SerialHex(parse(t, data))
}

func TestServerCertRenewalWindow(t *testing.T) {
	ctx := context.Background()
	for _, tc := range []struct {
		name      string
		daysLeft  int
		wantRenew bool
	}{
		{"31 days left keeps certificate", 31, false},
		{"29 days left renews", 29, true},
		{"expired renews", -1, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := newRenewFixture(t)
			before := f.fileSerial(t)
			notAfter := parse(t, mustRead(t, filepath.Join(f.dir, "server.crt"))).NotAfter
			f.now = notAfter.Add(-time.Duration(tc.daysLeft) * 24 * time.Hour)
			if err := f.sc.Check(ctx); err != nil {
				t.Fatal(err)
			}
			renewed := f.fileSerial(t) != before
			if renewed != tc.wantRenew {
				t.Fatalf("renewed = %v, want %v", renewed, tc.wantRenew)
			}
			wantRows := 1
			if tc.wantRenew {
				wantRows = 2
			}
			if len(f.rec.certs) != wantRows {
				t.Fatalf("registry rows = %d, want %d", len(f.rec.certs), wantRows)
			}
			if got := f.servedSerial(t); got != f.fileSerial(t) {
				t.Fatalf("GetCertificate serial %s, file serial %s", got, f.fileSerial(t))
			}
			if tc.wantRenew {
				last := f.rec.certs[len(f.rec.certs)-1]
				if last.Kind != store.CertKindServer || last.Identity != "localhost,127.0.0.1" || last.Serial != f.fileSerial(t) {
					t.Fatalf("recorded %+v", last)
				}
				for _, want := range []string{"reason=\"expires within 30 days\"", "not_after=" + last.NotAfter.UTC().Format(time.RFC3339)} {
					if !strings.Contains(f.logs.String(), want) {
						t.Fatalf("log missing %s:\n%s", want, f.logs.String())
					}
				}
			}
		})
	}
}

func TestServerCertRenewsOnSANMismatch(t *testing.T) {
	f := newRenewFixture(t)
	before := f.fileSerial(t)
	f.sc.hosts = []string{"localhost", "127.0.0.1", "controld.example"}
	if err := f.sc.Check(context.Background()); err != nil {
		t.Fatal(err)
	}
	if f.fileSerial(t) == before || f.servedSerial(t) != f.fileSerial(t) {
		t.Fatal("SAN mismatch did not renew and hot-reload")
	}
	if len(f.rec.certs) != 2 || f.rec.certs[1].Identity != "localhost,127.0.0.1,controld.example" {
		t.Fatalf("registry = %+v", f.rec.certs)
	}
	if !strings.Contains(f.logs.String(), "SANs do not match") {
		t.Fatalf("reason not logged:\n%s", f.logs.String())
	}
}

func TestServerCertRenewsWhenNotIssuedByCurrentCA(t *testing.T) {
	dir := t.TempDir()
	other := newCA(t)
	if err := other.EnsureServerCert(context.Background(), &memRec{}, dir, []string{"localhost"}); err != nil {
		t.Fatal(err)
	}
	before := mustRead(t, filepath.Join(dir, "server.crt"))
	rec := &memRec{}
	if err := newCA(t).EnsureServerCert(context.Background(), rec, dir, []string{"localhost"}); err != nil {
		t.Fatal(err)
	}
	if bytes.Equal(before, mustRead(t, filepath.Join(dir, "server.crt"))) || len(rec.certs) != 1 {
		t.Fatal("certificate from another CA was kept")
	}
}

func TestServerCertRenewalFailureKeepsFiles(t *testing.T) {
	f := newRenewFixture(t)
	before := mustRead(t, filepath.Join(f.dir, "server.crt"))
	f.rec.err = io.ErrClosedPipe
	f.now = f.now.AddDate(1, 0, 0)
	if err := f.sc.Check(context.Background()); err == nil {
		t.Fatal("recording failure ignored")
	}
	if !bytes.Equal(before, mustRead(t, filepath.Join(f.dir, "server.crt"))) {
		t.Fatal("files changed although recording failed")
	}
	if f.servedSerial(t) != SerialHex(parse(t, before)) {
		t.Fatal("served certificate changed after failed renewal")
	}
}

func mustRead(t *testing.T, path string) []byte {
	t.Helper()
	b, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func pemOf(der []byte) []byte {
	return pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der})
}
