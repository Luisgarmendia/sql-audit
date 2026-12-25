package store

import (
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"strings"
	"time"
)

// QueryResult is the derived result of the batch linked to an access event.
// Unlinked is "missing" or "ambiguous" when no unique batch could be linked.
type QueryResult struct {
	RowsReturned    int64
	RowsAffected    int64
	DurationMs      int64
	Tables          []string
	BatchID         string
	BatchOccurredAt time.Time
	Unlinked        string
}

// eventRaw is the subset of the stored raw JSON used by the derived link.
type eventRaw struct {
	ConnectionID         string `json:"connection_id"`
	FileName             string `json:"file_name"`
	AuditFileOffset      int64  `json:"audit_file_offset"`
	SequenceNumber       int64  `json:"sequence_number"`
	SequenceGroupID      string `json:"sequence_group_id"`
	AffectedRows         *int64 `json:"affected_rows"`
	ResponseRows         *int64 `json:"response_rows"`
	DurationMilliseconds *int64 `json:"duration_milliseconds"`
}

func parseEventRaw(s string) eventRaw {
	var r eventRaw
	_ = json.Unmarshal([]byte(s), &r)
	return r
}

func rawInt64(p *int64) int64 {
	if p == nil {
		return 0
	}
	return *p
}

type filePos struct {
	has    bool
	file   string
	offset int64
	seqNum int64
	seqNo  uint64
	id     string
}

func eventPos(e Event, raw eventRaw) filePos {
	return filePos{
		has:    raw.FileName != "",
		file:   raw.FileName,
		offset: raw.AuditFileOffset,
		seqNum: raw.SequenceNumber,
		seqNo:  e.SequenceNo,
		id:     e.ID,
	}
}

// comparePos orders audit file positions: file name, offset, audit
// sequence_number, agent sequence_no, event id.
func comparePos(a, b filePos) int {
	if a.file != b.file {
		if a.file < b.file {
			return -1
		}
		return 1
	}
	if a.offset != b.offset {
		if a.offset < b.offset {
			return -1
		}
		return 1
	}
	if a.seqNum != b.seqNum {
		if a.seqNum < b.seqNum {
			return -1
		}
		return 1
	}
	if a.seqNo != b.seqNo {
		if a.seqNo < b.seqNo {
			return -1
		}
		return 1
	}
	return strings.Compare(a.id, b.id)
}

func isAccessEvent(e Event) bool {
	return e.Category == "dml" && !isBatchAction(e.Action)
}

// logicalBatch is one batch/RPC completion, collapsing the split rows that
// share sequence_group_id. Its counts belong to the whole batch.
type logicalBatch struct {
	key      string
	rep      Event
	raw      eventRaw
	occurred time.Time
	duration int64
	pos      filePos
	rowsOut  int64
	rowsAff  int64
}

func (b *logicalBatch) windowStart() time.Time {
	return b.occurred.Add(-time.Duration(b.duration+10) * time.Millisecond)
}

func logicalBatchKey(e Event, raw eventRaw) string {
	if raw.SequenceGroupID != "" {
		return e.InstanceID + "\x00" + derefString(e.DatabaseName) + "\x00" + raw.SequenceGroupID
	}
	return e.InstanceID + "\x00" + derefString(e.DatabaseName) + "\x00id:" + e.ID
}

func derefString(p *string) string {
	if p == nil {
		return ""
	}
	return *p
}

func groupLogicalBatches(events []Event) []*logicalBatch {
	groups := map[string][]Event{}
	for _, e := range events {
		raw := parseEventRaw(e.Raw)
		key := logicalBatchKey(e, raw)
		groups[key] = append(groups[key], e)
	}
	out := make([]*logicalBatch, 0, len(groups))
	for key, members := range groups {
		sort.Slice(members, func(i, j int) bool {
			ri, rj := parseEventRaw(members[i].Raw), parseEventRaw(members[j].Raw)
			ci := comparePos(eventPos(members[i], ri), eventPos(members[j], rj))
			if ci != 0 {
				return ci < 0
			}
			if members[i].SequenceNo != members[j].SequenceNo {
				return members[i].SequenceNo < members[j].SequenceNo
			}
			return members[i].ID < members[j].ID
		})
		rep := members[0]
		raw := parseEventRaw(rep.Raw)
		// A split group's members share the counts; the first part is the id.
		out = append(out, &logicalBatch{
			key: key, rep: rep, raw: raw, occurred: rep.OccurredAt.UTC(),
			duration: rawInt64(raw.DurationMilliseconds),
			pos:      eventPos(rep, raw),
			rowsOut:  rawInt64(raw.ResponseRows), rowsAff: rawInt64(raw.AffectedRows),
		})
	}
	return out
}

