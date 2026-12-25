package ingest

import (
	"encoding/json"
	"errors"
	"io"
	"unicode/utf8"

	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/peer"
	"google.golang.org/grpc/status"

	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/store"
)

// Baseline snapshot caps, matching the agent and the contract.
const (
	maxBaselineItems      = 50_000
	maxBaselineKeyBytes   = 256
	maxBaselineValueBytes = 1000
)

func validBaselineValue(value string) bool {
	if value == "" || !utf8.ValidString(value) || len(value) > maxBaselineValueBytes {
		return false
	}
	var obj map[string]json.RawMessage
	if err := json.Unmarshal([]byte(value), &obj); err != nil || obj == nil {
		return false
	}
	return true
}

func baselineStringTuple(s string, n int) bool {
	if s == "" || !utf8.ValidString(s) || len(s) > maxBaselineKeyBytes {
		return false
	}
	var parts []json.RawMessage
	if err := json.Unmarshal([]byte(s), &parts); err != nil || len(parts) != n {
		return false
	}
	for _, raw := range parts {
		var v string
		if err := json.Unmarshal(raw, &v); err != nil || v == "" {
			return false
		}
	}
	return true
}

func baselinePermissionTuple(s string) bool {
	if s == "" || !utf8.ValidString(s) || len(s) > maxBaselineKeyBytes {
		return false
	}
	var parts []json.RawMessage
	if err := json.Unmarshal([]byte(s), &parts); err != nil || len(parts) != 5 {
		return false
	}
	for i := range 3 {
		var v string
		if err := json.Unmarshal(parts[i], &v); err != nil || v == "" {
			return false
		}
	}
	for i := 3; i < 5; i++ {
		var n int64
		if err := json.Unmarshal(parts[i], &n); err != nil {
			return false
		}
	}
	return true
}

func validBaselineKey(section, key string) bool {
	if key == "" || !utf8.ValidString(key) || len(key) > maxBaselineKeyBytes {
		return false
	}
	switch section {
	case "server_permissions", "db_permissions":
		return baselinePermissionTuple(key)
	case "server_roles", "db_roles":
		return baselineStringTuple(key, 2)
	}
	return true
}

// ReportBaseline receives a complete read-only baseline snapshot streamed by an
// authenticated agent. The stored snapshot is replaced only when the final
// batch says complete; any error or incomplete stream leaves the previous
// snapshot untouched.
func (s *Server) ReportBaseline(stream pb.AuditService_ReportBaselineServer) error {
	ctx := stream.Context()
	identity, serial, err := s.identifyCert(ctx)
	if err != nil {
		return err
	}
	remote := ""
	if p, ok := peer.FromContext(ctx); ok {
		remote = remoteAddr(p)
	}
	var (
		instanceID string
		items      []store.BaselineItem
		total      int
		skipped    int
		complete   bool
	)
	for {
		batch, err := stream.Recv()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			return err
		}
		id := batch.GetInstanceId()
		if id == "" {
			return status.Error(codes.InvalidArgument, "instance_id is required")
		}
		if checkClaim(identity, id) != nil {
			return s.denyClaim(identity, id)
		}
		if instanceID == "" {
			instanceID = id
		} else if id != instanceID {
			return status.Error(codes.PermissionDenied, "instance id must not change within a baseline stream")
		}
		if complete {
			return status.Error(codes.InvalidArgument, "baseline batch after complete")
		}
		section := batch.GetSection()
		if !store.BaselineSections[section] {
			return status.Error(codes.InvalidArgument, "invalid baseline section")
		}
		database := batch.GetDatabaseName()
		if store.IsBaselineDBSection(section) {
			if database == "" {
				return status.Error(codes.InvalidArgument, "database_name is required")
			}
		} else if database != "" {
			return status.Error(codes.InvalidArgument, "database_name must be empty for server-level sections")
		}
		incoming := batch.GetItems()
		if len(incoming) > maxBaselineItems-total {
			return status.Error(codes.ResourceExhausted, "baseline snapshot has too many items")
		}
		total += len(incoming)
		for _, item := range incoming {
			if item == nil {
				skipped++
				continue
			}
			key, value := item.GetKey(), item.GetValue()
			if len(key) > maxBaselineKeyBytes || len(value) > maxBaselineValueBytes {
				return status.Error(codes.ResourceExhausted, "baseline item key or value exceeds its byte limit")
			}
			if !validBaselineKey(section, key) || !validBaselineValue(value) {
				skipped++
				continue
			}
			items = append(items, store.BaselineItem{Section: section, DatabaseName: database, Key: key, Value: value})
		}
		if batch.GetComplete() {
			complete = true
		}
	}
	if !complete {
		return status.Error(codes.InvalidArgument, "baseline stream ended before the final batch")
	}
	if serial != "" {
		if err := s.checkCert(ctx, identity, serial, remote); err != nil {
			return err
		}
	}
	now := s.now().UTC()
	changes, err := s.store.ReplaceBaseline(ctx, instanceID, items, now)
	if err != nil {
		s.log.Error("replace baseline failed", "instance_id", instanceID, "agent_id", agentID(identity, instanceID), "error", err)
		return status.Error(codes.Internal, "store baseline failed")
	}
	if skipped > 0 {
		s.log.Warn("baseline items skipped: malformed key or value", "instance_id", instanceID,
			"agent_id", agentID(identity, instanceID), "skipped", skipped)
	}
	s.log.Info("baseline reported", "instance_id", instanceID, "agent_id", agentID(identity, instanceID),
		"items", len(items), "changes", changes, "skipped", skipped)
	return stream.SendAndClose(&pb.BaselineSummary{Items: int64(len(items))})
}
