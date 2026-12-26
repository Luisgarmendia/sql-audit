package api

import (
	"context"

	"github.com/sqlaudit/control-plane/internal/store"
)

// eventChildResponse is one bounded child summary inside a grouped event.
type eventChildResponse struct {
	ID           string  `json:"id"`
	OccurredAt   string  `json:"occurred_at"`
	ReceivedAt   string  `json:"received_at"`
	InstanceID   string  `json:"instance_id"`
	DatabaseName *string `json:"database_name"`
	Engine       string  `json:"engine"`
	Category     string  `json:"category"`
	Action       string  `json:"action"`
	Principal    string  `json:"principal"`
	ClientHost   *string `json:"client_host"`
	ObjectName   *string `json:"object_name"`
	Success      bool    `json:"success"`
	Severity     string  `json:"severity"`
	SessionID    string  `json:"session_id"`
	SequenceNo   uint64  `json:"sequence_no"`

	ApplicationName     *string             `json:"application_name"`
	Statement           *string             `json:"statement"`
	SplitPart           bool                `json:"split_part"`
	StatementIncomplete bool                `json:"statement_incomplete,omitempty"`
	MissingParts        []partRangeResponse `json:"missing_parts,omitempty"`
	MissingEnd          bool                `json:"missing_end,omitempty"`

	GroupID       string `json:"group_id"`
	GroupRole     string `json:"group_role"`
	GroupParentID string `json:"group_parent_id"`
	GroupLink     string `json:"group_link"`

	QueryRows     *int64 `json:"query_rows,omitempty"`
	QueryMs       *int64 `json:"query_ms,omitempty"`
	QueryUnlinked bool   `json:"query_unlinked,omitempty"`
}

// eventGroupDetailResponse is the additive group object of GET /api/events/{id}.
type eventGroupDetailResponse struct {
	GroupID             string               `json:"group_id"`
	GroupRole           string               `json:"group_role"`
	GroupParentID       string               `json:"group_parent_id,omitempty"`
	GroupLink           string               `json:"group_link"`
	GroupCount          int                  `json:"group_count"`
	Statement           *string              `json:"statement"`
	JoinedStatement     string               `json:"joined_statement"`
	SplitPart           bool                 `json:"split_part"`
	StatementIncomplete bool                 `json:"statement_incomplete"`
	MissingParts        []partRangeResponse  `json:"missing_parts"`
	MissingEnd          bool                 `json:"missing_end"`
	Children            []eventChildResponse `json:"children"`
	ChildrenTotal       int                  `json:"children_total"`
	ChildrenTruncated   bool                 `json:"children_truncated"`
}

func toPartRangeResponses(parts []store.PartRange) []partRangeResponse {
	out := make([]partRangeResponse, 0, len(parts))
	for _, p := range parts {
		out = append(out, partRangeResponse{From: p.From, To: p.To})
	}
	return out
}

func toChildResponse(c store.EventGroupChild, groupID string) eventChildResponse {
	out := eventChildResponse{
		ID:                  c.Event.ID,
		OccurredAt:          formatTime(c.Event.OccurredAt),
		ReceivedAt:          formatTime(c.Event.ReceivedAt),
		InstanceID:          c.Event.InstanceID,
		DatabaseName:        c.Event.DatabaseName,
		Engine:              c.Event.Engine,
		Category:            c.Event.Category,
		Action:              c.Event.Action,
		Principal:           c.Event.Principal,
		ClientHost:          c.Event.ClientHost,
		ObjectName:          c.Event.ObjectName,
		Success:             c.Event.Success,
		Severity:            c.Event.Severity,
		SessionID:           c.Event.SessionID,
		SequenceNo:          c.Event.SequenceNo,
		ApplicationName:     c.Event.ApplicationName,
		Statement:           c.Statement,
		SplitPart:           c.SplitPart,
		StatementIncomplete: c.StatementIncomplete,
		MissingEnd:          c.MissingEnd,
		GroupID:             groupID,
		GroupRole:           store.EventGroupRoleChild,
		GroupParentID:       groupID,
		GroupLink:           c.Link,
	}
	if c.StatementIncomplete || len(c.MissingParts) > 0 {
		out.MissingParts = toPartRangeResponses(c.MissingParts)
	}
	return out
}