func connKey(instance, database, connection string) string {
	return instance + "\x00" + database + "\x00" + connection
}

// linkCatalog groups logical batches by instance, database and connection.
type linkCatalog struct {
	byConn map[string][]*logicalBatch
}

func buildLinkCatalog(batchEvents []Event) *linkCatalog {
	cat := &linkCatalog{byConn: map[string][]*logicalBatch{}}
	for _, b := range groupLogicalBatches(batchEvents) {
		conn := b.raw.ConnectionID
		if conn == "" || b.rep.DatabaseName == nil {
			continue
		}
		k := connKey(b.rep.InstanceID, *b.rep.DatabaseName, conn)
		cat.byConn[k] = append(cat.byConn[k], b)
	}
	for k := range cat.byConn {
		sort.Slice(cat.byConn[k], func(i, j int) bool {
			return comparePos(cat.byConn[k][i].pos, cat.byConn[k][j].pos) < 0
		})
	}
	return cat
}

type linkResult struct {
	batch    *logicalBatch
	unlinked string
}

// linkAccess applies the verified rule: same connection_id and database_name,
// next batch in file order, and access time in
// [batch_end - duration_ms - 10 ms, batch_end]. More than one remaining
// candidate is ambiguous; none is missing.
func linkAccessToCatalog(access Event, raw eventRaw, cat *linkCatalog) linkResult {
	if access.DatabaseName == nil || raw.ConnectionID == "" {
		return linkResult{unlinked: "missing"}
	}
	cands := cat.byConn[connKey(access.InstanceID, *access.DatabaseName, raw.ConnectionID)]
	if len(cands) == 0 {
		return linkResult{unlinked: "missing"}
	}
	inWindow := func(b *logicalBatch) bool {
		return !access.OccurredAt.Before(b.windowStart()) && !access.OccurredAt.After(b.occurred)
	}
	accessPos := eventPos(access, raw)
	if !accessPos.has {
		var windowed []*logicalBatch
		for _, b := range cands {
			if inWindow(b) {
				windowed = append(windowed, b)
			}
		}
		if len(windowed) == 0 {
			return linkResult{unlinked: "missing"}
		}
		if len(windowed) > 1 {
			return linkResult{unlinked: "ambiguous"}
		}
		return linkResult{batch: windowed[0]}
	}
	var ordered, unordered []*logicalBatch
	for _, b := range cands {
		if b.occurred.Before(access.OccurredAt) {
			continue
		}
		if !b.pos.has {
			if inWindow(b) {
				unordered = append(unordered, b)
			}
			continue
		}
		if comparePos(b.pos, accessPos) > 0 {
			ordered = append(ordered, b)
		}
	}
	if len(ordered) > 0 {
		if len(unordered) > 0 {
			return linkResult{unlinked: "ambiguous"}
		}
		sort.Slice(ordered, func(i, j int) bool { return comparePos(ordered[i].pos, ordered[j].pos) < 0 })
		first := ordered[0]
		for _, b := range ordered[1:] {
			if comparePos(b.pos, first.pos) == 0 {
				return linkResult{unlinked: "ambiguous"}
			}
			break
		}
		if !inWindow(first) {
			return linkResult{unlinked: "missing"}
		}
		return linkResult{batch: first}
	}
	if len(unordered) == 0 {
		return linkResult{unlinked: "missing"}
	}
	if len(unordered) > 1 {
		return linkResult{unlinked: "ambiguous"}
	}
	return linkResult{batch: unordered[0]}
}

func queryResultFromBatch(b *logicalBatch) *QueryResult {
	if b == nil {
		return nil
	}
	return &QueryResult{
		RowsReturned: b.rowsOut, RowsAffected: b.rowsAff,
		DurationMs: b.duration, BatchID: b.rep.ID, BatchOccurredAt: b.occurred,
	}
}

