package store

import (
	"context"
	"fmt"
	"sort"
	"time"
)

// MaxGroupChildren bounds how many child summaries one grouped event carries.
// ChildrenTotal keeps the real count and truncated reports the cap.
const MaxGroupChildren = 100

// Bounds of the recent event window scanned by grouped listing.
const (
	MinGroupScanEvents = 5000
	MaxGroupScanEvents = 20000
)

// Group roles and link states exposed by the grouped read API.
const (
	EventGroupRoleParent     = "parent"
	EventGroupRoleChild      = "child"
	EventGroupRoleStandalone = "standalone"

	EventGroupLinkLinked    = "linked"
	EventGroupLinkAmbiguous = "ambiguous"
	EventGroupLinkMissing   = "missing"
)

// EventGroupChild is one logical child event (a statement run collapsed to one
// event) of a batch group.
type EventGroupChild struct {
	Event               Event
	Statement           *string
	SplitPart           bool
	StatementIncomplete bool
	MissingParts        []PartRange
	MissingEnd          bool
	Link                string
}

// EventGroup is one logical audit list row. For the list, Role is the top
// item's role (parent for a batch group, standalone otherwise). For detail,
// Role is the requested event's role in the group and ParentID names the
// group parent when Role is child.
type EventGroup struct {
	ID                  string
	Role                string
	ParentID            string
	Link                string
	Event               Event
	Statement           *string
	SplitPart           bool
	StatementIncomplete bool
	MissingParts        []PartRange
	MissingEnd          bool
	Children            []EventGroupChild
	ChildrenTotal       int

	latestOccurred time.Time
	latestSequence uint64
}

// logicalUnit is one logical list event: a split statement run collapsed to
// its first audit event, or a single event.
type logicalUnit struct {
	key         string
	event       Event
	raw         eventRaw
	pos         filePos
	rawSet      bool
	members     []Event
	split       bool
	splitLoaded bool
	statement   *string
	incomplete  bool
	missing     []PartRange
	missingEnd  bool
	link        string
}

func (u *logicalUnit) ensureRaw() {
	if u.rawSet {
		return
	}
	u.raw = parseEventRaw(u.event.Raw)
	u.pos = eventPos(u.event, u.raw)
	u.rawSet = true
}

// EventGroupPage is one bounded grouped list page. Total is exact when
// ScanCapped is false; when the scan cap truncated the matching events before
// exhausting them, ScanCapped is true and Total is offset + len(Groups).
type EventGroupPage struct {
	Groups       []EventGroup
	Total        int
	ScanCapped   bool
	QueryResults map[string]QueryResult
}

// QueryEventGroups returns the grouped view of the events matching f, newest
// group first, plus the total number of groups ignoring limit and offset.
// Limit and offset page groups, never splitting a group across pages. Hidden
// batch rows are not returned as groups by themselves, but serve as parents of
// their confidently linked visible access events. The scan is bounded to a
// recent event window; use QueryEventGroupsPage to observe ScanCapped.
func (s *Store) QueryEventGroups(ctx context.Context, f EventFilter) ([]EventGroup, int, error) {
	page, err := s.queryEventGroups(ctx, f, false)
	return page.Groups, page.Total, err
}

// QueryEventGroupsPage is QueryEventGroups plus the bounded-scan flag and the
// derived query results of the returned page, computed with the same link
// catalog built for grouping.
func (s *Store) QueryEventGroupsPage(ctx context.Context, f EventFilter) (EventGroupPage, error) {
	return s.queryEventGroups(ctx, f, true)
}

