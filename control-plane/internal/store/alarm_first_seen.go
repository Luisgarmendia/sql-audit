package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"strings"
	"time"
)

const (
	// maxFirstSeenLearningDays is the longest learning period.
	maxFirstSeenLearningDays = 365
	// firstSeenRefresh is how stale last_at may get before it is rewritten.
	firstSeenRefresh = 24 * time.Hour
)

// maxFirstSeenPairs bounds the pairs one rule remembers; past it the ones not
// seen for longest are dropped.
var maxFirstSeenPairs = 100_000

// firstLoginConds selects the events a first-seen rule learns from: the
// successful logins with a client host that match its filter.
func firstLoginConds(r AlarmRule) ([]string, []any) {
	conds, args := alarmFilterConditions(r.Filter)
	return append(conds, loginAttemptSQL, "success = 1", "COALESCE(client_host, '') <> ''"), args
}

// LearnFirstSeen records the principal and host pairs of the rule's logins in
// [from, to). The first call also learns every stored login before to and
// starts the learning period at to. A pair is marked to alert when its first
// login is past the learning period and no stored event shows it earlier. A
// recorded pair is never marked again, whatever arrives later.
func (s *Store) LearnFirstSeen(ctx context.Context, r AlarmRule, from, to time.Time) error {
	wrap := func(err error) error { return fmt.Errorf("learn first seen of rule %s: %w", r.ID, err) }
	var started string
	err := s.db.QueryRowContext(ctx, `SELECT started_at FROM alarm_first_seen_state WHERE rule_id = ?`, r.ID).Scan(&started)
	if errors.Is(err, sql.ErrNoRows) {
		if err := s.startFirstSeen(ctx, r, to); err != nil {
			return wrap(err)
		}
		return nil
	}
	if err != nil {
		return wrap(err)
	}
	startedAt, err := parseEventTime(started)
	if err != nil {
		return wrap(err)
	}
	until := startedAt.Add(time.Duration(r.FirstSeen.LearningDays) * 24 * time.Hour).Format(timeLayout)
	conds, args := firstLoginConds(r)
	conds = append(conds, "occurred_at >= ?", "occurred_at < ?")
	args = append(args, from.UTC().Format(timeLayout), to.UTC().Format(timeLayout))
	where := " FROM audit_events WHERE " + strings.Join(conds, " AND ")
	now := to.UTC().Format(timeLayout)

	// keep the pairs still in use from being the ones dropped
	if _, err := s.db.ExecContext(ctx, `UPDATE alarm_first_seen SET last_at = ? WHERE rule_id = ? AND last_at < ?
		AND (principal, client_host) IN (SELECT lower(principal), lower(client_host)`+where+`)`,
		append([]any{now, r.ID, to.Add(-firstSeenRefresh).UTC().Format(timeLayout)}, args...)...); err != nil {
		return wrap(err)
	}
	// with one min(), SQLite takes id from the row holding it
	rows, err := s.db.QueryContext(ctx, `SELECT p, h, id, at FROM (
		SELECT lower(principal) AS p, lower(client_host) AS h, id, MIN(occurred_at) AS at`+where+` GROUP BY 1, 2)
		WHERE NOT EXISTS (SELECT 1 FROM alarm_first_seen WHERE rule_id = ? AND principal = p AND client_host = h)`,
		append(append([]any{}, args...), r.ID)...)
	if err != nil {
		return wrap(err)
	}
	type pair struct{ principal, host, id, at string }
	var unknown []pair
	for rows.Next() {
		var p pair
		if err := rows.Scan(&p.principal, &p.host, &p.id, &p.at); err != nil {
			_ = rows.Close()
			return wrap(err)
		}
		unknown = append(unknown, p)
	}
	if err := errors.Join(rows.Err(), rows.Close()); err != nil {
		return wrap(err)
	}
	if len(unknown) == 0 {
		return nil
	}
	for _, p := range unknown {
		alert := p.at >= until
		if alert {
			// an event delivered after its window was never learnt
			var earlier bool
			if err := s.db.QueryRowContext(ctx, firstSeenEarlierSQL(r), firstSeenEarlierArgs(r, p.principal, p.host, p.at)...).Scan(&earlier); err != nil {
				return wrap(err)
			}
			alert = !earlier
		}
		if _, err := s.db.ExecContext(ctx, `INSERT OR IGNORE INTO alarm_first_seen
			(rule_id, principal, client_host, event_id, first_at, last_at, alert) VALUES (?, ?, ?, ?, ?, ?, ?)`,
			r.ID, p.principal, p.host, p.id, p.at, now, alert); err != nil {
			return wrap(err)
		}
	}
	if _, err := s.db.ExecContext(ctx, `DELETE FROM alarm_first_seen WHERE rule_id = ?1 AND (principal, client_host) IN (
		SELECT principal, client_host FROM alarm_first_seen WHERE rule_id = ?1
		ORDER BY last_at DESC, first_at DESC LIMIT -1 OFFSET ?2)`, r.ID, maxFirstSeenPairs); err != nil {
		return wrap(err)
	}
	return nil
}