// loadBatchEventsFor reads the batch/RPC_COMPLETED events that can be linked to
// any of events, bounded by each (instance, database) and the page's oldest time.
func (s *Store) loadBatchEventsFor(ctx context.Context, events []Event) ([]Event, error) {
	type pair struct {
		instance, database string
		min                time.Time
	}
	pairs := map[string]*pair{}
	for _, e := range events {
		if e.DatabaseName == nil {
			continue
		}
		k := rowCountsKey(e.InstanceID, *e.DatabaseName)
		p := pairs[k]
		if p == nil {
			p = &pair{instance: e.InstanceID, database: *e.DatabaseName, min: e.OccurredAt}
			pairs[k] = p
		} else if e.OccurredAt.Before(p.min) {
			p.min = e.OccurredAt
		}
	}
	var out []Event
	keys := make([]string, 0, len(pairs))
	for k := range pairs {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		p := pairs[k]
		rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events
			WHERE instance_id = ? AND database_name = ? AND action IN `+batchActionsIn+`
				AND occurred_at >= ?
			ORDER BY occurred_at ASC, sequence_no ASC LIMIT 2000`,
			p.instance, p.database, p.min.UTC().Format(timeLayout))
		if err != nil {
			return nil, fmt.Errorf("load batch events: %w", err)
		}
		for rows.Next() {
			e, err := scanEvent(rows)
			if err != nil {
				rows.Close()
				return nil, fmt.Errorf("scan batch event: %w", err)
			}
			out = append(out, e)
		}
		if err := rows.Err(); err != nil {
			rows.Close()
			return nil, fmt.Errorf("iterate batch events: %w", err)
		}
		if err := rows.Close(); err != nil {
			return nil, fmt.Errorf("close batch events: %w", err)
		}
	}
	return out, nil
}

func sortAccessEventsAsc(events []Event) {
	sort.Slice(events, func(i, j int) bool {
		ri, rj := parseEventRaw(events[i].Raw), parseEventRaw(events[j].Raw)
		pi, pj := eventPos(events[i], ri), eventPos(events[j], rj)
		if pi.has && pj.has {
			if c := comparePos(pi, pj); c != 0 {
				return c < 0
			}
		}
		if !events[i].OccurredAt.Equal(events[j].OccurredAt) {
			return events[i].OccurredAt.Before(events[j].OccurredAt)
		}
		if events[i].SequenceNo != events[j].SequenceNo {
			return events[i].SequenceNo < events[j].SequenceNo
		}
		return events[i].ID < events[j].ID
	})
}

func sortEventsNewestFirst(events []Event) {
	sort.Slice(events, func(i, j int) bool {
		if !events[i].OccurredAt.Equal(events[j].OccurredAt) {
			return events[i].OccurredAt.After(events[j].OccurredAt)
		}
		if events[i].SequenceNo != events[j].SequenceNo {
			return events[i].SequenceNo > events[j].SequenceNo
		}
		return events[i].ID > events[j].ID
	})
}

// linkedAccessEventsForTargets returns the access events whose derived link
// resolves to one of targets, in order of access.
func (s *Store) linkedAccessEventsForTargets(ctx context.Context, targets []*logicalBatch) ([]Event, error) {
	if len(targets) == 0 {
		return nil, nil
	}
	type pair struct {
		instance, database string
		minLower, maxUpper time.Time
		conns              map[string]bool
	}
	pairs := map[string]*pair{}
	targetKeys := map[string]bool{}
	for _, t := range targets {
		targetKeys[t.key] = true
		if t.rep.DatabaseName == nil || t.raw.ConnectionID == "" {
			continue
		}
		k := rowCountsKey(t.rep.InstanceID, *t.rep.DatabaseName)
		p := pairs[k]
		lower := t.windowStart()
		if p == nil {
			p = &pair{instance: t.rep.InstanceID, database: *t.rep.DatabaseName,
				minLower: lower, maxUpper: t.occurred, conns: map[string]bool{}}
			pairs[k] = p
		} else {
			if lower.Before(p.minLower) {
				p.minLower = lower
			}
			if t.occurred.After(p.maxUpper) {
				p.maxUpper = t.occurred
			}
		}
		p.conns[t.raw.ConnectionID] = true
	}
	type pairAccess struct {
		pair     *pair
		instance string
		database string
		events   []Event
	}
	keys := make([]string, 0, len(pairs))
	for k := range pairs {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	var candidates []Event
	for _, k := range keys {
		p := pairs[k]
		rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events
			WHERE instance_id = ? AND database_name = ? AND category = 'dml'
				AND action NOT IN `+batchActionsIn+`
				AND occurred_at >= ? AND occurred_at <= ?
			ORDER BY occurred_at ASC, sequence_no ASC LIMIT 5000`,
			p.instance, p.database, p.minLower.UTC().Format(timeLayout), p.maxUpper.UTC().Format(timeLayout))
		if err != nil {
			return nil, fmt.Errorf("load linked access events: %w", err)
		}
		for rows.Next() {
			e, err := scanEvent(rows)
			if err != nil {
				rows.Close()
				return nil, fmt.Errorf("scan linked access event: %w", err)
			}
			raw := parseEventRaw(e.Raw)
			if raw.ConnectionID != "" && p.conns[raw.ConnectionID] {
				candidates = append(candidates, e)
			}
		}
		if err := rows.Err(); err != nil {
			rows.Close()
			return nil, fmt.Errorf("iterate linked access events: %w", err)
		}
		if err := rows.Close(); err != nil {
			return nil, fmt.Errorf("close linked access events: %w", err)
		}
	}
	if len(candidates) == 0 {
		return nil, nil
	}
	batchEvents, err := s.loadBatchEventsFor(ctx, candidates)
	if err != nil {
		return nil, err
	}
	cat := buildLinkCatalog(batchEvents)
	seen := map[string]bool{}
	var out []Event
	for _, e := range candidates {
		raw := parseEventRaw(e.Raw)
		res := linkAccessToCatalog(e, raw, cat)
		if res.batch == nil || !targetKeys[res.batch.key] {
			continue
		}
		if seen[e.ID] {
			continue
		}
		seen[e.ID] = true
		out = append(out, e)
	}
	sortAccessEventsAsc(out)
	return out, nil
}

