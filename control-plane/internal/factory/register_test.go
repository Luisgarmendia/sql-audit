package factory

import (
	"bytes"
	"context"
	"errors"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"

	"github.com/sqlaudit/control-plane/internal/store"
)

const testPassword = "Sup3r-Secret!"

func newFactoryStore(t *testing.T) *store.Store {
	t.Helper()
	s, err := store.Open(filepath.Join(t.TempDir(), "audit.db"))
	if err != nil {
		t.Fatalf("open store: %v", err)
	}
	t.Cleanup(func() { _ = s.Close() })
	return s
}

func validInput() InstanceInput {
	return InstanceInput{
		Name:        "SQL 01",
		Engine:      "sqlserver",
		Host:        "db01.example",
		SQLUsername: "sa",
		SQLPassword: testPassword,
	}
}

func TestRegisterStoresEncryptedPasswordAndDefaults(t *testing.T) {
	st := newFactoryStore(t)
	key := testKey(t)
	ctx := context.Background()
	in := validInput()
	in.ID = "sql-01"

	got, err := Register(ctx, st, key, in)
	if err != nil {
		t.Fatalf("register: %v", err)
	}
	if got.ID != "sql-01" || got.Name != "SQL 01" || got.Engine != "sqlserver" ||
		got.Host != "db01.example" || got.Port != 1433 ||
		got.Categories != "login,permission,ddl" || got.SQLUsername != "sa" {
		t.Fatalf("unexpected registered instance: %+v", got)
	}
	if len(got.SQLPasswordEnc) == 0 {
		t.Fatal("password not encrypted")
	}
	if bytes.Contains(got.SQLPasswordEnc, []byte(testPassword)) {
		t.Fatal("stored blob contains the plaintext password")
	}
	pt, err := openSecret(key, got.SQLPasswordEnc)
	if err != nil {
		t.Fatalf("decrypt stored password: %v", err)
	}
	if string(pt) != testPassword {
		t.Fatalf("decrypted password = %q", pt)
	}
	if got.CreatedAt.IsZero() || got.UpdatedAt.IsZero() {
		t.Fatalf("timestamps not set: %+v", got)
	}

	stored, err := st.GetInstance(ctx, "sql-01")
	if err != nil {
		t.Fatalf("get stored instance: %v", err)
	}
	if stored.Environment != "" || stored.SQLUsername != "sa" ||
		stored.Categories != "login,permission,ddl" ||
		!bytes.Equal(stored.SQLPasswordEnc, got.SQLPasswordEnc) {
		t.Fatalf("stored instance mismatch: %+v", stored)
	}
	if bytes.Contains(stored.SQLPasswordEnc, []byte(testPassword)) {
		t.Fatal("persisted blob contains the plaintext password")
	}
}

func TestRegisterDerivesSlugAndNormalizesCategories(t *testing.T) {
	st := newFactoryStore(t)
	key := testKey(t)
	ctx := context.Background()
	in := InstanceInput{
		Name:       "Prod SQL Server #01",
		Engine:     " sqlserver ",
		Host:       " db01.example ",
		Categories: " login, DDL ,login, permission ",
	}
	got, err := Register(ctx, st, key, in)
	if err != nil {
		t.Fatalf("register: %v", err)
	}
	if got.ID != "prod-sql-server-01" {
		t.Fatalf("derived id = %q, want prod-sql-server-01", got.ID)
	}
	if got.Name != "Prod SQL Server #01" || got.Engine != "sqlserver" || got.Host != "db01.example" {
		t.Fatalf("normalization mismatch: %+v", got)
	}
	if got.Categories != "login,ddl,permission" {
		t.Fatalf("categories = %q", got.Categories)
	}
	if got.Port != 1433 {
		t.Fatalf("port = %d, want default 1433", got.Port)
	}
	if got.SQLPasswordEnc != nil {
		t.Fatalf("empty password must stay nil, got %v", got.SQLPasswordEnc)
	}
	stored := got
	fromStore, err := st.GetInstance(ctx, got.ID)
	if err != nil {
		t.Fatal(err)
	}
	if fromStore.SQLPasswordEnc != nil || !bytes.Equal(fromStore.SQLPasswordEnc, stored.SQLPasswordEnc) {
		t.Fatalf("stored blob = %v, want nil", fromStore.SQLPasswordEnc)
	}
}

