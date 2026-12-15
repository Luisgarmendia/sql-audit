// Package ingest implements the AuditService gRPC server that receives events,
// heartbeats and config requests from agents.
package ingest

import (
	"context"
	"errors"
	"io"
	"log/slog"
	"time"

	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"

	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/store"
)

// Store is the persistence the server needs; *store.Store satisfies it.
type Store interface {
	Insert(ctx context.Context, e store.Event) error
	UpsertAgent(ctx context.Context, agentID, instanceID, version string, now time.Time) error
}

// Server implements pb.AuditServiceServer.
type Server struct {
	pb.UnimplementedAuditServiceServer
	store Store
	log   *slog.Logger
	now   func() time.Time
}

// NewServer builds a Server. now supplies the ingest clock (use time.Now in production).
func NewServer(st Store, log *slog.Logger, now func() time.Time) *Server {
	return &Server{store: st, log: log, now: now}
}

var (
	engineNames = map[pb.Engine]string{
		pb.Engine_ENGINE_SQL_SERVER: "sql_server",
		pb.Engine_ENGINE_POSTGRES:   "postgres",
		pb.Engine_ENGINE_MYSQL:      "mysql",
		pb.Engine_ENGINE_ORACLE:     "oracle",
	}
	categoryNames = map[pb.Category]string{
		pb.Category_CATEGORY_LOGIN:      "login",
		pb.Category_CATEGORY_DDL:        "ddl",
		pb.Category_CATEGORY_DML:        "dml",
		pb.Category_CATEGORY_PERMISSION: "permission",
		pb.Category_CATEGORY_ADMIN:      "admin",
	}
)

// toStore validates e and maps it to a store event; ok is false for invalid events.
func toStore(e *pb.AuditEvent, receivedAt time.Time) (store.Event, bool) {
	engine, okE := engineNames[e.GetEngine()]
	category, okC := categoryNames[e.GetCategory()]
	if e.GetId() == "" || e.GetInstanceId() == "" || e.GetAction() == "" || e.GetOccurredAt() == nil || !okE || !okC {
		return store.Event{}, false
	}
	return store.Event{
		ID: e.GetId(), OccurredAt: e.GetOccurredAt().AsTime(), ReceivedAt: receivedAt,
		InstanceID: e.GetInstanceId(), DatabaseName: e.DatabaseName, Engine: engine, Category: category,
		Action: e.GetAction(), Principal: e.GetPrincipal(), ClientHost: e.ClientHost, ObjectName: e.ObjectName,
		Success: e.GetSuccess(), Severity: e.GetSeverity(), SessionID: e.GetSessionId(),
		SequenceNo: e.GetSequenceNo(), Raw: e.GetRaw(),
	}, true
}

// ReportEvents stores each streamed event. Re-delivered events (S8) count as
// accepted; only invalid events count as rejected.
func (s *Server) ReportEvents(stream pb.AuditService_ReportEventsServer) error {
	ctx := stream.Context()
	var accepted, rejected, duplicates uint64
	var instanceID string
	for {
		e, err := stream.Recv()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			return err
		}
		instanceID = e.GetInstanceId()
		se, ok := toStore(e, s.now().UTC())
		if !ok {
			rejected++
			continue
		}
		switch err := s.store.Insert(ctx, se); {
		case err == nil:
			accepted++
		case errors.Is(err, store.ErrDuplicateEvent):
			accepted++
			duplicates++
		default:
			s.log.Error("store event failed", "instance_id", se.InstanceID, "event_id", se.ID, "error", err)
			return status.Error(codes.Internal, "store event failed")
		}
	}
	s.log.Info("events reported", "instance_id", instanceID, "accepted", accepted,
		"duplicates", duplicates, "rejected", rejected)
	return stream.SendAndClose(&pb.ReportSummary{Accepted: accepted, Rejected: rejected})
}

// FetchConfig returns the default audit config for the instance: the v1
// prioritized categories (S7).
func (s *Server) FetchConfig(_ context.Context, req *pb.FetchConfigRequest) (*pb.AuditConfig, error) {
	if req.GetInstanceId() == "" {
		return nil, status.Error(codes.InvalidArgument, "instance_id is required")
	}
	s.log.Info("config fetched", "instance_id", req.GetInstanceId())
	return &pb.AuditConfig{
		InstanceId: req.GetInstanceId(),
		Categories: []pb.Category{pb.Category_CATEGORY_LOGIN, pb.Category_CATEGORY_PERMISSION, pb.Category_CATEGORY_DDL},
	}, nil
}

// Heartbeat marks the agent online. Without mTLS identity (T15) the agent id
// is the instance id.
func (s *Server) Heartbeat(ctx context.Context, req *pb.HeartbeatRequest) (*pb.HeartbeatResponse, error) {
	id := req.GetInstanceId()
	if id == "" {
		return nil, status.Error(codes.InvalidArgument, "instance_id is required")
	}
	if err := s.store.UpsertAgent(ctx, id, id, req.GetAgentVersion(), s.now().UTC()); err != nil {
		s.log.Error("upsert agent failed", "instance_id", id, "agent_id", id, "error", err)
		return nil, status.Error(codes.Internal, "record heartbeat failed")
	}
	s.log.Info("heartbeat", "instance_id", id, "agent_id", id, "agent_version", req.GetAgentVersion())
	return &pb.HeartbeatResponse{}, nil
}