// AnnotateEventQueryResults adds the derived link state to the enabled-database
// access events of a page. Database keys without row counts enabled are
// absent (neither field is shown).
func (s *Store) AnnotateEventQueryResults(ctx context.Context, events []Event) (map[string]QueryResult, error) {
	enabled, err := s.EnabledRowCountDatabases(ctx)
	if err != nil {
		return nil, err
	}
	var filtered []Event
	for _, e := range events {
		if e.DatabaseName == nil || !enabled[rowCountsKey(e.InstanceID, *e.DatabaseName)] || !isAccessEvent(e) {
			continue
		}
		filtered = append(filtered, e)
	}
	out := map[string]QueryResult{}
	if len(filtered) == 0 {
		return out, nil
	}
	batchEvents, err := s.loadBatchEventsFor(ctx, filtered)
	if err != nil {
		return nil, err
	}
	cat := buildLinkCatalog(batchEvents)
	for _, e := range filtered {
		raw := parseEventRaw(e.Raw)
		res := linkAccessToCatalog(e, raw, cat)
		if res.batch != nil {
			qr := queryResultFromBatch(res.batch)
			out[e.ID] = *qr
		} else {
			out[e.ID] = QueryResult{Unlinked: res.unlinked}
		}
	}
	return out, nil
}

