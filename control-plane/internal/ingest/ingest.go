// Package ingest implements the AuditService gRPC server that receives events,
// heartbeats and config requests from agents.
package ingest

import (
	"context"
	"database/sql"
	"errors"
	"io"
	"log/slog"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"time"
	"unicode/utf8"

	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/peer"
	"google.golang.org/grpc/status"

	"github.com/sqlaudit/control-plane/internal/factory"
	pb "github.com/sqlaudit/control-plane/internal/pb/audit/v1"
	"github.com/sqlaudit/control-plane/internal/store"
	"github.com/sqlaudit/control-plane/internal/version"
)

// EventPublisher is the in-process event hub used for reactive updates.
type EventPublisher interface {
	Publish(eventType string, data map[string]any)
	PublishAuditEvents(instanceID string, count int)
}

// Store is the persistence the server needs; *store.Store satisfies it.
type Store interface {
	InsertBatch(ctx context.Context, events []store.Event) (accepted, duplicates, rejected int, err error)
	UpsertAgent(ctx context.Context, agentID, instanceID, version string, now time.Time) error
	TouchAgent(ctx context.Context, agentID, instanceID string, now time.Time) error
	ReplaceAgentAuditHealth(ctx context.Context, agentID string, items []store.AuditHealth, reportedAt time.Time) error
	ReplaceAgentFileCounts(ctx context.Context, instanceID string, items []store.FileCount, updatedAt time.Time) error
	ReplaceAgentSpecState(ctx context.Context, agentID string, st store.SpecState, reportedAt time.Time) error
	ResolveAgentUpdateTarget(ctx context.Context, agentID, reportedVersion string) (string, error)
	GetInstance(ctx context.Context, id string) (store.InstanceRecord, error)
	EffectiveExclusions(ctx context.Context, instanceID string) ([]store.ExclusionRule, error)
	CertificateStatus(ctx context.Context, serial, identity string) (store.CertStatus, error)
	RecordRenewedClientCert(ctx context.Context, c store.IssuedCert) error
	ReplaceInventory(ctx context.Context, instanceID, databaseName string, tables []store.InventoryTable, updatedAt time.Time) error
	ReplaceBaseline(ctx context.Context, instanceID string, items []store.BaselineItem, detectedAt time.Time) (int, error)
	ReplaceDatabaseStatus(ctx context.Context, instanceID string, dbs []store.DatabaseStatus, reportedAt time.Time) error
	SetAgentRuntime(ctx context.Context, agentID string, r store.AgentRuntime) error
	ListAgentOrders(ctx context.Context, agentID string, limit int) ([]store.AgentOrder, error)
	MarkOrderReceived(ctx context.Context, agentID, orderID string, now time.Time) error
	MarkOrderRefused(ctx context.Context, agentID, orderID string, now time.Time) error
	MarkOrderDone(ctx context.Context, agentID, orderID string, agentStartedAt, now time.Time) error
	InsertAgentLogs(ctx context.Context, instanceID string, entries []store.AgentLog, receivedAt time.Time) (int, error)
	PruneAgentLogs(ctx context.Context, now time.Time, maxAge time.Duration, maxPerInstance int) (int64, error)
	AuditGroupMemory(ctx context.Context, instanceID string) (string, error)
	SetAuditGroupMemory(ctx context.Context, instanceID, value string) error
	DeleteAuditGroupMemory(ctx context.Context, instanceID string) error
}

// eventBatchSize is how many streamed events are buffered before one store transaction.
const eventBatchSize = 500

// Inventory snapshot caps bound the memory a single stream can accumulate.
const (
	maxInventoryTables  = 50_000
	maxInventoryColumns = 2_000_000
)

// Agent log stream caps bound what one agent can push at once.
const (
	maxLogBatchEntries  = 5_000
	maxLogStreamEntries = 100_000
	maxLogMessageBytes  = 8 * 1024
	maxLogTargetBytes   = 256
)

// validLogLevels are the tracing levels the agent may report.
var validLogLevels = map[string]bool{
	"trace": true, "debug": true, "info": true, "warn": true, "error": true,
}

// logPruneInterval bounds how often an ingest stream prunes stored agent logs.
const logPruneInterval = 10 * time.Minute

// configRefreshSeconds is how often agents are told to refetch their config.
const configRefreshSeconds = 60

// touchInterval bounds how often one stream refreshes the agent's liveness.
const touchInterval = 30 * time.Second

// Server implements pb.AuditServiceServer.
type Server struct {
	pb.UnimplementedAuditServiceServer
	store Store
	log   *slog.Logger
	now   func() time.Time

	allowInsecure    bool
	renewSigner      RenewalSigner
	agentBinary      string
	agentResolver    AgentBinaryResolver
	updateSignatures AgentUpdateSignatureResolver
	updatePublisher  []byte
	updateKeyID      string
	versionRunner    version.Runner
	servedMu         sync.Mutex
	served           map[string]*version.Served

	inventoryMaxTables  int
	inventoryMaxColumns int

	logMu       sync.Mutex
	loggedDeny  map[string]struct{} // revoked certificate, per connection
	loggedUnreg map[string]struct{} // unregistered certificate, per serial
	loggedCats  map[string]struct{} // unknown instance category, per instance and value

	lastLogPrune atomic.Int64 // UTC Unix seconds of the last prune

	publisher      EventPublisher
	eventsListener func(instanceID string, count int)
	statusMu       sync.Mutex
	agentStatus    map[string]string
}