func TestRegisterExplicitIDAndCustomPort(t *testing.T) {
	st := newFactoryStore(t)
	key := testKey(t)
	in := validInput()
	in.ID = "prod-sql-01"
	in.Name = ""
	in.Port = 14330
	in.Environment = "prod"
	in.Categories = "admin"
	got, err := Register(context.Background(), st, key, in)
	if err != nil {
		t.Fatalf("register: %v", err)
	}
	if got.ID != "prod-sql-01" || got.Name != "prod-sql-01" || got.Port != 14330 ||
		got.Environment != "prod" || got.Categories != "admin" {
		t.Fatalf("unexpected instance: %+v", got)
	}
}

func TestRegisterRejectsInvalidInputAndLeavesStoreUnchanged(t *testing.T) {
	longID := strings.Repeat("a", 65)
	cases := []struct {
		name   string
		mutate func(*InstanceInput)
	}{
		{"empty id and name", func(in *InstanceInput) { in.ID = ""; in.Name = "" }},
		{"name with no slug characters", func(in *InstanceInput) { in.ID = ""; in.Name = "***" }},
		{"id with slash", func(in *InstanceInput) { in.ID = "bad/id" }},
		{"id with space", func(in *InstanceInput) { in.ID = "bad id" }},
		{"id with leading dash", func(in *InstanceInput) { in.ID = "-bad" }},
		{"id with dot dot", func(in *InstanceInput) { in.ID = ".." }},
		{"id too long", func(in *InstanceInput) { in.ID = longID }},
		{"id with surrounding whitespace", func(in *InstanceInput) { in.ID = " inst1 " }},
		{"engine mysql", func(in *InstanceInput) { in.Engine = "mysql" }},
		{"engine empty", func(in *InstanceInput) { in.Engine = "" }},
		{"host empty", func(in *InstanceInput) { in.Host = "" }},
		{"host whitespace", func(in *InstanceInput) { in.Host = "   " }},
		{"negative port", func(in *InstanceInput) { in.Port = -1 }},
		{"port too large", func(in *InstanceInput) { in.Port = 70000 }},
		{"unknown category", func(in *InstanceInput) { in.Categories = "login,bogus" }},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			st := newFactoryStore(t)
			key := testKey(t)
			in := validInput()
			in.ID = "inst1"
			tc.mutate(&in)
			_, err := Register(context.Background(), st, key, in)
			if err == nil {
				t.Fatal("expected validation error")
			}
			if strings.Contains(err.Error(), testPassword) {
				t.Fatalf("error leaks password: %v", err)
			}
			list, err := st.ListInstances(context.Background())
			if err != nil {
				t.Fatal(err)
			}
			if len(list) != 0 {
				t.Fatalf("rejected input left instances behind: %+v", list)
			}
		})
	}
}

func TestRegisterRejectsDuplicateIDAndKeepsOriginal(t *testing.T) {
	st := newFactoryStore(t)
	key := testKey(t)
	ctx := context.Background()
	first := validInput()
	first.ID = "inst1"
	first.Host = "first.example"
	original, err := Register(ctx, st, key, first)
	if err != nil {
		t.Fatalf("first register: %v", err)
	}
	second := validInput()
	second.ID = "inst1"
	second.Host = "second.example"
	second.SQLPassword = "Different-Secret!"
	if _, err := Register(ctx, st, key, second); err == nil {
		t.Fatal("duplicate id accepted")
	} else if strings.Contains(err.Error(), second.SQLPassword) || strings.Contains(err.Error(), testPassword) {
		t.Fatalf("error leaks password: %v", err)
	}
	stored, err := st.GetInstance(ctx, "inst1")
	if err != nil {
		t.Fatal(err)
	}
	if stored.Host != "first.example" || !bytes.Equal(stored.SQLPasswordEnc, original.SQLPasswordEnc) {
		t.Fatalf("failed duplicate registration changed stored row: %+v", stored)
	}
}