// QueryResultForEvent returns the derived query_result for one event when its
// database has row counts enabled. A nil result means the field is absent.
func (s *Store) QueryResultForEvent(ctx context.Context, e Event) (*QueryResult, error) {
	if e.DatabaseName == nil {
		return nil, nil
	}
	enabled, err := s.RowCountsEnabled(ctx, e.InstanceID, *e.DatabaseName)
	if err != nil {
		return nil, err
	}
	if !enabled {
		return nil, nil
	}
	raw := parseEventRaw(e.Raw)
	if isBatchAction(e.Action) {
		members := []Event{e}
		if raw.SequenceGroupID != "" {
			rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events
				WHERE instance_id = ? AND database_name = ? AND action IN `+batchActionsIn+`
					AND COALESCE(CASE WHEN json_valid(raw) THEN json_extract(raw, '$.sequence_group_id') END, '') = ?
				ORDER BY occurred_at ASC, sequence_no ASC`,
				e.InstanceID, *e.DatabaseName, raw.SequenceGroupID)
			if err != nil {
				return nil, fmt.Errorf("load batch group: %w", err)
			}
			var group []Event
			for rows.Next() {
				m, err := scanEvent(rows)
				if err != nil {
					rows.Close()
					return nil, fmt.Errorf("scan batch group: %w", err)
				}
				group = append(group, m)
			}
			if err := rows.Err(); err != nil {
				rows.Close()
				return nil, fmt.Errorf("iterate batch group: %w", err)
			}
			_ = rows.Close()
			if len(group) > 0 {
				members = group
			}
		}
		batches := groupLogicalBatches(members)
		if len(batches) == 0 {
			return nil, nil
		}
		qr := queryResultFromBatch(batches[0])
		accesses, err := s.linkedAccessEventsForTargets(ctx, []*logicalBatch{batches[0]})
		if err != nil {
			return nil, err
		}
		qr.Tables = distinctTables(accesses)
		if qr.Tables == nil {
			qr.Tables = []string{}
		}
		return qr, nil
	}
	if !isAccessEvent(e) {
		return nil, nil
	}
	batchEvents, err := s.loadBatchEventsFor(ctx, []Event{e})
	if err != nil {
		return nil, err
	}
	cat := buildLinkCatalog(batchEvents)
	res := linkAccessToCatalog(e, raw, cat)
	if res.batch == nil {
		return &QueryResult{Unlinked: res.unlinked}, nil
	}
	qr := queryResultFromBatch(res.batch)
	accesses, err := s.linkedAccessEventsForTargets(ctx, []*logicalBatch{res.batch})
	if err != nil {
		return nil, err
	}
	qr.Tables = distinctTables(accesses)
	if qr.Tables == nil {
		qr.Tables = []string{}
	}
	return qr, nil
}

func distinctTables(accesses []Event) []string {
	seen := map[string]bool{}
	out := []string{}
	for _, e := range accesses {
		if e.ObjectName == nil {
			continue
		}
		name := strings.TrimSpace(*e.ObjectName)
		if name == "" || seen[name] {
			continue
		}
		seen[name] = true
		out = append(out, name)
	}
	return out
}

// relatedViewFromMatches maps massread matches (batch/RPC rows, or legacy
// events carrying counts) to the incident related-events view: batch rows are
// replaced by the access events linked to those batches, and never listed.
func (s *Store) relatedViewFromMatches(ctx context.Context, matches []Event) ([]Event, error) {
	var batchEvents, other []Event
	for _, e := range matches {
		if isBatchAction(e.Action) {
			batchEvents = append(batchEvents, e)
		} else {
			other = append(other, e)
		}
	}
	seen := map[string]bool{}
	var out []Event
	for _, e := range other {
		if !seen[e.ID] {
			seen[e.ID] = true
			out = append(out, e)
		}
	}
	if len(batchEvents) > 0 {
		batches := groupLogicalBatches(batchEvents)
		accesses, err := s.linkedAccessEventsForTargets(ctx, batches)
		if err != nil {
			return nil, err
		}
		for _, e := range accesses {
			if !seen[e.ID] {
				seen[e.ID] = true
				out = append(out, e)
			}
		}
	}
	sortEventsNewestFirst(out)
	return out, nil
}

// RelatedEventCount returns the number of events the massread incident view
// would list for the group in [from, to): linked access events instead of
// batch rows. It excludes events covered by resolved incidents like counting.
func (s *Store) RelatedEventCount(ctx context.Context, r AlarmRule, groupKey string, from, to time.Time) (int, error) {
	conds, args, err := s.groupConditions(ctx, r, groupKey, from, to)
	if err != nil {
		return 0, fmt.Errorf("related event count: %w", err)
	}
	conds, args = notResolvedConds(r, conds, args)
	where := "WHERE " + strings.Join(conds, " AND ")
	rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events `+where+
		` ORDER BY occurred_at DESC, sequence_no DESC`, args...)
	if err != nil {
		return 0, fmt.Errorf("related event count: %w", err)
	}
	var matches []Event
	for rows.Next() {
		e, err := scanEvent(rows)
		if err != nil {
			rows.Close()
			return 0, fmt.Errorf("scan related event count: %w", err)
		}
		matches = append(matches, e)
	}
	if err := rows.Err(); err != nil {
		rows.Close()
		return 0, fmt.Errorf("iterate related event count: %w", err)
	}
	_ = rows.Close()
	view, err := s.relatedViewFromMatches(ctx, matches)
	if err != nil {
		return 0, err
	}
	return len(view), nil
}

// eventsForWhere runs a full event query for an already-built WHERE clause.
func (s *Store) eventsForWhere(ctx context.Context, where string, args []any) ([]Event, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events `+where+
		` ORDER BY occurred_at DESC, sequence_no DESC`, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Event
	for rows.Next() {
		e, err := scanEvent(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, e)
	}
	if err := rows.Err(); err != nil {
		return nil, err
	}
	return out, nil
}

// distinctStatementsForEvents counts the distinct statements of events with
// the split-statement rule. Used by the massread access-event view.
func (s *Store) distinctStatementsForEvents(ctx context.Context, events []Event) (int, error) {
	if len(events) == 0 {
		return 0, nil
	}
	var records []partRecord
	const chunk = 500
	for start := 0; start < len(events); start += chunk {
		end := min(start+chunk, len(events))
		ids := make([]any, 0, end-start)
		for _, e := range events[start:end] {
			ids = append(ids, e.ID)
		}
		partClause := "WHERE id IN (?" + strings.Repeat(", ?", len(ids)-1) + ")"
		part, err := s.partRecords(ctx, partClause, ids)
		if err != nil {
			return 0, err
		}
		records = append(records, part...)
	}
	return len(statementRuns(records)), nil
}
