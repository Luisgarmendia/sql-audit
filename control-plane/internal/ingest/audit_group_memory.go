package ingest

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/factory"
	"github.com/sqlaudit/control-plane/internal/store"
)

// recallAuditGroups remembers that instanceID reported the password change
// group, and marks state when the group is gone after having been seen, so the
// health package can tell a removed group from a script never re-applied.
// The memory belongs to one registration and SQL Server address, and is
// forgotten when the instance categories stop asking for the group. A failure
// is logged and leaves state unmarked.
func (s *Server) recallAuditGroups(ctx context.Context, instanceID string, state *store.SpecState) {
	warn := func(err error) {
		s.log.Warn("audit group memory failed", "instance_id", instanceID, "error", err)
	}
	inst, err := s.store.GetInstance(ctx, instanceID)
	if err != nil {
		if !errors.Is(err, sql.ErrNoRows) {
			warn(err)
		}
		return
	}
	memory, err := s.store.AuditGroupMemory(ctx, instanceID)
	if err != nil {
		warn(err)
		return
	}
	group := factory.PasswordChangeGroup
	if !slices.Contains(factory.ExpectedServerGroups(inst.Categories, 0).Required, group) {
		if memory != "" {
			if err := s.store.DeleteAuditGroupMemory(ctx, instanceID); err != nil {
				warn(err)
			}
		}
		return
	}
	i := slices.IndexFunc(state.ServerSpecs, func(sp store.ServerSpec) bool { return strings.EqualFold(sp.Name, factory.ServerSpecName) })
	if i < 0 {
		return
	}
	server := fmt.Sprintf("%s|%s|%d", inst.CreatedAt.UTC().Format(time.RFC3339Nano), inst.Host, inst.Port)
	present := slices.ContainsFunc(state.ServerSpecs[i].ActionGroups, func(g string) bool { return strings.EqualFold(g, group) })
	switch {
	case present && memory != server:
		if err := s.store.SetAuditGroupMemory(ctx, instanceID, server); err != nil {
			warn(err)
		}
	case !present && memory == server:
		state.ServerSpecs = append(state.ServerSpecs, store.ServerSpec{Name: store.RememberedGroupsSpec, ActionGroups: []string{group}})
	}
}
