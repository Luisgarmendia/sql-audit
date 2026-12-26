package store

import (
	"context"
	"errors"
	"testing"
	"time"
)

func TestAPITokenStoreLifecycle(t *testing.T) {
	st, ctx := openTest(t), context.Background()
	now := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	exp := now.Add(time.Hour)
	mk := func(id, name, scope, hash string, created time.Time, expires *time.Time) APIToken {
		return APIToken{
			ID: id, Name: name, Scope: scope, TokenHash: hash, CreatedBy: "actor",
			CreatedAt: created, ExpiresAt: expires,
		}
	}
	one := mk("id-a", "one", APITokenScopeRead, "hash-a", now, &exp)
	two := mk("id-b", "two", APITokenScopeAdmin, "hash-b", now.Add(time.Minute), nil)
	three := mk("id-c", "three", APITokenScopeRead, "hash-c", now, nil)
	for _, tok := range []APIToken{one, two, three} {
		if err := st.CreateAPIToken(ctx, tok); err != nil {
			t.Fatalf("create %s: %v", tok.ID, err)
		}
	}
	got, err := st.APITokenByHash(ctx, "hash-a")
	if err != nil || got.ID != "id-a" || got.Name != "one" || got.Scope != APITokenScopeRead ||
		got.CreatedBy != "actor" || !got.CreatedAt.Equal(now) || got.ExpiresAt == nil || !got.ExpiresAt.Equal(exp) ||
		got.RevokedAt != nil || got.LastUsedAt != nil {
		t.Fatalf("by hash = %+v, %v", got, err)
	}
	if _, err := st.APITokenByHash(ctx, "missing"); !errors.Is(err, ErrAPITokenNotFound) {
		t.Fatalf("missing hash err = %v, want ErrAPITokenNotFound", err)
	}
	list, err := st.ListAPITokens(ctx)
	if err != nil || len(list) != 3 {
		t.Fatalf("list = %+v, %v", list, err)
	}
	if list[0].ID != "id-b" || list[1].ID != "id-c" || list[2].ID != "id-a" {
		t.Fatalf("list order = %+v, want newest created_at then newest inserted", []string{list[0].ID, list[1].ID, list[2].ID})
	}
	if list[0].ExpiresAt != nil || list[0].RevokedAt != nil || list[0].LastUsedAt != nil {
		t.Fatalf("nil timestamps did not round trip: %+v", list[0])
	}

	used := now.Add(2 * time.Minute)
	if err := st.TouchAPIToken(ctx, "id-a", used); err != nil {
		t.Fatalf("touch: %v", err)
	}
	got, err = st.APITokenByHash(ctx, "hash-a")
	if err != nil || got.LastUsedAt == nil || !got.LastUsedAt.Equal(used) {
		t.Fatalf("after touch = %+v, %v", got, err)
	}

	rotated, err := st.RotateAPIToken(ctx, "id-a", "hash-a2")
	if err != nil || rotated.TokenHash != "hash-a2" || rotated.LastUsedAt != nil || rotated.Name != "one" ||
		rotated.Scope != APITokenScopeRead || !rotated.CreatedAt.Equal(now) || rotated.ExpiresAt == nil || !rotated.ExpiresAt.Equal(exp) ||
		rotated.RevokedAt != nil {
		t.Fatalf("rotated = %+v, %v", rotated, err)
	}
	if _, err := st.APITokenByHash(ctx, "hash-a"); !errors.Is(err, ErrAPITokenNotFound) {
		t.Fatalf("old hash after rotate err = %v", err)
	}
	if _, err := st.APITokenByHash(ctx, "hash-a2"); err != nil {
		t.Fatalf("new hash after rotate: %v", err)
	}
	if _, err := st.RotateAPIToken(ctx, "missing", "hash-x"); !errors.Is(err, ErrAPITokenNotFound) {
		t.Fatalf("rotate missing err = %v, want ErrAPITokenNotFound", err)
	}

	revokedAt := now.Add(3 * time.Minute)
	revoked, err := st.RevokeAPIToken(ctx, "id-a", revokedAt)
	if err != nil || revoked.RevokedAt == nil || !revoked.RevokedAt.Equal(revokedAt) {
		t.Fatalf("revoked = %+v, %v", revoked, err)
	}
	again, err := st.RevokeAPIToken(ctx, "id-a", now.Add(4*time.Minute))
	if err != nil || again.RevokedAt == nil || !again.RevokedAt.Equal(revokedAt) {
		t.Fatalf("second revoke = %+v, %v; want original revoked_at", again, err)
	}
	if _, err := st.RevokeAPIToken(ctx, "missing", now); !errors.Is(err, ErrAPITokenNotFound) {
		t.Fatalf("revoke missing err = %v, want ErrAPITokenNotFound", err)
	}
	if _, err := st.RotateAPIToken(ctx, "id-a", "hash-a3"); !errors.Is(err, ErrAPITokenRevoked) {
		t.Fatalf("rotate revoked err = %v, want ErrAPITokenRevoked", err)
	}
	after, err := st.APITokenByHash(ctx, "hash-a2")
	if err != nil || after.RevokedAt == nil || !after.RevokedAt.Equal(revokedAt) {
		t.Fatalf("failed rotate changed token = %+v, %v", after, err)
	}
}

func TestListAPITokensEqualCreatedAtOrdersByInsertion(t *testing.T) {
	st, ctx := openTest(t), context.Background()
	created := time.Date(2026, 5, 1, 9, 1, 1, 0, time.UTC)
	// Insert in id-descending order so a lexical id tie breaker disagrees with
	// insertion order.
	for i, id := range []string{"id-z", "id-m", "id-a"} {
		tok := APIToken{
			ID: id, Name: id, Scope: APITokenScopeRead, TokenHash: "hash-" + id,
			CreatedBy: "actor", CreatedAt: created,
		}
		if err := st.CreateAPIToken(ctx, tok); err != nil {
			t.Fatalf("create %s (#%d): %v", id, i, err)
		}
	}
	list, err := st.ListAPITokens(ctx)
	if err != nil || len(list) != 3 {
		t.Fatalf("list = %+v, %v", list, err)
	}
	got := []string{list[0].ID, list[1].ID, list[2].ID}
	want := []string{"id-a", "id-m", "id-z"}
	if got[0] != want[0] || got[1] != want[1] || got[2] != want[2] {
		t.Fatalf("list order = %v, want newest inserted first %v", got, want)
	}
}