func TestRegisterRejectsBadMasterKeyWithoutStoring(t *testing.T) {
	for _, key := range [][]byte{nil, make([]byte, 16), make([]byte, 33)} {
		st := newFactoryStore(t)
		in := validInput()
		in.ID = "inst1"
		if _, err := Register(context.Background(), st, key, in); err == nil {
			t.Fatalf("master key len %d accepted", len(key))
		} else if strings.Contains(err.Error(), testPassword) {
			t.Fatalf("error leaks password: %v", err)
		}
		list, err := st.ListInstances(context.Background())
		if err != nil {
			t.Fatal(err)
		}
		if len(list) != 0 {
			t.Fatalf("rejected register left instances behind: %+v", list)
		}
	}
}

func TestRegisterDuplicateIsErrInstanceExists(t *testing.T) {
	st := newFactoryStore(t)
	in := validInput()
	in.ID = "dup1"
	if _, err := Register(context.Background(), st, testKey(t), in); err != nil {
		t.Fatal(err)
	}
	_, err := Register(context.Background(), st, testKey(t), in)
	if !errors.Is(err, store.ErrInstanceExists) {
		t.Fatalf("duplicate error = %v, want store.ErrInstanceExists", err)
	}
}

func TestRegisterConcurrentDuplicateExactlyOneWins(t *testing.T) {
	st := newFactoryStore(t)
	key := testKey(t)
	const n = 8
	var wg sync.WaitGroup
	var ok, exists atomic.Int32
	for i := 0; i < n; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			in := validInput()
			in.ID = "race"
			_, err := Register(context.Background(), st, key, in)
			switch {
			case err == nil:
				ok.Add(1)
			case errors.Is(err, store.ErrInstanceExists):
				exists.Add(1)
			default:
				t.Errorf("unexpected error: %v", err)
			}
		}()
	}
	wg.Wait()
	if ok.Load() != 1 || exists.Load() != n-1 {
		t.Fatalf("ok=%d exists=%d, want 1 and %d", ok.Load(), exists.Load(), n-1)
	}
}

func TestRegisterLongNameSlugFitsIDLimit(t *testing.T) {
	st := newFactoryStore(t)
	in := validInput()
	in.Name = strings.Repeat("a", 63) + " bbbb"
	got, err := Register(context.Background(), st, testKey(t), in)
	if err != nil {
		t.Fatalf("register long name: %v", err)
	}
	if len(got.ID) > 64 || strings.HasSuffix(got.ID, "-") || got.ID != strings.Repeat("a", 63) {
		t.Fatalf("derived id = %q (len %d)", got.ID, len(got.ID))
	}
	in2 := validInput()
	in2.Name = "x"
	in2.ID = strings.Repeat("a", 65)
	if _, err := Register(context.Background(), st, testKey(t), in2); err == nil {
		t.Fatal("65-byte explicit id accepted")
	}
}

func TestRegisterValidationErrorIsTyped(t *testing.T) {
	st := newFactoryStore(t)
	in := validInput()
	in.Host = ""
	_, err := Register(context.Background(), st, testKey(t), in)
	var ve *ValidationError
	if !errors.As(err, &ve) {
		t.Fatalf("error = %v, want *ValidationError", err)
	}
	if errors.Is(err, store.ErrInstanceExists) {
		t.Fatal("validation error reported as duplicate")
	}
}