func (s *Store) queryEventGroups(ctx context.Context, f EventFilter, withResults bool) (EventGroupPage, error) {
	if f.Offset < 0 {
		return EventGroupPage{}, fmt.Errorf("query events: offset must be non-negative, got %d", f.Offset)
	}
	limit := f.Limit
	if limit <= 0 {
		limit = DefaultEventLimit
	}
	if limit > MaxEventLimit {
		limit = MaxEventLimit
	}
	f.ftsMatch = s.searchMatch(ctx, f.Query)
	f.ftsStatementMatch = s.searchMatchCols(ctx, f.StatementQuery, ftsStatementColumns)
	where, args := eventConditions(f, false)
	scanCap := groupScanCap(f.Offset, limit)
	matched, scanCapped, err := s.recentEventsForWhere(ctx, where, args, scanCap)
	if err != nil {
		return EventGroupPage{}, err
	}
	cache := newRawCache()
	groups, cat, err := s.buildEventGroups(ctx, matched, cache)
	if err != nil {
		return EventGroupPage{}, err
	}
	pageGroups := []EventGroup{}
	if f.Offset < len(groups) {
		end := min(f.Offset+limit, len(groups))
		pageGroups = append(pageGroups, groups[f.Offset:end]...)
	}
	total := len(groups)
	if scanCapped {
		total = f.Offset + len(pageGroups)
	}
	page := EventGroupPage{Groups: pageGroups, Total: total, ScanCapped: scanCapped}
	if withResults && len(pageGroups) > 0 && cat != nil {
		page.QueryResults, err = s.queryResultsForGroupedPage(ctx, pageGroups, cat, cache)
		if err != nil {
			return EventGroupPage{}, err
		}
	}
	return page, nil
}

// groupScanCap sizes the recent event window for a page: at least
// MinGroupScanEvents, four events per requested group, and at most
// MaxGroupScanEvents.
func groupScanCap(offset, limit int) int {
	if offset >= MaxGroupScanEvents || limit >= MaxGroupScanEvents {
		return MaxGroupScanEvents
	}
	target := offset + limit
	if target <= 0 {
		return MinGroupScanEvents
	}
	if target > MaxGroupScanEvents/4 {
		return MaxGroupScanEvents
	}
	scanCap := target * 4
	if scanCap < MinGroupScanEvents {
		scanCap = MinGroupScanEvents
	}
	return scanCap
}