// maxLoggedKeys bounds the once-only log sets; at the cap a set is emptied, so
// at worst a line repeats.
const maxLoggedKeys = 4096

// Option configures a Server.
type Option func(*Server)

// AllowInsecure accepts RPCs without a verified client certificate. It exists
// only for explicit plaintext development mode; agent identity is then the
// claimed instance id.
func AllowInsecure() Option { return func(s *Server) { s.allowInsecure = true } }

// WithEventPublisher publishes ingest events and coalesced audit summaries to
// the in-process event hub. Nil disables publishing.
func WithEventPublisher(p EventPublisher) Option {
	return func(s *Server) { s.publisher = p }
}

// WithEventsListener receives accepted event counts so the caller can wake the
// rules engine promptly. It is called after a successful store commit.
func WithEventsListener(fn func(instanceID string, count int)) Option {
	return func(s *Server) { s.eventsListener = fn }
}

// WithInventoryLimits overrides the per-snapshot table and column caps.
// Non-positive values keep the production default.
func WithInventoryLimits(maxTables, maxColumns int) Option {
	return func(s *Server) {
		if maxTables > 0 {
			s.inventoryMaxTables = maxTables
		}
		if maxColumns > 0 {
			s.inventoryMaxColumns = maxColumns
		}
	}
}

// NewServer builds a Server. now supplies the ingest clock (use time.Now in
// production). Without AllowInsecure every RPC must carry a verified client
// certificate, whose identity must match the instance id the agent claims.
func NewServer(st Store, log *slog.Logger, now func() time.Time, opts ...Option) *Server {
	s := &Server{
		store: st, log: log, now: now,
		inventoryMaxTables: maxInventoryTables, inventoryMaxColumns: maxInventoryColumns,
		loggedDeny: map[string]struct{}{}, loggedUnreg: map[string]struct{}{},
		loggedCats: map[string]struct{}{}, agentStatus: map[string]string{},
	}
	for _, o := range opts {
		o(s)
	}
	return s
}

// denyClaim logs and returns the PermissionDenied error for a claim mismatch.
func (s *Server) denyClaim(identity, claimed string) error {
	s.log.Warn("instance id does not match client certificate identity", "agent_id", identity, "claimed_instance_id", claimed)
	return status.Error(codes.PermissionDenied, "instance id does not match client certificate identity")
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
	categoryByName = func() map[string]pb.Category {
		m := make(map[string]pb.Category, len(categoryNames))
		for c, name := range categoryNames {
			m[name] = c
		}
		return m
	}()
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
		SequenceNo: e.GetSequenceNo(), Raw: e.GetRaw(), ApplicationName: e.ApplicationName,
		Statement: e.Statement, Recovered: e.GetRecovered(),
	}, true
}

// ReportEvents stores each streamed event. Re-delivered events (S8) count as
// accepted; only invalid events count as rejected.
//
// An event whose instance_id is empty or differs from the authenticated agent
// identity is rejected individually (R3-001): it is skipped, counted in
// ReportSummary.Rejected and logged once per stream, and the rest of the
// stream is stored. Acknowledging past it is deliberate: the summary is
// returned normally, so the agent advances its cursor. Such an event can never
// become valid by being resent, so failing the stream would only make the
// agent retry the same poisoned batch forever. Stream-level identity failures
// (no or invalid client certificate) still fail the whole stream.
func (s *Server) ReportEvents(stream pb.AuditService_ReportEventsServer) error {
	ctx := stream.Context()
	identity, serial, err := s.identifyCert(ctx)
	if err != nil {
		return err
	}
	remote := ""
	if p, ok := peer.FromContext(ctx); ok {
		remote = remoteAddr(p)
	}
	var accepted, rejected, duplicates uint64
	var emptyInstance, mismatchedInstance uint64
	var instanceID string
	var lastTouch time.Time
	batch := make([]store.Event, 0, eventBatchSize)
	flush := func() error {
		if len(batch) == 0 {
			return nil
		}
		// The stream may outlive the certificate: re-check before storing.
		if serial != "" {
			if err := s.checkCert(ctx, identity, serial, remote); err != nil {
				batch = batch[:0]
				return err
			}
		}
		a, d, rej, err := s.store.InsertBatch(ctx, batch)
		batch = batch[:0]
		if err != nil {
			s.log.Error("store event failed", "instance_id", instanceID, "error", err)
			return status.Error(codes.Internal, "store event failed")
		}
		accepted += uint64(a + d)
		duplicates += uint64(d)
		rejected += uint64(rej)
		if a > 0 {
			if s.publisher != nil {
				s.publisher.PublishAuditEvents(instanceID, a)
			}
			if s.eventsListener != nil {
				s.eventsListener(instanceID, a)
			}
		}
		if a+d > 0 {
			// Streaming events proves liveness: refresh on the first accepted
			// event and then at most once per touchInterval.
			if t := s.now().UTC(); lastTouch.IsZero() || t.Sub(lastTouch) >= touchInterval {
				if err := s.store.TouchAgent(ctx, agentID(identity, instanceID), instanceID, t); err != nil {
					s.log.Error("touch agent failed", "instance_id", instanceID, "agent_id", agentID(identity, instanceID), "error", err)
					return status.Error(codes.Internal, "record agent liveness failed")
				}
				lastTouch = t
			}
			s.publishAgentStatus(agentID(identity, instanceID), instanceID, store.AgentStatusOnline, false, nil)
		}
		return nil
	}
	for {
		e, err := stream.Recv()
		if errors.Is(err, io.EOF) {
			break
		}
		if err != nil {
			return err
		}
		if e.GetInstanceId() == "" {
			emptyInstance++
			rejected++
			continue
		}
		if checkClaim(identity, e.GetInstanceId()) != nil {
			mismatchedInstance++
			rejected++
			continue
		}
		instanceID = e.GetInstanceId()
		se, ok := toStore(e, s.now().UTC())
		if !ok {
			rejected++
			continue
		}
		batch = append(batch, se)
		if len(batch) >= eventBatchSize {
			if err := flush(); err != nil {
				return err
			}
		}
	}
	if err := flush(); err != nil {
		return err
	}
	if emptyInstance+mismatchedInstance > 0 {
		// Counts only: claimed ids and payloads are agent-controlled and not logged.
		s.log.Warn("events rejected: instance id empty or not matching client identity", "instance_id", instanceID,
			"agent_id", agentID(identity, instanceID), "empty_instance_id", emptyInstance, "mismatched_instance_id", mismatchedInstance)
	}
	s.log.Info("events reported", "instance_id", instanceID, "agent_id", agentID(identity, instanceID), "accepted", accepted,
		"duplicates", duplicates, "rejected", rejected)
	return stream.SendAndClose(&pb.ReportSummary{Accepted: accepted, Rejected: rejected})
}

