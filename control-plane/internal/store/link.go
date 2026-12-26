package store

import (
	"context"
	"encoding/json"
	"fmt"
	"sort"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"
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
	ConnectionID         string  `json:"connection_id"`
	FileName             string  `json:"file_name"`
	AuditFileOffset      int64   `json:"audit_file_offset"`
	SequenceNumber       int64   `json:"sequence_number"`
	SequenceGroupID      string  `json:"sequence_group_id"`
	AffectedRows         *int64  `json:"affected_rows"`
	ResponseRows         *int64  `json:"response_rows"`
	DurationMilliseconds *int64  `json:"duration_milliseconds"`
	Statement            *string `json:"statement"`
}

func parseEventRaw(s string) eventRaw {
	var r eventRaw
	_ = json.Unmarshal([]byte(s), &r)
	return r
}

type rawCache map[string]eventRaw

func newRawCache() rawCache {
	return make(rawCache)
}

func (c rawCache) raw(e Event) eventRaw {
	if r, ok := c[e.ID]; ok {
		return r
	}
	r := parseEventRaw(e.Raw)
	c[e.ID] = r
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
	key       string
	rep       Event
	raw       eventRaw
	statement string
	occurred  time.Time
	duration  int64
	pos       filePos
	rowsOut   int64
	rowsAff   int64
	// partCount is how many audit rows were collapsed into this batch
	// (statement parts sharing sequence_group_id, or one).
	partCount int
}

func eventStatement(e Event, raw eventRaw) string {
	if raw.Statement != nil && strings.TrimSpace(*raw.Statement) != "" {
		return *raw.Statement
	}
	if e.Statement != nil && strings.TrimSpace(*e.Statement) != "" {
		return *e.Statement
	}
	return ""
}

func normalizeLinkStatement(s string) string {
	return strings.Join(strings.Fields(strings.ToLower(strings.TrimSpace(s))), " ")
}

// controlTokens returns upper-case identifier/keyword tokens outside string
// literals and comments.
func controlTokens(s string) []string {
	var tokens []string
	var b strings.Builder
	flush := func() {
		if b.Len() > 0 {
			tokens = append(tokens, strings.ToUpper(b.String()))
			b.Reset()
		}
	}
	isWord := func(r rune) bool {
		return unicode.IsLetter(r) || unicode.IsDigit(r) || r == '_' || r == '$' || r == '#' || r == '@'
	}
	for i := 0; i < len(s); {
		if s[i] == '[' {
			flush()
			i++
			for i < len(s) {
				if s[i] == ']' {
					if i+1 < len(s) && s[i+1] == ']' {
						i += 2
						continue
					}
					i++
					break
				}
				i++
			}
			continue
		}
		if s[i] == '-' && i+1 < len(s) && s[i+1] == '-' {
			flush()
			i += 2
			for i < len(s) && s[i] != '\n' && s[i] != '\r' {
				i++
			}
			continue
		}
		if s[i] == '/' && i+1 < len(s) && s[i+1] == '*' {
			flush()
			i += 2
			depth := 1
			for i < len(s) && depth > 0 {
				if i+1 < len(s) && s[i] == '/' && s[i+1] == '*' {
					depth++
					i += 2
					continue
				}
				if i+1 < len(s) && s[i] == '*' && s[i+1] == '/' {
					depth--
					i += 2
					continue
				}
				i++
			}
			continue
		}
		if s[i] == '\'' || s[i] == '"' {
			flush()
			quote := s[i]
			i++
			for i < len(s) {
				ch := s[i]
				i++
				if ch == quote {
					if i < len(s) && s[i] == quote {
						i++
						continue
					}
					break
				}
			}
			continue
		}
		r, size := utf8.DecodeRuneInString(s[i:])
		if isWord(r) {
			b.WriteRune(r)
			i += size
			continue
		}
		flush()
		i += size
	}
	flush()
	return tokens
}

var firstControlKeyword = map[string]bool{"SET": true, "USE": true, "WAITFOR": true}

