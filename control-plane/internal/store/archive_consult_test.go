package store

import (
	"context"
	"path/filepath"
	"testing"
	"time"
)

func TestListArchiveUnitsNewestFirstPagedAndRange(t *testing.T) {
	ctx := context.Background()
	s, _ := openStorageTemp(t)
	at := time.Date(2026, 4, 1, 0, 0, 0, 0, time.UTC)
	for _, d := range []string{"2026-03-01", "2026-03-02", "2026-03-03"} {
		if err := s.PutArchivedDay(ctx, ArchivedDay{Day: d, Rows: 2, Status: ArchiveStatusArchived, VerifiedAt: at, Path: "p/" + d}); err != nil {
			t.Fatal(err)
		}
	}
	if err := s.PutArchivedSegment(ctx, ArchivedSegment{ArchivedDay: ArchivedDay{Day: "2026-03-02", Rows: 1, Status: ArchiveStatusVerified}, Seq: 1}); err != nil {
		t.Fatal(err)
	}
	got, total, err := s.ListArchiveUnits(ctx, 3, 0)
	if err != nil || total != 4 || len(got) != 3 {
		t.Fatalf("page 1 = %d items total %d, %v", len(got), total, err)
	}
	order := []struct {
		day string
		seq int
	}{{"2026-03-03", 0}, {"2026-03-02", 1}, {"2026-03-02", 0}}
	for i, want := range order {
		if got[i].Day != want.day || got[i].Seq != want.seq {
			t.Fatalf("item %d = %s/%d, want %s/%d", i, got[i].Day, got[i].Seq, want.day, want.seq)
		}
	}
	rest, total, err := s.ListArchiveUnits(ctx, 3, 3)
	if err != nil || total != 4 || len(rest) != 1 || rest[0].Day != "2026-03-01" {
		t.Fatalf("page 2 = %+v total %d, %v", rest, total, err)
	}
	inRange, err := s.ArchiveUnitsInRange(ctx, "2026-03-02", "2026-03-02")
	if err != nil || len(inRange) != 2 || inRange[0].Seq != 0 || inRange[1].Seq != 1 {
		t.Fatalf("range = %+v, %v; want day file then late segment", inRange, err)
	}
	if err := s.PutArchivedUnit(ctx, ArchivedSegment{ArchivedDay: ArchivedDay{Day: "2026-03-02", Rows: 9, Status: ArchiveStatusFailed}, Seq: 1}); err != nil {
		t.Fatal(err)
	}
	inRange, _ = s.ArchiveUnitsInRange(ctx, "2026-03-02", "2026-03-02")
	if inRange[1].Rows != 9 || inRange[1].Status != ArchiveStatusFailed {
		t.Fatalf("PutArchivedUnit segment = %+v", inRange[1])
	}
}

func TestOpenConsultSearchesWithLikeAndIsSeparate(t *testing.T) {
	ctx := context.Background()
	main, mainPath := openStorageTemp(t)
	path := filepath.Join(t.TempDir(), "consult.db")
	c, err := OpenConsult(path)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = c.Close() }()
	at := time.Date(2026, 3, 2, 8, 0, 0, 0, time.UTC)
	if acc, dup, rej, err := c.InsertBatch(ctx, []Event{dayEvent("a", 1, at), dayEvent("b", 2, at.Add(time.Second))}); err != nil || acc != 2 || dup+rej != 0 {
		t.Fatalf("load = %d %d %d %v", acc, dup, rej, err)
	}
	evs, total, err := c.QueryEvents(ctx, EventFilter{Query: "rchus"})
	if err != nil || total != 2 || len(evs) != 2 || evs[0].ID != "b" {
		t.Fatalf("substring q = %d events total %d, %v; want LIKE substring semantics, newest first", len(evs), total, err)
	}
	if _, total, _ := main.QueryEvents(ctx, EventFilter{}); total != 0 {
		t.Fatalf("main database got %d events", total)
	}
	_ = mainPath
}