// ReportInventory accumulates one database table-inventory snapshot streamed// by an authenticated agent and replaces the stored rows for that instance and
// database in one transaction when the final batch completes cleanly. Any
// error or incomplete stream leaves the previous snapshot untouched.
func (s *Server) ReportInventory(stream pb.AuditService_ReportInventoryServer) error {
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
		instanceID   string
		databaseName string
		tables       []store.InventoryTable
		tableCount   int
		columnCount  int
		complete     bool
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
			return status.Error(codes.PermissionDenied, "instance id must not change within an inventory stream")
		}
		db := batch.GetDatabaseName()
		if db == "" {
			return status.Error(codes.InvalidArgument, "database_name is required")
		}
		if databaseName == "" {
			databaseName = db
		} else if db != databaseName {
			return status.Error(codes.InvalidArgument, "database_name must not change within an inventory stream")
		}
		if complete {
			return status.Error(codes.InvalidArgument, "inventory batch after complete")
		}
		incoming := batch.GetTables()
		if len(incoming) > s.inventoryMaxTables-tableCount {
			return status.Error(codes.ResourceExhausted, "inventory snapshot has too many tables")
		}
		incomingColumns := 0
		for _, t := range incoming {
			n := len(t.GetColumns())
			if n > s.inventoryMaxColumns-columnCount-incomingColumns {
				return status.Error(codes.ResourceExhausted, "inventory snapshot has too many columns")
			}
			incomingColumns += n
		}
		for _, t := range incoming {
			columns := make([]store.InventoryColumn, 0, len(t.GetColumns()))
			for _, c := range t.GetColumns() {
				columns = append(columns, store.InventoryColumn{
					Name:                       c.GetName(),
					Ordinal:                    int(c.GetOrdinal()),
					DataType:                   c.GetDataType(),
					Nullable:                   c.GetNullable(),
					IsComputed:                 c.GetIsComputed(),
					SensitivityLabel:           c.GetSensitivityLabel(),
					SensitivityInformationType: c.GetSensitivityInformationType(),
					SensitivityRank:            c.GetSensitivityRank(),
				})
			}
			tables = append(tables, store.InventoryTable{
				SchemaName: t.GetSchemaName(),
				TableName:  t.GetTableName(),
				Columns:    columns,
			})
		}
		tableCount += len(incoming)
		columnCount += incomingColumns
		if batch.GetComplete() {
			complete = true
		}
	}
	if databaseName == "" {
		return status.Error(codes.InvalidArgument, "inventory stream has no batches")
	}
	if !complete {
		return status.Error(codes.InvalidArgument, "inventory stream ended before the final batch")
	}
	if serial != "" {
		if err := s.checkCert(ctx, identity, serial, remote); err != nil {
			return err
		}
	}
	if err := s.store.ReplaceInventory(ctx, instanceID, databaseName, tables, s.now().UTC()); err != nil {
		s.log.Error("replace inventory failed", "instance_id", instanceID, "agent_id", agentID(identity, instanceID), "error", err)
		return status.Error(codes.Internal, "store inventory failed")
	}
	s.log.Info("inventory reported", "instance_id", instanceID, "agent_id", agentID(identity, instanceID),
		"database", databaseName, "tables", tableCount, "columns", columnCount)
	return stream.SendAndClose(&pb.ReportInventorySummary{Tables: uint64(tableCount), Columns: uint64(columnCount)})
}