func (s *Store) recentEventsForWhere(ctx context.Context, where string, args []any, limit int) ([]Event, bool, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events `+where+
		` ORDER BY occurred_at DESC, sequence_no DESC, id DESC LIMIT ?`,
		append(append([]any{}, args...), limit+1)...)
	if err != nil {
		return nil, false, fmt.Errorf("query events: %w", err)
	}
	defer rows.Close()
	out := make([]Event, 0, min(limit, 1024))
	capped := false
	for rows.Next() {
		if len(out) >= limit {
			capped = true
			break
		}
		e, err := scanEvent(rows)
		if err != nil {
			return nil, false, fmt.Errorf("scan event: %w", err)
		}
		out = append(out, e)
	}
	if err := rows.Err(); err != nil {
		return nil, false, fmt.Errorf("iterate events: %w", err)
	}
	return out, capped, nil
}

func (s *Store) logicalUnitsFromEvents(ctx context.Context, events []Event, cache rawCache) ([]*logicalUnit, error) {
	if len(events) == 0 {
		return nil, nil
	}
	if cache == nil {
		cache = newRawCache()
	}
	// Only records carrying a sequence group or a statement that filled its
	// audit record can start or belong to a split run (see statementRuns and
	// continues). Events with neither cannot be part of one, so skip the part
	// lookup entirely when none exist.
	candidates := make([]Event, 0, len(events))
	for _, e := range events {
		raw := cache.raw(e)
		if raw.SequenceGroupID != "" || fullStatementRecord(e, raw) {
			candidates = append(candidates, e)
		}
	}
	var records []partRecord
	if len(candidates) > 0 {
		var err error
		records, err = s.partRecordsForEvents(ctx, candidates)
		if err != nil {
			return nil, err
		}
	}
	runs := statementRuns(records)
	runOf := map[string]int{}
	for i, run := range runs {
		for _, p := range run {
			runOf[p.id] = i
		}
	}
	byID := map[string]Event{}
	for _, e := range events {
		byID[e.ID] = e
	}
	units := map[string]*logicalUnit{}
	var order []string
	seen := map[string]bool{}
	for _, e := range events {
		if seen[e.ID] {
			continue
		}
		seen[e.ID] = true
		key, runLen := e.ID, 1
		if idx, ok := runOf[e.ID]; ok {
			key, runLen = runs[idx][0].id, len(runs[idx])
		}
		u := units[key]
		if u == nil {
			raw := cache.raw(e)
			u = &logicalUnit{key: key, event: e, raw: raw, pos: eventPos(e, raw), rawSet: true, split: runLen > 1}
			units[key] = u
			order = append(order, key)
		}
		u.members = append(u.members, e)
	}
	var missing []any
	for _, key := range order {
		u := units[key]
		if u.event.ID != key || u.split {
			if _, ok := byID[key]; !ok && u.event.ID != key {
				missing = append(missing, key)
			}
		}
	}
	if len(missing) > 0 {
		const chunk = 400
		for start := 0; start < len(missing); start += chunk {
			end := min(start+chunk, len(missing))
			loaded, err := s.eventsByID(ctx, missing[start:end])
			if err != nil {
				return nil, fmt.Errorf("load statement run representatives: %w", err)
			}
			for _, u := range units {
				if rep, ok := loaded[u.key]; ok {
					u.event = rep
					u.raw = cache.raw(rep)
					u.pos = eventPos(rep, u.raw)
					u.rawSet = true
				}
			}
		}
	}
	for _, key := range order {
		u := units[key]
		if rep, ok := byID[u.key]; ok {
			u.event = rep
			u.raw = cache.raw(rep)
			u.pos = eventPos(rep, u.raw)
			u.rawSet = true
		}
		if err := s.resolveUnitSplit(ctx, u); err != nil {
			return nil, err
		}
	}
	out := make([]*logicalUnit, 0, len(order))
	for _, key := range order {
		out = append(out, units[key])
	}
	return out, nil
}

func (s *Store) resolveUnitSplit(ctx context.Context, u *logicalUnit) error {
	if !u.split || u.splitLoaded {
		return nil
	}
	parts, err := s.EventParts(ctx, u.event)
	if err != nil {
		return err
	}
	u.splitLoaded = true
	u.incomplete = parts.Incomplete
	u.missing = parts.MissingParts
	u.missingEnd = parts.MissingEnd
	joined := parts.JoinedStatement
	switch {
	case joined != "" || u.event.Statement != nil:
		stmt := joined
		u.statement = &stmt
	default:
		u.statement = nil
	}
	return nil
}

type groupAccumulator struct {
	batch         *logicalBatch
	matchedParent *logicalUnit
	children      []*logicalUnit
	standalone    *logicalUnit
}

func (s *Store) buildEventGroups(ctx context.Context, matched []Event, cache rawCache) ([]EventGroup, *linkCatalog, error) {
	if len(matched) == 0 {
		return []EventGroup{}, nil, nil
	}
	if cache == nil {
		cache = newRawCache()
	}
	units, err := s.logicalUnitsFromEvents(ctx, matched, cache)
	if err != nil {
		return nil, nil, err
	}
	linkEvents := make([]Event, 0, len(matched))
	for _, e := range matched {
		if isAccessEvent(e) || isBatchAction(e.Action) {
			linkEvents = append(linkEvents, e)
		}
	}
	batchEvents, err := s.loadBatchEventsFor(ctx, linkEvents)
	if err != nil {
		return nil, nil, err
	}
	var extra []Event
	for _, e := range matched {
		if isBatchAction(e.Action) {
			extra = append(extra, e)
		}
	}
	for _, u := range units {
		if isBatchAction(u.event.Action) {
			extra = append(extra, u.event)
		}
	}
	cat := buildLinkCatalog(dedupeEvents(append(batchEvents, extra...)))

	batchGroups := map[string]*groupAccumulator{}
	standaloneGroups := map[string]*groupAccumulator{}
	ensureBatch := func(key string, b *logicalBatch) *groupAccumulator {
		agg := batchGroups[key]
		if agg == nil {
			agg = &groupAccumulator{batch: b}
			batchGroups[key] = agg
		} else if agg.batch == nil && b != nil {
			agg.batch = b
		}
		return agg
	}
	for _, u := range units {
		raw := cache.raw(u.event)
		switch {
		case isBatchAction(u.event.Action):
			key := logicalBatchKey(u.event, raw)
			b := cat.byKey[key]
			if b == nil {
				b = logicalBatchFromEvent(u.event)
			}
			agg := ensureBatch(key, b)
			if agg.matchedParent == nil {
				agg.matchedParent = u
			}
		case isAccessEvent(u.event):
			linkStmt := eventStatement(u.event, raw)
			if u.split {
				if u.statement != nil {
					linkStmt = *u.statement
				} else {
					linkStmt = ""
				}
			}
			res := linkAccessToCatalogWithStatement(u.event, raw, linkStmt, cat)
			if res.batch != nil {
				agg := ensureBatch(res.batch.key, res.batch)
				agg.children = append(agg.children, u)
				continue
			}
			link := res.unlinked
			if link == "" {
				link = EventGroupLinkMissing
			}
			u.link = link
			standaloneGroups[u.key] = &groupAccumulator{standalone: u}
		default:
			u.link = EventGroupLinkMissing
			standaloneGroups[u.key] = &groupAccumulator{standalone: u}
		}
	}

	out := make([]EventGroup, 0, len(batchGroups)+len(standaloneGroups))
	for _, agg := range batchGroups {
		if agg.matchedParent == nil && len(agg.children) == 0 {
			continue
		}
		b := agg.batch
		if b == nil {
			b = logicalBatchFromEvent(agg.matchedParent.event)
		}
		parentSplit := agg.matchedParent != nil && agg.matchedParent.split
		group, err := s.buildBatchEventGroup(ctx, b, agg.children, EventGroupRoleParent, "", parentSplit)
		if err != nil {
			return nil, nil, err
		}
		out = append(out, group)
	}
	for _, agg := range standaloneGroups {
		u := agg.standalone
		stmt := u.event.Statement
		if u.split {
			stmt = u.statement
		}
		latest, seq := latestOccurrence(u.event)
		out = append(out, EventGroup{
			ID: u.key, Role: EventGroupRoleStandalone, Link: u.link, Event: u.event,
			Statement: stmt, SplitPart: u.split, StatementIncomplete: u.incomplete,
			MissingParts: u.missing, MissingEnd: u.missingEnd,
			latestOccurred: latest, latestSequence: seq,
		})
	}
	sort.Slice(out, func(i, j int) bool {
		if !out[i].latestOccurred.Equal(out[j].latestOccurred) {
			return out[i].latestOccurred.After(out[j].latestOccurred)
		}
		if out[i].latestSequence != out[j].latestSequence {
			return out[i].latestSequence > out[j].latestSequence
		}
		return out[i].ID < out[j].ID
	})
	return out, cat, nil
}

func (s *Store) buildBatchEventGroup(ctx context.Context, b *logicalBatch, units []*logicalUnit, role, parentID string, parentSplit bool) (EventGroup, error) {
	for _, u := range units {
		if err := s.resolveUnitSplit(ctx, u); err != nil {
			return EventGroup{}, err
		}
	}
	sortLogicalUnitsAsc(units)
	totalChildren := len(units)
	limited := units
	if len(limited) > MaxGroupChildren {
		limited = limited[:MaxGroupChildren]
	}
	children := make([]EventGroupChild, 0, len(limited))
	for _, u := range limited {
		stmt := u.event.Statement
		if u.split {
			stmt = u.statement
		}
		children = append(children, EventGroupChild{
			Event: u.event, Statement: stmt, SplitPart: u.split,
			StatementIncomplete: u.incomplete, MissingParts: u.missing, MissingEnd: u.missingEnd,
			Link: EventGroupLinkLinked,
		})
	}
	split := b.partCount > 1 || parentSplit
	var stmtPtr *string
	var incomplete bool
	var missing []PartRange
	var missingEnd bool
	if split {
		parts, err := s.EventParts(ctx, b.rep)
		if err != nil {
			return EventGroup{}, err
		}
		joined := parts.JoinedStatement
		if joined == "" && b.statement != "" {
			joined = b.statement
		}
		if joined != "" || b.rep.Statement != nil {
			st := joined
			stmtPtr = &st
		}
		incomplete, missing, missingEnd = parts.Incomplete, parts.MissingParts, parts.MissingEnd
	} else {
		st := eventStatement(b.rep, b.raw)
		if st == "" {
			st = b.statement
		}
		if st != "" {
			stmtPtr = &st
		} else {
			stmtPtr = b.rep.Statement
		}
	}
	events := make([]Event, 0, len(units)+1)
	events = append(events, b.rep)
	for _, u := range units {
		events = append(events, u.event)
	}
	latest, seq := latestOccurrence(events...)
	return EventGroup{
		ID: b.rep.ID, Role: role, ParentID: parentID, Link: EventGroupLinkLinked, Event: b.rep,
		Statement: stmtPtr, SplitPart: split, StatementIncomplete: incomplete,
		MissingParts: missing, MissingEnd: missingEnd,
		Children: children, ChildrenTotal: totalChildren,
		latestOccurred: latest, latestSequence: seq,
	}, nil
}

func latestOccurrence(events ...Event) (time.Time, uint64) {
	var latest time.Time
	var seq uint64
	for _, e := range events {
		t := e.OccurredAt.UTC()
		if latest.IsZero() || t.After(latest) {
			latest, seq = t, e.SequenceNo
			continue
		}
		if t.Equal(latest) && e.SequenceNo > seq {
			seq = e.SequenceNo
		}
	}
	return latest, seq
}

func sortLogicalUnitsAsc(units []*logicalUnit) {
	type unitKey struct {
		unit     *logicalUnit
		has      bool
		pos      filePos
		occurred time.Time
		seq      uint64
		id       string
	}
	keys := make([]unitKey, len(units))
	for i, u := range units {
		u.ensureRaw()
		keys[i] = unitKey{unit: u, has: u.pos.has, pos: u.pos, occurred: u.event.OccurredAt,
			seq: u.event.SequenceNo, id: u.event.ID}
	}
	sort.Slice(keys, func(i, j int) bool {
		if keys[i].has && keys[j].has {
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
		units[i] = keys[i].unit
	}
}

func dedupeEvents(events []Event) []Event {
	seen := map[string]bool{}
	out := make([]Event, 0, len(events))
	for _, e := range events {
		if seen[e.ID] {
			continue
		}
		seen[e.ID] = true
		out = append(out, e)
	}
	return out
}

func logicalBatchFromEvent(e Event) *logicalBatch {
	if batches := groupLogicalBatches([]Event{e}); len(batches) > 0 {
		return batches[0]
	}
	raw := parseEventRaw(e.Raw)
	return &logicalBatch{
		key: logicalBatchKey(e, raw), rep: e, raw: raw, statement: eventStatement(e, raw),
		occurred: e.OccurredAt.UTC(), duration: rawInt64(raw.DurationMilliseconds),
		pos: eventPos(e, raw), rowsOut: rawInt64(raw.ResponseRows), rowsAff: rawInt64(raw.AffectedRows),
		partCount: 1,
	}
}

func (s *Store) logicalBatchForEvent(ctx context.Context, e Event) (*logicalBatch, error) {
	raw := parseEventRaw(e.Raw)
	members := []Event{e}
	if raw.SequenceGroupID != "" && e.DatabaseName != nil {
		rows, err := s.db.QueryContext(ctx, `SELECT `+eventColumns+` FROM audit_events
			WHERE instance_id = ? AND database_name = ? AND action IN `+batchActionsIn+`
				AND COALESCE(CASE WHEN json_valid(raw) THEN json_extract(raw, '$.sequence_group_id') END, '') = ?
			ORDER BY occurred_at ASC, sequence_no ASC, id ASC`,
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
		if err := rows.Close(); err != nil {
			return nil, fmt.Errorf("close batch group: %w", err)
		}
		if len(group) > 0 {
			members = group
		}
	}
	batches := groupLogicalBatches(members)
	if len(batches) == 0 {
		return nil, nil
	}
	return batches[0], nil
}

func (s *Store) batchChildren(ctx context.Context, b *logicalBatch) ([]*logicalUnit, error) {
	accesses, err := s.linkedAccessEventsForTargets(ctx, []*logicalBatch{b})
	if err != nil {
		return nil, err
	}
	if len(accesses) == 0 {
		return nil, nil
	}
	return s.logicalUnitsFromEvents(ctx, accesses, newRawCache())
}

// EventGroupForEvent returns the detail group context of one event: its batch
// parent and linked children when it belongs to a confidently linked batch, or
// its standalone/split-statement group otherwise.
func (s *Store) EventGroupForEvent(ctx context.Context, e Event) (EventGroup, error) {
	raw := parseEventRaw(e.Raw)
	if isBatchAction(e.Action) {
		b, err := s.logicalBatchForEvent(ctx, e)
		if err != nil {
			return EventGroup{}, err
		}
		if b == nil {
			b = logicalBatchFromEvent(e)
		}
		children, err := s.batchChildren(ctx, b)
		if err != nil {
			return EventGroup{}, err
		}
		parentSplit := false
		if run, _, err := s.statementRunRecords(ctx, b.rep); err == nil && len(run) > 1 {
			parentSplit = true
		}
		return s.buildBatchEventGroup(ctx, b, children, EventGroupRoleParent, "", parentSplit)
	}
	run, _, err := s.statementRunRecords(ctx, e)
	if err != nil {
		return EventGroup{}, err
	}
	split := len(run) > 1
	repID := e.ID
	if split {
		repID = run[0].id
	}
	parts, err := s.EventParts(ctx, e)
	if err != nil {
		return EventGroup{}, err
	}
	joined := parts.JoinedStatement
	var stmtPtr *string
	if joined != "" || e.Statement != nil {
		st := joined
		stmtPtr = &st
	}
	anchor := e
	if repID != e.ID {
		loaded, err := s.eventsByID(ctx, []any{repID})
		if err != nil {
			return EventGroup{}, fmt.Errorf("load statement run representative: %w", err)
		}
		if rep, ok := loaded[repID]; ok {
			anchor = rep
		}
	}
	if isAccessEvent(e) {
		linkStmt := eventStatement(e, raw)
		if split {
			linkStmt = joined
		}
		batchEvents, err := s.loadBatchEventsFor(ctx, []Event{e})
		if err != nil {
			return EventGroup{}, err
		}
		cat := buildLinkCatalog(batchEvents)
		res := linkAccessToCatalogWithStatement(e, raw, linkStmt, cat)
		if res.batch != nil {
			children, err := s.batchChildren(ctx, res.batch)
			if err != nil {
				return EventGroup{}, err
			}
			return s.buildBatchEventGroup(ctx, res.batch, children, EventGroupRoleChild, res.batch.rep.ID, res.batch.partCount > 1)
		}
		link := res.unlinked
		if link == "" {
			link = EventGroupLinkMissing
		}
		latest, seq := latestOccurrence(anchor)
		return EventGroup{
			ID: repID, Role: EventGroupRoleStandalone, Link: link, Event: anchor,
			Statement: stmtPtr, SplitPart: split, StatementIncomplete: parts.Incomplete,
			MissingParts: parts.MissingParts, MissingEnd: parts.MissingEnd,
			latestOccurred: latest, latestSequence: seq,
		}, nil
	}
	latest, seq := latestOccurrence(anchor)
	return EventGroup{
		ID: repID, Role: EventGroupRoleStandalone, Link: EventGroupLinkMissing, Event: anchor,
		Statement: stmtPtr, SplitPart: split, StatementIncomplete: parts.Incomplete,
		MissingParts: parts.MissingParts, MissingEnd: parts.MissingEnd,
		latestOccurred: latest, latestSequence: seq,
	}, nil
}
