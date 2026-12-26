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

// firstSeenBatch is how many stored events one activation step reads, and
// firstSeenBudget how long one evaluation keeps taking steps.
var (
	firstSeenBatch  = 5_000
	firstSeenBudget = 2 * time.Second
)

// firstLoginConds selects the events a first-seen rule learns from: the
// successful logins with a client host that match its filter. Recovered events
// never teach the rule a pair or count as an earlier login.
func firstLoginConds(r AlarmRule) ([]string, []any) {
	conds, args := alarmFilterConditions(r.Filter)
	return append(conds, loginAttemptSQL, "success = 1", "COALESCE(client_host, '') <> ''", "recovered = 0"), args
}

// LearnFirstSeen records the principal and host pairs of the rule's logins in
// [from, to). The first call starts the learning period at to and begins
// learning the stored logins before it, in short steps that may take several
// calls; until they are all learnt nothing else is recorded, so nothing alerts.
// A pair is marked to alert when its first login is past the learning period
// and no stored event shows it earlier. A recorded pair is never marked again,
// whatever arrives later.
func (s *Store) LearnFirstSeen(ctx context.Context, r AlarmRule, from, to time.Time) error {
	wrap := func(err error) error { return fmt.Errorf("learn first seen of rule %s: %w", r.ID, err) }
	started, done, err := s.learnStoredLogins(ctx, r, to)
	if err != nil {
		return wrap(err)
	}
	if !done {
		return nil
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
	if _, err := s.trimFirstSeen(ctx, r.ID); err != nil {
		return wrap(err)
	}
	return nil
}

// trimFirstSeen drops up to one step of the pairs past the bound, those not
// used for longest first, and returns how many it dropped.
func (s *Store) trimFirstSeen(ctx context.Context, ruleID string) (int64, error) {
	res, err := s.db.ExecContext(ctx, `DELETE FROM alarm_first_seen WHERE rule_id = ?1 AND (principal, client_host) IN (
		SELECT principal, client_host FROM alarm_first_seen WHERE rule_id = ?1
		ORDER BY last_at DESC, first_at DESC LIMIT ?2 OFFSET ?3)`, ruleID, firstSeenBatch, maxFirstSeenPairs)
	if err != nil {
		return 0, err
	}
	return res.RowsAffected()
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

// learnStoredLogins takes steps of the activation for up to firstSeenBudget,
// pausing between them as long as they held the write lock so that ingest gets
// its turn. It returns when the learning period started and whether every
// stored login has been learnt.
func (s *Store) learnStoredLogins(ctx context.Context, r AlarmRule, now time.Time) (string, bool, error) {
	if _, err := s.db.ExecContext(ctx, `INSERT OR IGNORE INTO alarm_first_seen_state (rule_id, started_at, next_at)
		SELECT ?, ?, '' WHERE NOT EXISTS (SELECT 1 FROM alarm_first_seen_state WHERE rule_id = ?)`,
		r.ID, now.UTC().Format(timeLayout), r.ID); err != nil {
		return "", false, err
	}
	begun := time.Now()
	for {
		var started string
		var next sql.NullString
		if err := s.db.QueryRowContext(ctx, `SELECT started_at, next_at FROM alarm_first_seen_state WHERE rule_id = ?`,
			r.ID).Scan(&started, &next); err != nil {
			return "", false, err
		}
		if !next.Valid {
			return started, true, nil
		}
		step := time.Now()
		if err := s.learnStep(ctx, r, next.String, started); err != nil {
			return "", false, err
		}
		if time.Since(begun) >= firstSeenBudget {
			return started, false, nil
		}
		select {
		case <-ctx.Done():
			return "", false, ctx.Err()
		case <-time.After(time.Since(step)):
		}
	}
}

// learnStep learns the logins among the next firstSeenBatch stored events from
// at, up to end, in one transaction together with the new position. After the
// last events it trims to the bound, a step at a time, then records that the
// learning is done.
func (s *Store) learnStep(ctx context.Context, r AlarmRule, at, end string) error {
	// read outside the transaction: events are only added, and a late one
	// behind the position is caught by the check for an earlier login
	var boundary string
	err := s.db.QueryRowContext(ctx, `SELECT occurred_at FROM audit_events
		WHERE occurred_at >= ? AND occurred_at < ? ORDER BY occurred_at LIMIT 1 OFFSET ?`,
		at, end, firstSeenBatch).Scan(&boundary)
	last := errors.Is(err, sql.ErrNoRows)
	if err != nil && !last {
		return err
	}
	upper, next := "occurred_at < ?", boundary
	switch {
	case last:
		boundary, next = end, end
	case boundary == at:
		// more events at one instant than a step: take them all
		t, err := parseEventTime(at)
		if err != nil {
			return err
		}
		upper, next = "occurred_at <= ?", t.Add(time.Nanosecond).Format(timeLayout)
	}
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer func() { _ = tx.Rollback() }()
	// nothing is written for a rule deleted meanwhile
	res, err := tx.ExecContext(ctx, `UPDATE alarm_first_seen_state SET next_at = ? WHERE rule_id = ? AND next_at = ?`,
		next, r.ID, at)
	if err != nil {
		return err
	}
	if n, err := res.RowsAffected(); err != nil || n == 0 {
		return err
	}
	conds, args := firstLoginConds(r)
	conds = append(conds, "occurred_at >= ?", upper)
	args = append([]any{r.ID}, args...)
	args = append(args, at, boundary)
	// steps go forward in time, so a recorded pair keeps its first login
	if _, err := tx.ExecContext(ctx, `INSERT INTO alarm_first_seen
		(rule_id, principal, client_host, event_id, first_at, last_at, alert)
		SELECT ?, lower(principal), lower(client_host), id, MIN(occurred_at), MAX(occurred_at), 0
		FROM audit_events WHERE `+strings.Join(conds, " AND ")+` GROUP BY 2, 3
		ON CONFLICT (rule_id, principal, client_host) DO UPDATE SET last_at = max(last_at, excluded.last_at)`,
		args...); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return err
	}
	if !last {
		return nil
	}
	if n, err := s.trimFirstSeen(ctx, r.ID); err != nil || n >= int64(firstSeenBatch) {
		return err
	}
	_, err = s.db.ExecContext(ctx, `UPDATE alarm_first_seen_state SET next_at = NULL WHERE rule_id = ?`, r.ID)
	return err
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