// truncateLogText cuts agent-controlled text to max UTF-8 bytes on a character
// boundary and marks the cut.
func truncateLogText(text string, max int) string {
	if len(text) <= max {
		return text
	}
	end := max
	for end > 0 && !utf8.RuneStart(text[end]) {
		end--
	}
	return text[:end] + " [truncated]"
}

// ReportLogs stores the agent's own log lines streamed over mTLS. Identity and
// revocation follow every other agent RPC: the instance id of each batch must
// match the presented certificate and the claim never changes within a stream.
// Invalid entries (unknown level, empty message) are dropped and counted in the
// summary instead of failing the stream, and every payload is bounded.
func (s *Server) ReportLogs(stream pb.AuditService_ReportLogsServer) error {
	ctx := stream.Context()
	identity, serial, err := s.identifyCert(ctx)
	if err != nil {
		return err
	}
	remote := ""
	if p, ok := peer.FromContext(ctx); ok {
		remote = remoteAddr(p)
	}
	var accepted, dropped uint64
	var instanceID string
	received := 0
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
			return status.Error(codes.PermissionDenied, "instance id must not change within a logs stream")
		}
		incoming := batch.GetEntries()
		if len(incoming) > maxLogBatchEntries || received+len(incoming) > maxLogStreamEntries {
			return status.Error(codes.ResourceExhausted, "too many log entries in one stream")
		}
		received += len(incoming)
		entries := make([]store.AgentLog, 0, len(incoming))
		for _, e := range incoming {
			level := strings.ToLower(strings.TrimSpace(e.GetLevel()))
			message := strings.TrimSpace(e.GetMessage())
			if !validLogLevels[level] || message == "" {
				dropped++
				continue
			}
			entries = append(entries, store.AgentLog{
				TimestampUnixMs: e.GetTimestampUnixMs(),
				Level:           level,
				Target:          truncateLogText(e.GetTarget(), maxLogTargetBytes),
				Message:         truncateLogText(message, maxLogMessageBytes),
			})
		}
		if len(entries) == 0 {
			continue
		}
		// The stream may outlive the certificate: re-check before storing.
		if serial != "" {
			if err := s.checkCert(ctx, identity, serial, remote); err != nil {
				return err
			}
		}
		n, err := s.store.InsertAgentLogs(ctx, id, entries, s.now().UTC())
		if err != nil {
			s.log.Error("store agent logs failed", "instance_id", id, "agent_id", agentID(identity, id), "error", err)
			return status.Error(codes.Internal, "store agent logs failed")
		}
		accepted += uint64(n)
	}
	if instanceID != "" {
		s.log.Debug("agent logs reported", "instance_id", instanceID, "agent_id", agentID(identity, instanceID), "accepted", accepted, "dropped", dropped)
	}
	if accepted > 0 {
		s.maybePruneLogs(ctx)
	}
	return stream.SendAndClose(&pb.ReportLogsSummary{Accepted: accepted, Dropped: dropped})
}

// maybePruneLogs enforces the agent-log retention (age and per-instance count)
// at most once per logPruneInterval, on the ingest path so no extra loop or
// lifecycle is needed. A prune failure never fails the reporting stream.
func (s *Server) maybePruneLogs(ctx context.Context) {
	now := s.now().UTC()
	last := s.lastLogPrune.Load()
	if last != 0 && now.Unix()-last < int64(logPruneInterval/time.Second) {
		return
	}
	if !s.lastLogPrune.CompareAndSwap(last, now.Unix()) {
		return
	}
	deleted, err := s.store.PruneAgentLogs(ctx, now, store.LogRetention, store.MaxLogsPerInstance)
	if err != nil {
		s.log.Error("prune agent logs failed", "error", err)
		return
	}
	if deleted > 0 {
		s.log.Info("agent logs pruned", "deleted", deleted)
	}
}

// categoriesFromCSV converts the instance's stored category CSV to proto
// categories, keeping the stored order. Unknown values are skipped and logged
// once per instance and value; an empty result means every category.
func (s *Server) categoriesFromCSV(instanceID, csv string) []pb.Category {
	var out []pb.Category
	for _, part := range strings.Split(csv, ",") {
		name := strings.TrimSpace(part)
		if name == "" {
			continue
		}
		c, ok := categoryByName[name]
		if !ok {
			s.logOnce(s.loggedCats, instanceID+"\x00"+name, func() {
				s.log.Warn("unknown instance category ignored", "instance_id", instanceID, "category", name)
			})
			continue
		}
		out = append(out, c)
	}
	return out
}

