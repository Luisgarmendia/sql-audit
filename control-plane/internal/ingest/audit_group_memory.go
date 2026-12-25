package ingest

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"sort"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/factory"
	"github.com/sqlaudit/control-plane/internal/store"
)

// auditGroupMemory remembers which script-dependent groups an instance has
// reported for one registration and SQL Server address.
type auditGroupMemory struct {
	server string
	groups map[string]bool
}

func parseAuditGroupMemory(v string) auditGroupMemory {
	m := auditGroupMemory{groups: map[string]bool{}}
	if v == "" {
		return m
	}
	if !strings.HasPrefix(v, "v2:") {
		// Legacy value: the server key alone meant the password group was seen.
		return auditGroupMemory{server: v, groups: map[string]bool{factory.PasswordChangeGroup: true}}
	}
	rest := strings.TrimPrefix(v, "v2:")
	server, csv, _ := strings.Cut(rest, "\x00")
	m.server = server
	for _, g := range strings.Split(csv, ",") {
		if g != "" {
			m.groups[g] = true
		}
	}
	return m
}

func encodeAuditGroupMemory(server string, groups map[string]bool) string {
	names := make([]string, 0, len(groups))
	for g, on := range groups {
		if on {
			names = append(names, g)
		}
	}
	sort.Strings(names)
	return "v2:" + server + "\x00" + strings.Join(names, ",")
}

// recallAuditGroups remembers that instanceID reported each script-dependent
// group (the password change group and the schema object permission group), and
// marks state when a group is gone after having been seen, so the health package
// can tell a removed group from a script never re-applied. The memory belongs to
// one registration and SQL Server address, and is forgotten when the instance
// categories stop asking for the groups. A failure is logged and leaves state
// unmarked.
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
	memoryASCII, err := s.store.AuditGroupMemory(ctx, instanceID)
	if err != nil {
		warn(err)
		return
	}
	required := factory.ExpectedServerGroups(inst.Categories, 0).Required
	var wanted []string
	for _, g := range []string{factory.PasswordChangeGroup, factory.SchemaObjectPermissionGroup} {
		for _, r := range required {
			if r == g {
				wanted = append(wanted, g)
				break
			}
		}
	}
	if len(wanted) == 0 {
		if memoryASCII != "" {
			if err := s.store.DeleteAuditGroupMemory(ctx, instanceID); err != nil {
				warn(err)
			}
		}
		return
	}
	i := -1
	for idx := range state.ServerSpecs {
		if strings.EqualFold(state.ServerSpecs[idx].Name, factory.ServerSpecName) {
			i = idx
			break
		}
	}
	if i < 0 {
		return
	}
	server := fmt.Sprintf("%s|%s|%d", inst.CreatedAt.UTC().Format(time.RFC3339Nano), inst.Host, inst.Port)
	mem := parseAuditGroupMemory(memoryASCII)
	sameServer := mem.server == server
	seen := mem.groups
	if !sameServer {
		seen = map[string]bool{}
	}
	present := state.ServerSpecs[i].ActionGroups
	has := func(group string) bool {
		for _, g := range present {
			if strings.EqualFold(g, group) {
				return true
			}
		}
		return false
	}
	next := map[string]bool{}
	writeNeeded := false
	for _, group := range wanted {
		isPresent := has(group)
		if isPresent {
			next[group] = true
			if !seen[group] {
				writeNeeded = true
			}
		} else if sameServer && seen[group] {
			state.ServerSpecs = append(state.ServerSpecs, store.ServerSpec{Name: store.RememberedGroupsSpec, ActionGroups: []string{group}})
			next[group] = true
		}
	}
	if writeNeeded {
		if err := s.store.SetAuditGroupMemory(ctx, instanceID, encodeAuditGroupMemory(server, next)); err != nil {
			warn(err)
		}
	}
}