// firstSeenEarlierSQL asks for a stored login of one pair before a time. It
// reads only that principal's events.
func firstSeenEarlierSQL(r AlarmRule) string {
	conds, _ := firstLoginConds(r)
	return `SELECT EXISTS (SELECT 1 FROM audit_events INDEXED BY idx_audit_events_principal_occurred
		WHERE lower(principal) = ? AND occurred_at < ? AND lower(client_host) = ? AND ` + strings.Join(conds, " AND ") + `)`
}

func firstSeenEarlierArgs(r AlarmRule, principal, host, before string) []any {
	_, args := firstLoginConds(r)
	return append([]any{principal, before, host}, args...)
}

// startFirstSeen learns the stored logins and starts the learning period, in
// one transaction so a restart repeats all of it or none.
func (s *Store) startFirstSeen(ctx context.Context, r AlarmRule, now time.Time) error {
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback() }()
	at := now.UTC().Format(timeLayout)
	conds, args := firstLoginConds(r)
	conds = append(conds, "occurred_at < ?")
	args = append([]any{r.ID}, args...)
	args = append(args, at, maxFirstSeenPairs)
	// the pairs used last are kept when there are more than the bound
	if _, err := tx.ExecContext(ctx, `INSERT OR IGNORE INTO alarm_first_seen
		(rule_id, principal, client_host, event_id, first_at, last_at, alert)
		SELECT ?, lower(principal), lower(client_host), MIN(id), MIN(occurred_at), MAX(occurred_at), 0
		FROM audit_events WHERE `+strings.Join(conds, " AND ")+`
		GROUP BY 2, 3 ORDER BY 6 DESC LIMIT ?`, args...); err != nil {
		return err
	}
	if _, err := tx.ExecContext(ctx, `INSERT INTO alarm_first_seen_state (rule_id, started_at) VALUES (?, ?)`,
		r.ID, at); err != nil {
		return err
	}
	return tx.Commit()
}

// firstSeenCondition selects the events of [from, to) that are the first login
// of their pair: what the rule learnt, or for a preview its history.
func firstSeenCondition(r AlarmRule, from, to time.Time) (string, []any) {
	if r.history != "" {
		return "id IN (SELECT value FROM json_each(?))", []any{r.history}
	}
	return `id IN (SELECT event_id FROM alarm_first_seen
		WHERE rule_id = ? AND alert = 1 AND first_at >= ? AND first_at < ?)`,
		[]any{r.ID, from.UTC().Format(timeLayout), to.UTC().Format(timeLayout)}
}

// firstSeenHistory is what the rule would have alerted over the stored events:
// the ids, as a JSON array, of the first login of each pair that came after a
// learning period counted from the first stored login. It writes nothing.
func (s *Store) firstSeenHistory(ctx context.Context, r AlarmRule) (string, error) {
	conds, args := firstLoginConds(r)
	days := fmt.Sprintf("+%d days", r.FirstSeen.LearningDays)
	// timestamps compare as text: only the date part moves
	var ids string
	if err := s.db.QueryRowContext(ctx, `WITH firsts AS (
			SELECT id, MIN(occurred_at) AS first_at FROM audit_events WHERE `+strings.Join(conds, " AND ")+`
			GROUP BY lower(principal), lower(client_host)),
		learnt AS (SELECT MIN(first_at) AS start FROM firsts)
		SELECT json_group_array(id) FROM firsts, learnt
		WHERE first_at >= strftime('%Y-%m-%dT%H:%M:%S', substr(start, 1, 19), ?) || substr(start, 20)`,
		append(args, days)...).Scan(&ids); err != nil {
		return "", fmt.Errorf("first seen history: %w", err)
	}
	return ids, nil
}