// FetchConfig returns the audit config for the instance: the v1 prioritized
// categories (S7) and its effective (enabled global + instance) exclusions.
func (s *Server) FetchConfig(ctx context.Context, req *pb.FetchConfigRequest) (*pb.AuditConfig, error) {
	if req.GetInstanceId() == "" {
		return nil, status.Error(codes.InvalidArgument, "instance_id is required")
	}
	identity, err := s.identify(ctx)
	if err != nil {
		return nil, err
	}
	if checkClaim(identity, req.GetInstanceId()) != nil {
		return nil, s.denyClaim(identity, req.GetInstanceId())
	}
	// A missing instance row keeps the historical behaviour: the request still
	// gets a config, with no stored categories (which means all categories).
	inst, err := s.store.GetInstance(ctx, req.GetInstanceId())
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		s.log.Error("load instance failed", "instance_id", req.GetInstanceId(), "agent_id", agentID(identity, req.GetInstanceId()), "error", err)
		return nil, status.Error(codes.Internal, "load instance failed")
	}
	rules, err := s.store.EffectiveExclusions(ctx, req.GetInstanceId())
	if err != nil {
		s.log.Error("load exclusions failed", "instance_id", req.GetInstanceId(), "agent_id", agentID(identity, req.GetInstanceId()), "error", err)
		return nil, status.Error(codes.Internal, "load exclusions failed")
	}
	exclusions := make([]*pb.ExclusionRule, 0, len(rules))
	for _, r := range rules {
		rule := &pb.ExclusionRule{Id: r.ID, Field: r.Field, Pattern: r.Pattern}
		// Several conditions travel only in the new field, so an agent that
		// does not know it sees an empty rule and ignores it.
		if len(r.Conditions) > 1 {
			for _, c := range r.Conditions {
				rule.Conditions = append(rule.Conditions, &pb.ExclusionCondition{Field: c.Field, Pattern: c.Pattern})
			}
		}
		exclusions = append(exclusions, rule)
	}
	s.log.Info("config fetched", "instance_id", req.GetInstanceId(), "agent_id", agentID(identity, req.GetInstanceId()), "exclusions", len(exclusions))
	return &pb.AuditConfig{
		InstanceId:           req.GetInstanceId(),
		Categories:           s.categoriesFromCSV(req.GetInstanceId(), inst.Categories),
		Exclusions:           exclusions,
		ConfigRefreshSeconds: configRefreshSeconds,
	}, nil
}

func (s *Server) publishAgentStatus(agent, instanceID, status string, force bool, extra map[string]any) {
	if s == nil || s.publisher == nil {
		return
	}
	s.statusMu.Lock()
	prev, known := s.agentStatus[agent]
	transition := !known || prev != status
	if transition {
		if s.agentStatus == nil {
			s.agentStatus = map[string]string{}
		}
		s.agentStatus[agent] = status
	}
	s.statusMu.Unlock()
	if !force && !transition {
		return
	}
	data := map[string]any{"agent_id": agent, "instance_id": instanceID, "status": status}
	for k, v := range extra {
		data[k] = v
	}
	s.publisher.Publish("agent.status", data)
}

// agentID is the certificate identity, or the instance id in insecure mode.
func agentID(identity, instanceID string) string {
	if identity != "" {
		return identity
	}
	return instanceID
}

// maxAuditHealth bounds how many audit paths one heartbeat may carry.
const maxAuditHealth = 64

// Byte caps for untrusted audit health strings.
const (
	maxAuditPathBytes       = 512
	maxStatusDescBytes      = 64
	maxErrorMessageBytes    = 2048
	maxDegradedMessageBytes = 512
	maxNoticeBytes          = 512
	maxFileProgressEntries  = 200
)

// truncateUTF8 cuts s to at most max bytes on a rune boundary.
func truncateUTF8(s string, max int) string {
	if len(s) <= max {
		return s
	}
	cut := max
	for cut > 0 && !utf8.RuneStart(s[cut]) {
		cut--
	}
	return s[:cut]
}

func truncatePtr(s *string, max int) *string {
	if s == nil {
		return nil
	}
	v := truncateUTF8(*s, max)
	return &v
}

// nonNegative drops a negative measurement (treated as absent).
func nonNegative(v *int64) *int64 {
	if v == nil || *v < 0 {
		return nil
	}
	return v
}

// auditHealthFromProto converts the reported health (at most maxAuditHealth
// entries) to store rows; absent optional fields stay nil.
func auditHealthFromProto(in []*pb.AuditHealth) []store.AuditHealth {
	if len(in) > maxAuditHealth {
		in = in[:maxAuditHealth]
	}
	out := make([]store.AuditHealth, 0, len(in))
	for _, h := range in {
		if h == nil {
			continue
		}
		row := store.AuditHealth{
			Path: truncateUTF8(h.GetPath(), maxAuditPathBytes), AuditName: truncateUTF8(h.GetAuditName(), maxAuditPathBytes),
			Enabled: h.Enabled, StatusDesc: truncatePtr(h.StatusDesc, maxStatusDescBytes),
			LagSeconds: nonNegative(h.LagSeconds), DiskFreeBytes: nonNegative(h.DiskFreeBytes),
			DiskTotalBytes: nonNegative(h.DiskTotalBytes),
			LastErrorCode:  h.LastErrorCode, LastErrorMessage: truncatePtr(h.LastErrorMessage, maxErrorMessageBytes),
		}
		if h.NewestEventUnixMs != nil {
			t := time.UnixMilli(*h.NewestEventUnixMs).UTC()
			row.NewestEventAt = &t
		}
		if h.GetAuditFiles() > 0 {
			v := int64(h.GetAuditFiles())
			row.AuditFiles = &v
		}
		for _, f := range []struct {
			dst **int64
			v   int64
		}{{&row.OldestFileUnixMs, h.GetOldestFileUnixMs()}, {&row.TotalFileBytes, h.GetTotalFileBytes()},
			{&row.MaxFileSizeBytes, h.GetMaxFileSizeBytes()}, {&row.MaxRolloverFiles, int64(h.GetMaxRolloverFiles())}} {
			if f.v > 0 {
				v := f.v
				*f.dst = &v
			}
		}
		if msg := h.GetDegradedMessage(); msg != "" {
			v := truncateUTF8(msg, maxDegradedMessageBytes)
			row.DegradedMessage = &v
		}
		row.ReadingMode = readingModeFromProto(h.GetReadingMode())
		row.Notice = truncateUTF8(h.GetNotice(), maxNoticeBytes)
		out = append(out, row)
	}
	return out
}