var otherCommandKeywords = map[string]bool{
	"SELECT": true, "INSERT": true, "UPDATE": true, "DELETE": true, "MERGE": true,
	"EXEC": true, "EXECUTE": true, "CREATE": true, "ALTER": true, "DROP": true,
	"TRUNCATE": true, "GRANT": true, "REVOKE": true, "DENY": true, "DBCC": true,
	"BACKUP": true, "RESTORE": true, "DECLARE": true, "IF": true, "WHILE": true,
	"BEGIN": true, "RETURN": true, "PRINT": true, "RAISERROR": true, "THROW": true,
	"OPEN": true, "FETCH": true, "CLOSE": true, "DEALLOCATE": true, "COMMIT": true,
	"ROLLBACK": true, "WITH": true, "RECONFIGURE": true, "KILL": true,
	"OPENROWSET": true, "BULK": true, "RECEIVE": true, "SEND": true, "USE": true,
	"WAITFOR": true,
}

// isControlOnlyBatchStatement is deliberately conservative: the batch's first
// token must be SET, USE or WAITFOR and no other statement/command keyword may
// appear anywhere outside strings/comments. Newline-separated commands are not
// assumed to be control-only; including a control batch only risks ambiguity,
// while excluding a real one causes a miss.
func isControlOnlyBatchStatement(stmt string) bool {
	tokens := controlTokens(stmt)
	if len(tokens) == 0 || !firstControlKeyword[tokens[0]] {
		return false
	}
	for _, tok := range tokens[1:] {
		if otherCommandKeywords[tok] {
			return false
		}
	}
	return true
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

type batchMember struct {
	event Event
	raw   eventRaw
	pos   filePos
}

func groupLogicalBatches(events []Event) []*logicalBatch {
	groups := map[string][]batchMember{}
	for _, e := range events {
		raw := parseEventRaw(e.Raw)
		key := logicalBatchKey(e, raw)
		groups[key] = append(groups[key], batchMember{event: e, raw: raw, pos: eventPos(e, raw)})
	}
	out := make([]*logicalBatch, 0, len(groups))
	for key, members := range groups {
		sort.Slice(members, func(i, j int) bool {
			ci := comparePos(members[i].pos, members[j].pos)
			if ci != 0 {
				return ci < 0
			}
			if members[i].event.SequenceNo != members[j].event.SequenceNo {
				return members[i].event.SequenceNo < members[j].event.SequenceNo
			}
			return members[i].event.ID < members[j].event.ID
		})
		rep := members[0]
		batchStatement := ""
		for _, m := range members {
			if st := eventStatement(m.event, m.raw); len(st) > len(batchStatement) {
				batchStatement = st
			}
		}
		// A split group's members share the counts; the first part is the id.
		out = append(out, &logicalBatch{
			key: key, rep: rep.event, raw: rep.raw, statement: batchStatement, occurred: rep.event.OccurredAt.UTC(),
			duration: rawInt64(rep.raw.DurationMilliseconds),
			pos:      rep.pos,
			rowsOut:  rawInt64(rep.raw.ResponseRows), rowsAff: rawInt64(rep.raw.AffectedRows),
			partCount: len(members),
		})
	}
	return out
}

func connKey(instance, database, connection string) string {
	return instance + "\x00" + database + "\x00" + connection
}

// linkCatalog groups logical batches by instance, database and connection,
// and indexes them by their logical key.
type linkCatalog struct {
	byConn map[string][]*logicalBatch
	byKey  map[string]*logicalBatch
}

func buildLinkCatalog(batchEvents []Event) *linkCatalog {
	cat := &linkCatalog{byConn: map[string][]*logicalBatch{}, byKey: map[string]*logicalBatch{}}
	for _, b := range groupLogicalBatches(batchEvents) {
		cat.byKey[b.key] = b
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
// candidate batches (excluding session-control-only batches) whose window
// [occurred_at_end - duration_ms - 10 ms, occurred_at_end] contains the access
// occurred_at; the candidate with the smallest occurred_at_end wins. If
// several distinct batches tie on that end, statement correspondence (the
// batch statement contains the normalized access statement) breaks the tie;
// otherwise the link is ambiguous. Stored/file order never decides a link.
func linkAccessToCatalog(access Event, raw eventRaw, cat *linkCatalog) linkResult {
	return linkAccessToCatalogWithStatement(access, raw, eventStatement(access, raw), cat)
}

// linkAccessToCatalogWithStatement is linkAccessToCatalog with an explicit
// statement text for the tie-break correspondence (the joined statement of a
// split access event).
func linkAccessToCatalogWithStatement(access Event, raw eventRaw, statement string, cat *linkCatalog) linkResult {
	if access.DatabaseName == nil || raw.ConnectionID == "" {
		return linkResult{unlinked: "missing"}
	}
	cands := cat.byConn[connKey(access.InstanceID, *access.DatabaseName, raw.ConnectionID)]
	if len(cands) == 0 {
		return linkResult{unlinked: "missing"}
	}
	var winners []*logicalBatch
	var minEnd time.Time
	for _, b := range cands {
		if isControlOnlyBatchStatement(b.statement) {
			continue
		}
		if access.OccurredAt.Before(b.windowStart()) || access.OccurredAt.After(b.occurred) {
			continue
		}
		switch {
		case len(winners) == 0 || b.occurred.Before(minEnd):
			minEnd = b.occurred
			winners = []*logicalBatch{b}
		case b.occurred.Equal(minEnd):
			winners = append(winners, b)
		}
	}
	if len(winners) == 0 {
		return linkResult{unlinked: "missing"}
	}
	if len(winners) == 1 {
		return linkResult{batch: winners[0]}
	}
	accessStmt := normalizeLinkStatement(statement)
	if accessStmt == "" {
		return linkResult{unlinked: "ambiguous"}
	}
	var preferred []*logicalBatch
	for _, b := range winners {
		batchStmt := normalizeLinkStatement(b.statement)
		if batchStmt != "" && strings.Contains(batchStmt, accessStmt) {
			preferred = append(preferred, b)
		}
	}
	if len(preferred) == 1 {
		return linkResult{batch: preferred[0]}
	}
	return linkResult{unlinked: "ambiguous"}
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

const (
	batchLoadLimit = 2000
	// batchLinkLookahead bounds how long after the latest matched event a
	// batch may end and still cover it (the link window uses the batch's
	// duration, which is unbounded in the stored raw JSON).
	batchLinkLookahead = 24 * time.Hour
)

func batchLoadLimitFor(eventCount int) int {
	limit := batchLoadLimit
	if eventCount > 0 {
		if eventCount >= MaxGroupScanEvents {
			return MaxGroupScanEvents
		}
		if doubled := eventCount * 2; doubled > limit {
			limit = doubled
		}
	}
	if limit > MaxGroupScanEvents {
		limit = MaxGroupScanEvents
	}
	return limit
}

// loadBatchEventsFor reads the batch/RPC_COMPLETED events that can be linked to
// any of events, bounded by each (instance, database) and a time range around
// the events. Batches linking an event end at or after it, so the range starts
// at the oldest event and looks a bounded time past the newest event.
func (s *Store) loadBatchEventsFor(ctx context.Context, events []Event) ([]Event, error) {
	type pair struct {
		instance, database string
		min, max           time.Time
		count              int
	}
	pairs := map[string]*pair{}
	for _, e := range events {
		if e.DatabaseName == nil {
			continue
		}
		k := rowCountsKey(e.InstanceID, *e.DatabaseName)
		p := pairs[k]
		if p == nil {
			p = &pair{instance: e.InstanceID, database: *e.DatabaseName, min: e.OccurredAt, max: e.OccurredAt}
			pairs[k] = p
		} else {
			if e.OccurredAt.Before(p.min) {
				p.min = e.OccurredAt
			}
			if e.OccurredAt.After(p.max) {
				p.max = e.OccurredAt
			}
		}
		p.count++
	}
	var out []Event
	keys := make([]string, 0, len(pairs))
	for k := range pairs {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	load := func(query string, args ...any) error {
		rows, err := s.db.QueryContext(ctx, query, args...)
		if err != nil {
			return fmt.Errorf("load batch events: %w", err)
		}
		for rows.Next() {
			e, err := scanEvent(rows)
			if err != nil {
				rows.Close()
				return fmt.Errorf("scan batch event: %w", err)
			}
			out = append(out, e)
		}
		if err := rows.Err(); err != nil {
			rows.Close()
			return fmt.Errorf("iterate batch events: %w", err)
		}
		if err := rows.Close(); err != nil {
			return fmt.Errorf("close batch events: %w", err)
		}
		return nil
	}
	for _, k := range keys {
		p := pairs[k]
		limit := batchLoadLimitFor(p.count)
		minAt := p.min.UTC().Format(timeLayout)
		maxAt := p.max.UTC().Format(timeLayout)
		// Batches ending inside the window, newest first.
		if err := load(`SELECT `+eventColumns+` FROM audit_events
			WHERE instance_id = ? AND database_name = ? AND action IN `+batchActionsIn+`
				AND occurred_at >= ? AND occurred_at <= ?
			ORDER BY occurred_at DESC, sequence_no DESC, id DESC LIMIT ?`,
			p.instance, p.database, minAt, maxAt, limit); err != nil {
			return nil, err
		}
		// Batches ending shortly after the newest event; nearest first.
		lookaheadAt := p.max.Add(batchLinkLookahead).UTC().Format(timeLayout)
		if err := load(`SELECT `+eventColumns+` FROM audit_events
			WHERE instance_id = ? AND database_name = ? AND action IN `+batchActionsIn+`
				AND occurred_at > ? AND occurred_at <= ?
			ORDER BY occurred_at ASC, sequence_no ASC, id ASC LIMIT ?`,
			p.instance, p.database, maxAt, lookaheadAt, limit); err != nil {
			return nil, err
		}
	}
	return out, nil
}

func sortAccessEventsAsc(events []Event) {
	type accessKey struct {
		e        Event
		pos      filePos
		occurred time.Time
		seq      uint64
		id       string
	}
	keys := make([]accessKey, len(events))
	for i, e := range events {
		raw := parseEventRaw(e.Raw)
		keys[i] = accessKey{e: e, pos: eventPos(e, raw), occurred: e.OccurredAt, seq: e.SequenceNo, id: e.ID}
	}
	sort.Slice(keys, func(i, j int) bool {
		if keys[i].pos.has && keys[j].pos.has {
			if c := comparePos(keys[i].pos, keys[j].pos); c != 0 {
				return c < 0
			}
		}
		if !keys[i].occurred.Equal(keys[j].occurred) {
			return keys[i].occurred.Before(keys[j].occurred)
		}
		if keys[i].seq != keys[j].seq {
			return keys[i].seq < keys[j].seq
		}
		return keys[i].id < keys[j].id
	})
	for i := range keys {
		events[i] = keys[i].e
	}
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

func (s *Store) enabledAccessEvents(ctx context.Context, events []Event) ([]Event, error) {
	enabled, err := s.EnabledRowCountDatabases(ctx)
	if err != nil {
		return nil, err
	}
	seen := map[string]bool{}
	var filtered []Event
	for _, e := range events {
		if seen[e.ID] {
			continue
		}
		seen[e.ID] = true
		if e.DatabaseName == nil || !enabled[rowCountsKey(e.InstanceID, *e.DatabaseName)] || !isAccessEvent(e) {
			continue
		}
		filtered = append(filtered, e)
	}
	return filtered, nil
}

func annotateAccessEventsWithCatalog(events []Event, cat *linkCatalog, cache rawCache) map[string]QueryResult {
	out := map[string]QueryResult{}
	if cache == nil {
		cache = newRawCache()
	}
	for _, e := range events {
		res := linkAccessToCatalog(e, cache.raw(e), cat)
		if res.batch != nil {
			out[e.ID] = *queryResultFromBatch(res.batch)
		} else {
			out[e.ID] = QueryResult{Unlinked: res.unlinked}
		}
	}
	return out
}

func (s *Store) queryResultsForGroupedPage(ctx context.Context, groups []EventGroup, cat *linkCatalog, cache rawCache) (map[string]QueryResult, error) {
	var events []Event
	seen := map[string]bool{}
	add := func(e Event) {
		if !seen[e.ID] {
			seen[e.ID] = true
			events = append(events, e)
		}
	}
	for _, g := range groups {
		add(g.Event)
		for _, c := range g.Children {
			add(c.Event)
		}
	}
	if len(events) == 0 {
		return map[string]QueryResult{}, nil
	}
	filtered, err := s.enabledAccessEvents(ctx, events)
	if err != nil {
		return nil, err
	}
	if len(filtered) == 0 {
		return map[string]QueryResult{}, nil
	}
	return annotateAccessEventsWithCatalog(filtered, cat, cache), nil
}

// AnnotateEventQueryResults adds the derived link state to the enabled-database
// access events of a page. Database keys without row counts enabled are
// absent (neither field is shown).
func (s *Store) AnnotateEventQueryResults(ctx context.Context, events []Event) (map[string]QueryResult, error) {
	filtered, err := s.enabledAccessEvents(ctx, events)
	if err != nil {
		return nil, err
	}
	if len(filtered) == 0 {
		return map[string]QueryResult{}, nil
	}
	batchEvents, err := s.loadBatchEventsFor(ctx, filtered)
	if err != nil {
		return nil, err
	}
	return annotateAccessEventsWithCatalog(filtered, buildLinkCatalog(batchEvents), newRawCache()), nil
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
