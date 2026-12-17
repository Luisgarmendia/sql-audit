package ingest

import "testing"

// TestInventoryCapProductionLimits pins the production snapshot caps from S5
// and L7. Boundary behavior is covered with small limits in inventory_test.go.
func TestInventoryCapProductionLimits(t *testing.T) {
	if maxInventoryTables != 50_000 {
		t.Fatalf("maxInventoryTables = %d, want 50000", maxInventoryTables)
	}
	if maxInventoryColumns != 2_000_000 {
		t.Fatalf("maxInventoryColumns = %d, want 2000000", maxInventoryColumns)
	}
	s := NewServer(nil, nil, nil)
	if s.inventoryMaxTables != 50_000 || s.inventoryMaxColumns != 2_000_000 {
		t.Fatalf("default server limits = %d/%d, want 50000/2000000", s.inventoryMaxTables, s.inventoryMaxColumns)
	}
}