// readingModeFromProto maps the reported reading mode enum to its stored
// string; unrecognized values become unknown.
func readingModeFromProto(mode pb.ReadingMode) string {
	switch mode {
	case pb.ReadingMode_READING_MODE_PER_FILE:
		return store.ReadingModePerFile
	case pb.ReadingMode_READING_MODE_WHOLE_PATTERN:
		return store.ReadingModeWholePattern
	case pb.ReadingMode_READING_MODE_FULL_SCAN_FALLBACK:
		return store.ReadingModeFullScanFallback
	default:
		return store.ReadingModeUnknown
	}
}

// fileCountsFromProto merges the heartbeat's per-path file_progress into the
// instance's delivered rows, bounded at maxFileProgressEntries distinct files.
// Empty names, zero rows and repeats are skipped; the first 200 valid entries
// win, matching the agent's busiest-first order.
func fileCountsFromProto(in []*pb.AuditHealth) []store.FileCount {
	if len(in) > maxAuditHealth {
		in = in[:maxAuditHealth]
	}
	out := make([]store.FileCount, 0, maxFileProgressEntries)
	seen := map[string]bool{}
	for _, h := range in {
		if h == nil {
			continue
		}
		for _, fp := range h.GetFileProgress() {
			if fp == nil {
				continue
			}
			name := truncateUTF8(fp.GetFileName(), maxAuditPathBytes)
			rows := fp.GetRowsDelivered()
			if name == "" || rows == 0 || seen[name] {
				continue
			}
			if len(out) == maxFileProgressEntries {
				return out
			}
			if rows > uint64(1<<63-1) {
				rows = 1<<63 - 1
			}
			seen[name] = true
			out = append(out, store.FileCount{FileName: name, RowsDelivered: int64(rows)})
		}
	}
	return out
}

// Caps for the untrusted audit specification state of one heartbeat.
const (
	maxServerSpecs   = 16
	maxServerGroups  = 128
	maxDatabaseSpecs = 512
	maxSpecDetails   = 256
	maxSpecNameBytes = 256
	maxSpecClassByte = 32
)

// platformFirst drops nil entries and puts the platform specifications (name
// starting with factory.PlatformSpecPrefix) before the others, keeping the
// order inside each group, so a cap never cuts a platform specification while
// foreign ones are kept.
func platformFirst[T any](in []*T, name func(*T) string) []*T {
	out := make([]*T, 0, len(in))
	var rest []*T
	for _, e := range in {
		switch {
		case e == nil:
		case strings.HasPrefix(strings.ToLower(name(e)), strings.ToLower(factory.PlatformSpecPrefix)):
			out = append(out, e)
		default:
			rest = append(rest, e)
		}
	}
	return append(out, rest...)
}

// specStateFromProto converts the reported specifications, bounding counts and
// string sizes; nil entries are dropped. Platform specifications are kept before
// any cap, and Truncated is set when the agent said so or any cap cut data.
func specStateFromProto(in *pb.AuditSpecState) store.SpecState {
	out := store.SpecState{ServerSpecs: []store.ServerSpec{}, DatabaseSpecs: []store.DatabaseSpec{},
		ConfigErrorCode: in.ConfigErrorCode, ConfigErrorMessage: truncatePtr(in.ConfigErrorMessage, maxErrorMessageBytes),
		Truncated: in.GetTruncated()}
	for _, sp := range platformFirst(in.GetServerSpecs(), (*pb.ServerAuditSpec).GetName) {
		if len(out.ServerSpecs) == maxServerSpecs {
			out.Truncated = true
			break
		}
		row := store.ServerSpec{Name: truncateUTF8(sp.GetName(), maxSpecNameBytes), Enabled: sp.GetEnabled(), ActionGroups: []string{}}
		for _, g := range sp.GetActionGroups() {
			if len(row.ActionGroups) == maxServerGroups {
				out.Truncated = true
				break
			}
			row.ActionGroups = append(row.ActionGroups, truncateUTF8(g, maxSpecNameBytes))
		}
		out.ServerSpecs = append(out.ServerSpecs, row)
	}
	for _, sp := range platformFirst(in.GetDatabaseSpecs(), (*pb.DatabaseAuditSpec).GetName) {
		if len(out.DatabaseSpecs) == maxDatabaseSpecs {
			out.Truncated = true
			break
		}
		row := store.DatabaseSpec{Database: truncateUTF8(sp.GetDatabase(), maxSpecNameBytes), Name: truncateUTF8(sp.GetName(), maxSpecNameBytes),
			Enabled: sp.GetEnabled(), Details: []store.SpecDetail{}}
		for _, d := range sp.GetDetails() {
			if d == nil {
				continue
			}
			if len(row.Details) == maxSpecDetails {
				out.Truncated = true
				break
			}
			row.Details = append(row.Details, store.SpecDetail{ActionName: truncateUTF8(d.GetAuditActionName(), maxSpecNameBytes),
				Class: truncateUTF8(d.GetClass(), maxSpecClassByte), Schema: truncateUTF8(d.GetSchema(), maxSpecNameBytes),
				Object: truncateUTF8(d.GetObject(), maxSpecNameBytes)})
		}
		out.DatabaseSpecs = append(out.DatabaseSpecs, row)
	}
	return out
}

