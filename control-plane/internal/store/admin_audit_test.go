package store

import (
	"context"
	"testing"
	"time"
)

func TestAdminAuditStoreListAndPagination(t *testing.T) {
	st, ctx := openTest(t), context.Background()
	base := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
	for i := 1; i <= 5; i++ {
		if err := st.InsertAdminAudit(ctx, AdminAuditEntry{
			At: base.Add(time.Duration(i) * time.Minute), Actor: "token de administrador",
			Method: "POST", Path: "/api/auth/tokens", Status: 200 + i,
		}); err != nil {
			t.Fatalf("insert %d: %v", i, err)
		}
	}
	page, hasMore, err := st.ListAdminAudit(ctx, 0, 2)
	if err != nil || !hasMore || len(page) != 2 {
		t.Fatalf("page1 = %+v hasMore %v err %v", page, hasMore, err)
	}
	if page[0].ID != 5 || page[1].ID != 4 || !page[0].At.Equal(base.Add(5*time.Minute)) ||
		page[0].Actor != "token de administrador" || page[0].Method != "POST" || page[0].Path != "/api/auth/tokens" || page[0].Status != 205 {
		t.Fatalf("page1 entries = %+v", page)
	}
	page, hasMore, err = st.ListAdminAudit(ctx, 4, 2)
	if err != nil || !hasMore || len(page) != 2 || page[0].ID != 3 || page[1].ID != 2 {
		t.Fatalf("page2 = %+v hasMore %v err %v", page, hasMore, err)
	}
	page, hasMore, err = st.ListAdminAudit(ctx, 2, 2)
	if err != nil || hasMore || len(page) != 1 || page[0].ID != 1 {
		t.Fatalf("page3 = %+v hasMore %v err %v", page, hasMore, err)
	}
	empty, hasMore, err := st.ListAdminAudit(ctx, 1, 10)
	if err != nil || hasMore || empty == nil || len(empty) != 0 {
		t.Fatalf("empty = %#v hasMore %v err %v", empty, hasMore, err)
	}
}

func TestPruneAdminAuditRetention(t *testing.T) {
	t.Run("deletes older than 90 days and keeps the boundary", func(t *testing.T) {
		st, ctx := openTest(t), context.Background()
		now := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
		for _, at := range []time.Time{now.Add(-91 * 24 * time.Hour), now.Add(-AdminAuditRetention), now.Add(-89 * 24 * time.Hour)} {
			if err := st.InsertAdminAudit(ctx, AdminAuditEntry{At: at, Actor: "a", Method: "POST", Path: "/api/x", Status: 200}); err != nil {
				t.Fatal(err)
			}
		}
		deleted, err := st.PruneAdminAudit(ctx, now)
		if err != nil || deleted != 1 {
			t.Fatalf("prune = %d, %v; want 1", deleted, err)
		}
		left, hasMore, err := st.ListAdminAudit(ctx, 0, 10)
		if err != nil || hasMore || len(left) != 2 {
			t.Fatalf("remaining = %+v hasMore %v err %v", left, hasMore, err)
		}
	})

	t.Run("keeps the newest 10000", func(t *testing.T) {
		st, ctx := openTest(t), context.Background()
		now := time.Date(2026, 3, 1, 10, 0, 0, 0, time.UTC)
		tx, err := st.db.BeginTx(ctx, nil)
		if err != nil {
			t.Fatal(err)
		}
		for i := 0; i < AdminAuditKeep+5; i++ {
			if _, err := tx.ExecContext(ctx, `INSERT INTO admin_audit (at, actor, method, path, status) VALUES (?, ?, ?, ?, ?)`,
				now.Format(timeLayout), "a", "POST", "/api/x", 200); err != nil {
				_ = tx.Rollback()
				t.Fatal(err)
			}
		}
		if err := tx.Commit(); err != nil {
			t.Fatal(err)
		}
		deleted, err := st.PruneAdminAudit(ctx, now)
		if err != nil || deleted != 5 {
			t.Fatalf("prune = %d, %v; want 5", deleted, err)
		}
		left, hasMore, err := st.ListAdminAudit(ctx, 0, AdminAuditKeep+10)
		if err != nil || hasMore || len(left) != AdminAuditKeep {
			t.Fatalf("remaining = %d hasMore %v err %v; want %d", len(left), hasMore, err, AdminAuditKeep)
		}
		if left[0].ID != AdminAuditKeep+5 || left[len(left)-1].ID != 6 {
			t.Fatalf("kept ids = newest %d oldest %d, want newest %d oldest 6", left[0].ID, left[len(left)-1].ID, AdminAuditKeep+5)
		}
	})
}