func TestRegisterAuditPathAndSQLAuth(t *testing.T) {
	ctx := context.Background()
	cases := []struct {
		name     string
		mutate   func(*InstanceInput)
		wantAuth string
		wantPath string
	}{
		{"sql user defaults to sql", func(in *InstanceInput) {}, "sql", ""},
		{"no user defaults to windows", func(in *InstanceInput) { in.SQLUsername, in.SQLPassword = "", "" }, "windows", ""},
		{"explicit windows with audit path", func(in *InstanceInput) {
			in.SQLUsername, in.SQLPassword = "", ""
			in.SQLAuth = "windows"
			in.AuditPath = " D:\\Audit\\*.sqlaudit "
		}, "windows", "D:\\Audit\\*.sqlaudit"},
		{"explicit sql", func(in *InstanceInput) { in.SQLAuth = "SQL" }, "sql", ""},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			st := newFactoryStore(t)
			in := validInput()
			in.ID = "x"
			tc.mutate(&in)
			got, err := Register(ctx, st, testKey(t), in)
			if err != nil {
				t.Fatal(err)
			}
			stored, err := st.GetInstance(ctx, "x")
			if err != nil {
				t.Fatal(err)
			}
			if got.SQLAuth != tc.wantAuth || stored.SQLAuth != tc.wantAuth || stored.AuditPath != tc.wantPath {
				t.Fatalf("got %+v stored %+v, want auth %q path %q", got, stored, tc.wantAuth, tc.wantPath)
			}
		})
	}
}

func TestRegisterRejectsBadAuditPathAndSQLAuth(t *testing.T) {
	for name, mutate := range map[string]func(*InstanceInput){
		"bad auth":        func(in *InstanceInput) { in.SQLAuth = "kerberos" },
		"newline in path": func(in *InstanceInput) { in.AuditPath = "D:\\a\nCATEGORIES=x" },
		"quote in path":   func(in *InstanceInput) { in.AuditPath = "D:\\a'b" },
		"too long path":   func(in *InstanceInput) { in.AuditPath = strings.Repeat("a", 300) },
	} {
		t.Run(name, func(t *testing.T) {
			st := newFactoryStore(t)
			in := validInput()
			in.ID = "x"
			mutate(&in)
			_, err := Register(context.Background(), st, testKey(t), in)
			var ve *ValidationError
			if !errors.As(err, &ve) {
				t.Fatalf("error = %v, want *ValidationError", err)
			}
			if _, err := st.GetInstance(context.Background(), "x"); err == nil {
				t.Fatal("rejected input was stored")
			}
		})
	}
}

func TestRegisterAuditPathRequiresFilePattern(t *testing.T) {
	const wantErr = "audit_path must be a file pattern such as F:\\SQLAudit\\*.sqlaudit (not just the folder)"
	cases := []struct {
		name    string
		path    string
		wantErr bool
	}{
		{"empty is allowed", "", false},
		{"wildcard pattern", `F:\SQLAudit\*.sqlaudit`, false},
		{"explicit sqlaudit suffix", `F:\SQLAudit\TEST.sqlaudit`, false},
		{"bare folder", `D:\SqlAudit`, true},
		{"bare folder with trailing slash", `D:\SqlAudit\`, true},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			st := newFactoryStore(t)
			in := validInput()
			in.ID = "x"
			in.AuditPath = tc.path
			_, err := Register(context.Background(), st, testKey(t), in)
			if tc.wantErr {
				var ve *ValidationError
				if !errors.As(err, &ve) {
					t.Fatalf("error = %v, want *ValidationError", err)
				}
				if err.Error() != wantErr {
					t.Fatalf("error = %q, want %q", err.Error(), wantErr)
				}
				if _, err := st.GetInstance(context.Background(), "x"); err == nil {
					t.Fatal("rejected audit path was stored")
				}
				return
			}
			if err != nil {
				t.Fatalf("register valid audit path %q: %v", tc.path, err)
			}
			stored, err := st.GetInstance(context.Background(), "x")
			if err != nil {
				t.Fatal(err)
			}
			if stored.AuditPath != tc.path {
				t.Fatalf("audit_path = %q, want %q", stored.AuditPath, tc.path)
			}
		})
	}
}