// Heartbeat marks the agent online and answers with the operator's update
// target when the reported version is strictly older than it. The agent id is
// the identity of the
// verified client certificate (the instance id only in insecure mode).
func (s *Server) Heartbeat(ctx context.Context, req *pb.HeartbeatRequest) (*pb.HeartbeatResponse, error) {
	id := req.GetInstanceId()
	if id == "" {
		return nil, status.Error(codes.InvalidArgument, "instance_id is required")
	}
	identity, err := s.identify(ctx)
	if err != nil {
		return nil, err
	}
	if checkClaim(identity, id) != nil {
		return nil, s.denyClaim(identity, id)
	}
	agent := agentID(identity, id)
	if err := s.store.UpsertAgent(ctx, agent, id, req.GetAgentVersion(), s.now().UTC()); err != nil {
		s.log.Error("upsert agent failed", "instance_id", id, "agent_id", agent, "error", err)
		return nil, status.Error(codes.Internal, "record heartbeat failed")
	}
	s.publishAgentStatus(agent, id, store.AgentStatusOnline, false, nil)
	if err := s.store.ReplaceAgentAuditHealth(ctx, agent, auditHealthFromProto(req.GetAuditHealth()), s.now().UTC()); err != nil {
		s.log.Error("store audit health failed", "instance_id", id, "agent_id", agent, "error", err)
		return nil, status.Error(codes.Internal, "record heartbeat failed")
	}
	if err := s.store.ReplaceAgentFileCounts(ctx, id, fileCountsFromProto(req.GetAuditHealth()), s.now().UTC()); err != nil {
		s.log.Error("store agent file counts failed", "instance_id", id, "agent_id", agent, "error", err)
		return nil, status.Error(codes.Internal, "record heartbeat failed")
	}
	// Absent spec state (older agent, or before the first collection) keeps the last one.
	if spec := req.GetAuditSpecState(); spec != nil {
		state := specStateFromProto(spec)
		s.recallAuditGroups(ctx, id, &state)
		if err := s.store.ReplaceAgentSpecState(ctx, agent, state, s.now().UTC()); err != nil {
			s.log.Error("store audit spec state failed", "instance_id", id, "agent_id", agent, "error", err)
			return nil, status.Error(codes.Internal, "record heartbeat failed")
		}
	}
	target, err := s.store.ResolveAgentUpdateTarget(ctx, agent, req.GetAgentVersion())
	if err != nil {
		s.log.Error("resolve agent update target failed", "instance_id", id, "agent_id", agent, "error", err)
		return nil, status.Error(codes.Internal, "record heartbeat failed")
	}
	if target != "" && target != s.ServedAgentVersion(ctx) {
		// A stored target other than the served version (stale, or the served
		// file changed) is never sent: the agent would reject the mismatch.
		target = ""
	}
	order, err := s.exchangeOrder(ctx, agent, req)
	if err != nil {
		s.log.Error("agent order exchange failed", "instance_id", id, "agent_id", agent, "error", err)
		return nil, status.Error(codes.Internal, "record heartbeat failed")
	}
	s.log.Info("heartbeat", "instance_id", id, "agent_id", agent, "agent_version", req.GetAgentVersion(), "apply_update_version", target)
	return &pb.HeartbeatResponse{ApplyUpdateVersion: target, Order: order}, nil
}

var restartBlockerNames = map[pb.RestartBlocker]string{
	pb.RestartBlocker_RESTART_BLOCKER_NOT_A_SERVICE:           store.BlockerNotAService,
	pb.RestartBlocker_RESTART_BLOCKER_RECOVERY_NOT_CONFIGURED: store.BlockerNotConfigured,
	pb.RestartBlocker_RESTART_BLOCKER_RECOVERY_UNVERIFIED:     store.BlockerUnverified,
}

var actionNames = map[pb.AgentAction]string{
	pb.AgentAction_AGENT_ACTION_RESTART:        store.ActionRestart,
	pb.AgentAction_AGENT_ACTION_READ_INVENTORY: store.ActionReadInventory,
}

