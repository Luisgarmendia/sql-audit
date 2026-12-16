package factory

import (
	"bytes"
	"context"
	"database/sql"
	"errors"
	"strings"
	"testing"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

func seededInstance(t *testing.T, st *store.Store, key []byte, in InstanceInput) Instance {
	t.Helper()
	if in.ID == "" {
		in.ID = "inst-1"
	}
	return func() Instance {
		got, err := Register(context.Background(), st, key, in)
		if err != nil {
			t.Fatalf("seed register: %v", err)
		}
		return got
	}()
}

func ptrString(v string) *string { return &v }
func ptrInt(v int) *int          { return &v }

func TestUpdatePartialUpdateKeepsUnchangedFields(t *testing.T) {
	st := newFactoryStore(t)
	key := testKey(t)
	ctx := context.Background()
	in := validInput()
	in.ID = "inst-1"
	in.Environment = "dev"
	in.Categories = "login,ddl"
	in.AuditPath = `D:\OldAudit\*.sqlaudit`
	original := seededInstance(t, st, key, in)

	oldUpdated := time.Date(2020, 1, 2, 3, 4, 5, 0, time.UTC)
	original.UpdatedAt = oldUpdated
	if err := st.SaveInstance(ctx, original); err != nil {
		t.Fatalf("save original timestamp: %v", err)
	}

	got, err := Update(ctx, st, key, "inst-1", UpdateInput{
		Name:        ptrString("Renamed"),
		Environment: ptrString("prod"),
	})
	if err != nil {
		t.Fatalf("update: %v", err)
	}
	if got.ID != "inst-1" || got.Name != "Renamed" || got.Environment != "prod" {
		t.Fatalf("updated fields wrong: %+v", got)
	}
	if got.Host != original.Host || got.Port != original.Port || got.Engine != "sqlserver" ||
		got.SQLUsername != original.SQLUsername || got.SQLAuth != original.SQLAuth ||
		got.AuditPath != original.AuditPath || got.Categories != original.Categories {
		t.Fatalf("partial update changed unrelated fields: got %+v original %+v", got, original)
	}
	if !got.CreatedAt.Equal(original.CreatedAt) {
		t.Fatalf("created_at changed: got %v want %v", got.CreatedAt, original.CreatedAt)
	}
	if !got.UpdatedAt.After(oldUpdated) {
		t.Fatalf("updated_at = %v, want after %v", got.UpdatedAt, oldUpdated)
	}
	if !bytes.Equal(got.SQLPasswordEnc, original.SQLPasswordEnc) {
		t.Fatal("omitted password replaced the stored ciphertext")
	}
	stored, err := st.GetInstance(ctx, "inst-1")
	if err != nil {
		t.Fatalf("get stored: %v", err)
	}
	if stored.Name != "Renamed" || stored.Environment != "prod" ||
		stored.Host != original.Host || stored.Port != original.Port ||
		!bytes.Equal(stored.SQLPasswordEnc, original.SQLPasswordEnc) ||
		!stored.CreatedAt.Equal(original.CreatedAt) {
		t.Fatalf("stored row mismatch: %+v", stored)
	}
}

func TestUpdateNormalizesAllEditableFields(t *testing.T) {
	st := newFactoryStore(t)
	key := testKey(t)
	ctx := context.Background()
	in := validInput()
	in.ID = "inst-1"
	original := seededInstance(t, st, key, in)

	newPassword := "New-Secret!"
	got, err := Update(ctx, st, key, "inst-1", UpdateInput{
		Name:        ptrString("  Renamed  "),
		Host:        ptrString("  new.example  "),
		Port:        ptrInt(0),
		Environment: ptrString("  staging  "),
		SQLAuth:     ptrString(" SQL "),
		SQLUsername: ptrString("newuser"),
		SQLPassword: ptrString(newPassword),
		Categories:  ptrString(" Admin, ddl ,admin "),
		AuditPath:   ptrString(`  D:\NewAudit\*.sqlaudit  `),
	})
	if err != nil {
		t.Fatalf("update: %v", err)
	}
	if got.ID != "inst-1" || got.Name != "Renamed" || got.Host != "new.example" ||
		got.Port != 1433 || got.Environment != "staging" || got.SQLAuth != "sql" ||
		got.SQLUsername != "newuser" || got.Categories != "admin,ddl" ||
		got.AuditPath != `D:\NewAudit\*.sqlaudit` {
		t.Fatalf("normalization mismatch: %+v", got)
	}
	if bytes.Equal(got.SQLPasswordEnc, original.SQLPasswordEnc) {
		t.Fatal("new password did not replace the stored ciphertext")
	}
	if bytes.Contains(got.SQLPasswordEnc, []byte(newPassword)) {
		t.Fatal("stored blob contains plaintext password")
	}
	pt, err := openSecret(key, got.SQLPasswordEnc)
	if err != nil {
		t.Fatalf("decrypt updated password: %v", err)
	}
	if string(pt) != newPassword {
		t.Fatalf("decrypted password = %q, want %q", pt, newPassword)
	}
	stored, err := st.GetInstance(ctx, "inst-1")
	if err != nil {
		t.Fatal(err)
	}
	if stored.Name != got.Name || stored.Host != got.Host || stored.Port != got.Port ||
		stored.Environment != got.Environment || stored.SQLAuth != got.SQLAuth ||
		stored.SQLUsername != got.SQLUsername || stored.Categories != got.Categories ||
		stored.AuditPath != got.AuditPath || !bytes.Equal(stored.SQLPasswordEnc, got.SQLPasswordEnc) {
		t.Fatalf("stored row mismatch: %+v", stored)
	}
}

func TestUpdatePasswordKeepReplaceClear(t *testing.T) {
	ctx := context.Background()
	t.Run("omitted keeps stored password", func(t *testing.T) {
		st := newFactoryStore(t)
		key := testKey(t)
		original := seededInstance(t, st, key, validInput())
		got, err := Update(ctx, st, key, "inst-1", UpdateInput{Name: ptrString("Renamed")})
		if err != nil {
			t.Fatal(err)
		}
		if !bytes.Equal(got.SQLPasswordEnc, original.SQLPasswordEnc) {
			t.Fatal("omitted password changed stored ciphertext")
		}
	})
	t.Run("empty string keeps stored password", func(t *testing.T) {
		st := newFactoryStore(t)
		key := testKey(t)
		original := seededInstance(t, st, key, validInput())
		got, err := Update(ctx, st, key, "inst-1", UpdateInput{SQLPassword: ptrString("")})
		if err != nil {
			t.Fatal(err)
		}
		if !bytes.Equal(got.SQLPasswordEnc, original.SQLPasswordEnc) {
			t.Fatal("empty password changed stored ciphertext")
		}
	})
	t.Run("non-empty replaces stored password", func(t *testing.T) {
		st := newFactoryStore(t)
		key := testKey(t)
		original := seededInstance(t, st, key, validInput())
		newPassword := "Replacement-Secret!"
		got, err := Update(ctx, st, key, "inst-1", UpdateInput{SQLPassword: ptrString(newPassword)})
		if err != nil {
			t.Fatal(err)
		}
		if bytes.Equal(got.SQLPasswordEnc, original.SQLPasswordEnc) {
			t.Fatal("new password left old ciphertext in place")
		}
		if bytes.Contains(got.SQLPasswordEnc, []byte(newPassword)) ||
			bytes.Contains(got.SQLPasswordEnc, []byte(testPassword)) {
			t.Fatal("stored blob contains plaintext password")
		}
		pt, err := openSecret(key, got.SQLPasswordEnc)
		if err != nil {
			t.Fatal(err)
		}
		if string(pt) != newPassword {
			t.Fatalf("decrypted password = %q", pt)
		}
	})
	t.Run("switching to windows clears username and password", func(t *testing.T) {
		st := newFactoryStore(t)
		key := testKey(t)
		original := seededInstance(t, st, key, validInput())
		got, err := Update(ctx, st, key, "inst-1", UpdateInput{
			SQLAuth:     ptrString("Windows"),
			SQLUsername: ptrString("ignored"),
			SQLPassword: ptrString("ignored-password"),
		})
		if err != nil {
			t.Fatal(err)
		}
		if got.SQLAuth != "windows" || got.SQLUsername != "" || got.SQLPasswordEnc != nil {
			t.Fatalf("credentials not cleared: %+v", got)
		}
		if !got.CreatedAt.Equal(original.CreatedAt) {
			t.Fatalf("created_at changed: %v", got.CreatedAt)
		}
		stored, err := st.GetInstance(ctx, "inst-1")
		if err != nil {
			t.Fatal(err)
		}
		if stored.SQLAuth != "windows" || stored.SQLUsername != "" || stored.SQLPasswordEnc != nil {
			t.Fatalf("stored credentials not cleared: %+v", stored)
		}
	})
}

func TestUpdateSwitchToSQLRequiresUsername(t *testing.T) {
	ctx := context.Background()
	st := newFactoryStore(t)
	key := testKey(t)
	in := InstanceInput{
		ID: "win-1", Name: "Win 1", Engine: "sqlserver", Host: "win.example",
		SQLAuth: "windows",
	}
	if _, err := Register(ctx, st, key, in); err != nil {
		t.Fatal(err)
	}
	before, err := st.GetInstance(ctx, "win-1")
	if err != nil {
		t.Fatal(err)
	}

	_, err = Update(ctx, st, key, "win-1", UpdateInput{SQLAuth: ptrString("sql")})
	var ve *ValidationError
	if !errors.As(err, &ve) {
		t.Fatalf("error = %v, want *ValidationError", err)
	}
	after, err := st.GetInstance(ctx, "win-1")
	if err != nil {
		t.Fatal(err)
	}
	if after.SQLAuth != before.SQLAuth || after.SQLUsername != before.SQLUsername ||
		!bytes.Equal(after.SQLPasswordEnc, before.SQLPasswordEnc) ||
		!after.UpdatedAt.Equal(before.UpdatedAt) {
		t.Fatalf("rejected update changed stored row: before %+v after %+v", before, after)
	}

	got, err := Update(ctx, st, key, "win-1", UpdateInput{
		SQLAuth:     ptrString("sql"),
		SQLUsername: ptrString("sa"),
		SQLPassword: ptrString("Secret-Pw!"),
	})
	if err != nil {
		t.Fatalf("update with username: %v", err)
	}
	if got.SQLAuth != "sql" || got.SQLUsername != "sa" || len(got.SQLPasswordEnc) == 0 {
		t.Fatalf("unexpected updated credentials: %+v", got)
	}

	_, err = Update(ctx, st, key, "win-1", UpdateInput{SQLUsername: ptrString("  ")})
	if !errors.As(err, &ve) {
		t.Fatalf("blank username error = %v, want *ValidationError", err)
	}
	stored, err := st.GetInstance(ctx, "win-1")
	if err != nil {
		t.Fatal(err)
	}
	if stored.SQLUsername != "sa" || len(stored.SQLPasswordEnc) == 0 {
		t.Fatalf("rejected blank username changed stored row: %+v", stored)
	}
}

func TestUpdateRejectsInvalidInputAndLeavesStoreUnchanged(t *testing.T) {
	longPath := strings.Repeat("a", 300)
	leakPassword := "Leaky-Secret!"
	cases := []struct {
		name  string
		patch UpdateInput
	}{
		{"empty host", UpdateInput{Host: ptrString("")}},
		{"whitespace host", UpdateInput{Host: ptrString("   ")}},
		{"negative port", UpdateInput{Port: ptrInt(-1)}},
		{"port too large", UpdateInput{Port: ptrInt(70000)}},
		{"bad sql auth", UpdateInput{SQLAuth: ptrString("kerberos")}},
		{"unknown category", UpdateInput{Categories: ptrString("login,bogus")}},
		{"newline in audit path", UpdateInput{AuditPath: ptrString("D:\\a\nCATEGORIES=x")}},
		{"quote in audit path", UpdateInput{AuditPath: ptrString("D:\\a'b")}},
		{"too long audit path", UpdateInput{AuditPath: ptrString(longPath)}},
		{"bare audit folder", UpdateInput{AuditPath: ptrString(`D:\SqlAudit\`)}},
		{"bad host with password", UpdateInput{Host: ptrString(""), SQLPassword: ptrString(leakPassword)}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			st := newFactoryStore(t)
			key := testKey(t)
			ctx := context.Background()
			in := validInput()
			in.ID = "inst-1"
			seededInstance(t, st, key, in)
			before, err := st.GetInstance(ctx, "inst-1")
			if err != nil {
				t.Fatal(err)
			}
			_, err = Update(ctx, st, key, "inst-1", tc.patch)
			var ve *ValidationError
			if !errors.As(err, &ve) {
				t.Fatalf("error = %v, want *ValidationError", err)
			}
			if strings.Contains(err.Error(), testPassword) || strings.Contains(err.Error(), leakPassword) {
				t.Fatalf("error leaks password: %v", err)
			}
			after, err := st.GetInstance(ctx, "inst-1")
			if err != nil {
				t.Fatal(err)
			}
			if after.Name != before.Name || after.Host != before.Host || after.Port != before.Port ||
				after.Environment != before.Environment || after.SQLUsername != before.SQLUsername ||
				after.SQLAuth != before.SQLAuth || after.AuditPath != before.AuditPath ||
				after.Categories != before.Categories ||
				!bytes.Equal(after.SQLPasswordEnc, before.SQLPasswordEnc) ||
				!after.UpdatedAt.Equal(before.UpdatedAt) || !after.CreatedAt.Equal(before.CreatedAt) {
				t.Fatalf("rejected update changed stored row: before %+v after %+v", before, after)
			}
		})
	}
}

func TestUpdateRejectsBareAuditFolderWithClearError(t *testing.T) {
	st := newFactoryStore(t)
	key := testKey(t)
	ctx := context.Background()
	in := validInput()
	in.ID = "inst-1"
	seededInstance(t, st, key, in)
	before, err := st.GetInstance(ctx, "inst-1")
	if err != nil {
		t.Fatal(err)
	}

	_, err = Update(ctx, st, key, "inst-1", UpdateInput{AuditPath: ptrString(`D:\SqlAudit\`)})
	const want = "audit_path must be a file pattern such as F:\\SQLAudit\\*.sqlaudit (not just the folder)"
	if err == nil || err.Error() != want {
		t.Fatalf("error = %v, want %q", err, want)
	}
	var ve *ValidationError
	if !errors.As(err, &ve) {
		t.Fatalf("error = %v, want *ValidationError", err)
	}
	after, err := st.GetInstance(ctx, "inst-1")
	if err != nil {
		t.Fatal(err)
	}
	if after.AuditPath != before.AuditPath || !after.UpdatedAt.Equal(before.UpdatedAt) {
		t.Fatalf("rejected update changed stored row: before %+v after %+v", before, after)
	}

	good, err := Update(ctx, st, key, "inst-1", UpdateInput{AuditPath: ptrString(`F:\SQLAudit\*.sqlaudit`)})
	if err != nil {
		t.Fatalf("update valid pattern: %v", err)
	}
	if good.AuditPath != `F:\SQLAudit\*.sqlaudit` {
		t.Fatalf("audit_path = %q", good.AuditPath)
	}
}

func TestUpdateUnknownIDIsErrNoRows(t *testing.T) {
	st := newFactoryStore(t)
	key := testKey(t)
	_, err := Update(context.Background(), st, key, "missing", UpdateInput{Name: ptrString("x")})
	if !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("error = %v, want sql.ErrNoRows", err)
	}
	var ve *ValidationError
	if errors.As(err, &ve) {
		t.Fatalf("missing id reported as validation error: %v", err)
	}
	if _, err := st.GetInstance(context.Background(), "missing"); !errors.Is(err, sql.ErrNoRows) {
		t.Fatalf("update created a row for unknown id: %v", err)
	}
}

func TestUpdateRejectsBadMasterKeyWithoutStoring(t *testing.T) {
	for _, key := range [][]byte{nil, make([]byte, 16), make([]byte, 33)} {
		st := newFactoryStore(t)
		ctx := context.Background()
		in := validInput()
		in.ID = "inst-1"
		seededInstance(t, st, testKey(t), in)
		before, err := st.GetInstance(ctx, "inst-1")
		if err != nil {
			t.Fatal(err)
		}
		_, err = Update(ctx, st, key, "inst-1", UpdateInput{
			Name:        ptrString("Renamed"),
			SQLPassword: ptrString("New-Secret!"),
		})
		if err == nil {
			t.Fatalf("master key len %d accepted", len(key))
		}
		if strings.Contains(err.Error(), testPassword) || strings.Contains(err.Error(), "New-Secret!") {
			t.Fatalf("error leaks password: %v", err)
		}
		after, err := st.GetInstance(ctx, "inst-1")
		if err != nil {
			t.Fatal(err)
		}
		if after.Name != before.Name || !bytes.Equal(after.SQLPasswordEnc, before.SQLPasswordEnc) ||
			!after.UpdatedAt.Equal(before.UpdatedAt) {
			t.Fatalf("failed update changed stored row: before %+v after %+v", before, after)
		}
	}
}