func toChildResponses(children []store.EventGroupChild, groupID string) []eventChildResponse {
	out := make([]eventChildResponse, 0, len(children))
	for _, c := range children {
		out = append(out, toChildResponse(c, groupID))
	}
	return out
}

func toGroupedEventResponse(g store.EventGroup) eventResponse {
	item := toEventResponse(g.Event)
	item.Statement = g.Statement
	item.SplitPart = g.SplitPart
	item.GroupID = g.ID
	item.GroupRole = g.Role
	item.GroupParentID = g.ParentID
	item.GroupLink = g.Link
	count := g.ChildrenTotal
	item.GroupCount = &count
	if g.StatementIncomplete || len(g.MissingParts) > 0 {
		item.StatementIncomplete = g.StatementIncomplete
		item.MissingParts = toPartRangeResponses(g.MissingParts)
		item.MissingEnd = g.MissingEnd
	}
	if g.Role == store.EventGroupRoleParent || len(g.Children) > 0 {
		item.Children = toChildResponses(g.Children, g.ID)
		item.ChildrenTotal = g.ChildrenTotal
		item.ChildrenTruncated = g.ChildrenTotal > len(g.Children)
	}
	return item
}

func newGroupedEventsResponse(groups []store.EventGroup, total int, f store.EventFilter) eventsResponse {
	out := make([]eventResponse, 0, len(groups))
	for _, g := range groups {
		out = append(out, toGroupedEventResponse(g))
	}
	return eventsResponse{Items: out, Total: total, Limit: f.Limit, Offset: f.Offset}
}

func toEventGroupDetailResponse(g store.EventGroup) eventGroupDetailResponse {
	out := eventGroupDetailResponse{
		GroupID:             g.ID,
		GroupRole:           g.Role,
		GroupParentID:       g.ParentID,
		GroupLink:           g.Link,
		GroupCount:          g.ChildrenTotal,
		Statement:           g.Statement,
		SplitPart:           g.SplitPart,
		StatementIncomplete: g.StatementIncomplete,
		MissingParts:        toPartRangeResponses(g.MissingParts),
		MissingEnd:          g.MissingEnd,
		Children:            make([]eventChildResponse, 0, len(g.Children)),
		ChildrenTotal:       g.ChildrenTotal,
		ChildrenTruncated:   g.ChildrenTotal > len(g.Children),
	}
	if g.Statement != nil {
		out.JoinedStatement = *g.Statement
	}
	for _, c := range g.Children {
		out.Children = append(out.Children, toChildResponse(c, g.ID))
	}
	return out
}

func applyQueryResultToEvent(qr store.QueryResult, item *eventResponse) {
	if qr.Unlinked != "" {
		item.QueryUnlinked = true
		return
	}
	rows := qr.RowsReturned
	if qr.RowsAffected > rows {
		rows = qr.RowsAffected
	}
	ms := qr.DurationMs
	item.QueryRows = &rows
	item.QueryMs = &ms
}

func applyQueryResultToChild(qr store.QueryResult, child *eventChildResponse) {
	if qr.Unlinked != "" {
		child.QueryUnlinked = true
		return
	}
	rows := qr.RowsReturned
	if qr.RowsAffected > rows {
		rows = qr.RowsAffected
	}
	ms := qr.DurationMs
	child.QueryRows = &rows
	child.QueryMs = &ms
}

func (s *server) annotateGroupedQueryResults(ctx context.Context, groups []store.EventGroup, items []eventResponse) error {
	var evs []store.Event
	seen := map[string]bool{}
	add := func(e store.Event) {
		if !seen[e.ID] {
			seen[e.ID] = true
			evs = append(evs, e)
		}
	}
	for _, g := range groups {
		add(g.Event)
		for _, c := range g.Children {
			add(c.Event)
		}
	}
	if len(evs) == 0 {
		return nil
	}
	results, err := s.store.AnnotateEventQueryResults(ctx, evs)
	if err != nil {
		return err
	}
	for i := range items {
		if i >= len(groups) {
			break
		}
		if qr, ok := results[groups[i].Event.ID]; ok {
			applyQueryResultToEvent(qr, &items[i])
		}
		for j := range items[i].Children {
			if j >= len(groups[i].Children) {
				break
			}
			if qr, ok := results[groups[i].Children[j].Event.ID]; ok {
				applyQueryResultToChild(qr, &items[i].Children[j])
			}
		}
	}
	return nil
}