// exchangeOrder records what the agent says about itself and its last order,
// and returns the order to deliver: pending, not yet received, not expired by
// the server's clock and still supported by the agent. agent is the
// authenticated identity, so an order only reaches the agent it was made for.
func (s *Server) exchangeOrder(ctx context.Context, agent string, req *pb.HeartbeatRequest) (*pb.AgentOrder, error) {
	rt := store.AgentRuntime{RestartBlocker: restartBlockerNames[req.GetRestartBlocker()]}
	for _, a := range []pb.AgentAction{pb.AgentAction_AGENT_ACTION_RESTART, pb.AgentAction_AGENT_ACTION_READ_INVENTORY} {
		if slices.Contains(req.GetSupportedActions(), a) {
			rt.SupportedActions = append(rt.SupportedActions, actionNames[a])
		}
	}
	if os := req.GetOs(); os == factory.OSWindows || os == factory.OSLinux {
		rt.OS = os
	}
	if ms := req.GetStartedUnixMs(); ms > 0 {
		rt.StartedAt = time.UnixMilli(ms).UTC()
	}
	if err := s.store.SetAgentRuntime(ctx, agent, rt); err != nil {
		return nil, err
	}
	now := s.now().UTC()
	if report := req.GetOrderReport(); report.GetId() != "" {
		var err error
		stateName := ""
		switch report.GetState() {
		case pb.AgentOrderState_AGENT_ORDER_STATE_RECEIVED:
			err = s.store.MarkOrderReceived(ctx, agent, report.GetId(), now)
			stateName = "received"
		case pb.AgentOrderState_AGENT_ORDER_STATE_REFUSED:
			err = s.store.MarkOrderRefused(ctx, agent, report.GetId(), now)
			stateName = "refused"
		case pb.AgentOrderState_AGENT_ORDER_STATE_DONE:
			err = s.store.MarkOrderDone(ctx, agent, report.GetId(), rt.StartedAt, now)
			stateName = "done"
		}
		if err != nil {
			return nil, err
		}
		if stateName != "" {
			s.publishAgentStatus(agent, req.GetInstanceId(), store.AgentStatusOnline, true, map[string]any{
				"order_state": stateName, "order_id": report.GetId(),
			})
		}
	}
	// Only the newest order can be pending: a new one is refused while one is.
	orders, err := s.store.ListAgentOrders(ctx, agent, 1)
	if err != nil || len(orders) == 0 || orders[0].State(now) != store.OrderRequested ||
		!slices.Contains(rt.SupportedActions, orders[0].Action) {
		return nil, err
	}
	for action, name := range actionNames {
		if name == orders[0].Action {
			return &pb.AgentOrder{Id: orders[0].ID, Action: action}, nil
		}
	}
	return nil, nil
}

// Caps for one untrusted database list.
const (
	maxReportedDatabases = 10_000
	maxDatabaseNameBytes = 512
)

var databaseStateNames = map[pb.DatabaseState]string{
	pb.DatabaseState_DATABASE_STATE_READ:          store.DatabaseRead,
	pb.DatabaseState_DATABASE_STATE_NO_PERMISSION: store.DatabaseNoPermission,
	pb.DatabaseState_DATABASE_STATE_OFFLINE:       store.DatabaseOffline,
	pb.DatabaseState_DATABASE_STATE_SYSTEM:        store.DatabaseSystem,
	pb.DatabaseState_DATABASE_STATE_ERROR:         store.DatabaseError,
}

// ReportDatabases replaces the database list of the authenticated agent's
// instance. An invalid report is rejected whole and changes nothing.
func (s *Server) ReportDatabases(ctx context.Context, req *pb.ReportDatabasesRequest) (*pb.ReportDatabasesResponse, error) {
	id := req.GetInstanceId()
	if id == "" {
		return nil, status.Error(codes.InvalidArgument, "instance_id is required")
	}
	identity, err := s.identify(ctx)
	if err != nil {
		return nil, err
	}
	if checkClaim(identity, id) != nil {
		return nil, s.denyClaim(identity, id)
	}
	in := req.GetDatabases()
	if len(in) == 0 || len(in) > maxReportedDatabases {
		return nil, status.Error(codes.InvalidArgument, "database list is empty or too long")
	}
	dbs := make([]store.DatabaseStatus, 0, len(in))
	for _, d := range in {
		state, ok := databaseStateNames[d.GetState()]
		if name := d.GetDatabaseName(); name == "" || len(name) > maxDatabaseNameBytes || !ok {
			return nil, status.Error(codes.InvalidArgument, "invalid database entry")
		}
		dbs = append(dbs, store.DatabaseStatus{Name: d.GetDatabaseName(), Status: state})
	}
	if err := s.store.ReplaceDatabaseStatus(ctx, id, dbs, s.now().UTC()); err != nil {
		s.log.Error("replace database status failed", "instance_id", id, "agent_id", agentID(identity, id), "error", err)
		return nil, status.Error(codes.Internal, "store database list failed")
	}
	return &pb.ReportDatabasesResponse{Databases: uint64(len(dbs))}, nil
}
