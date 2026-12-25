package store

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"
	"unicode/utf8"
)

const (
	healthChannelIDsKey     = "health.channel_ids"
	channelsMigratedKey     = "notify.channels_migrated"
	channelNameSuffixBudget = 12
)

// ErrChannelInUse is returned when deleting a channel that a rule or the
// health notification still uses (S3). The error is a *ChannelInUseError.
var ErrChannelInUse = errors.New("notification channel in use")

// ChannelUser is one user of a channel: Kind "rule" (ID and Name set) or
// "health" (the audit health notification).
type ChannelUser struct {
	Kind string
	ID   string
	Name string
}

// ChannelInUseError lists who uses the channel that could not be deleted.
type ChannelInUseError struct{ Users []ChannelUser }

func (e *ChannelInUseError) Error() string {
	return fmt.Sprintf("%v: used by %d consumers", ErrChannelInUse, len(e.Users))
}

// Is makes errors.Is(err, ErrChannelInUse) true.
func (e *ChannelInUseError) Is(target error) bool { return target == ErrChannelInUse }

// ChannelRef identifies a channel in rule responses.
type ChannelRef struct {
	ID   string
	Name string
	Type string
}

func dedupeStrings(in []string) []string {
	out := make([]string, 0, len(in))
	for _, v := range in {
		if !slices.Contains(out, v) {
			out = append(out, v)
		}
	}
	return out
}

func channelExists(ctx context.Context, q interface {
	QueryRowContext(context.Context, string, ...any) *sql.Row
}, id string) (bool, error) {
	var one int
	err := q.QueryRowContext(ctx, `SELECT 1 FROM notification_channels WHERE id = ?`, id).Scan(&one)
	if errors.Is(err, sql.ErrNoRows) {
		return false, nil
	}
	if err != nil {
		return false, fmt.Errorf("check notification channel %s: %w", id, err)
	}
	return true, nil
}

// SetRuleChannels replaces the channels of rule ruleID. Unknown channels fail
// with ErrChannelNotFound and an unknown rule with ErrAlarmNotFound, leaving
// the previous links in place.
func (s *Store) SetRuleChannels(ctx context.Context, ruleID string, channelIDs []string) error {
	ids := dedupeStrings(channelIDs)
	tx, err := s.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("set channels of rule %s: %w", ruleID, err)
	}
	defer func() { _ = tx.Rollback() }()
	var one int
	if err := tx.QueryRowContext(ctx, `SELECT 1 FROM alarm_rules WHERE id = ?`, ruleID).Scan(&one); err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return fmt.Errorf("set channels of rule %s: %w", ruleID, ErrAlarmNotFound)
		}
		return fmt.Errorf("set channels of rule %s: %w", ruleID, err)
	}
	for _, id := range ids {
		ok, err := channelExists(ctx, tx, id)
		if err != nil {
			return err
		}
		if !ok {
			return fmt.Errorf("set channels of rule %s: channel %s: %w", ruleID, id, ErrChannelNotFound)
		}
	}
	if _, err := tx.ExecContext(ctx, `DELETE FROM rule_channels WHERE rule_id = ?`, ruleID); err != nil {
		return fmt.Errorf("clear channels of rule %s: %w", ruleID, err)
	}
	for _, id := range ids {
		if _, err := tx.ExecContext(ctx, `INSERT INTO rule_channels (rule_id, channel_id) VALUES (?, ?)`, ruleID, id); err != nil {
			return fmt.Errorf("link rule %s to channel %s: %w", ruleID, id, err)
		}
	}
	if err := tx.Commit(); err != nil {
		return fmt.Errorf("set channels of rule %s: %w", ruleID, err)
	}
	return nil
}

// RuleChannelIDs returns the ids of the channels of rule ruleID ordered by channel name.
func (s *Store) RuleChannelIDs(ctx context.Context, ruleID string) ([]string, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT c.id FROM rule_channels rc
		JOIN notification_channels c ON c.id = rc.channel_id WHERE rc.rule_id = ? ORDER BY c.name, c.id`, ruleID)
	if err != nil {
		return nil, fmt.Errorf("list channels of rule %s: %w", ruleID, err)
	}
	defer rows.Close()
	var out []string
	for rows.Next() {
		var id string
		if err := rows.Scan(&id); err != nil {
			return nil, fmt.Errorf("scan channel of rule %s: %w", ruleID, err)
		}
		out = append(out, id)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate channels of rule %s: %w", ruleID, err)
	}
	return out, nil
}

// ListRuleChannelRefs returns the channels of every rule, by rule id, ordered by channel name.
func (s *Store) ListRuleChannelRefs(ctx context.Context) (map[string][]ChannelRef, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT rc.rule_id, c.id, c.name, c.type FROM rule_channels rc
		JOIN notification_channels c ON c.id = rc.channel_id ORDER BY c.name, c.id`)
	if err != nil {
		return nil, fmt.Errorf("list rule channels: %w", err)
	}
	defer rows.Close()
	out := map[string][]ChannelRef{}
	for rows.Next() {
		var rule string
		var ref ChannelRef
		if err := rows.Scan(&rule, &ref.ID, &ref.Name, &ref.Type); err != nil {
			return nil, fmt.Errorf("scan rule channel: %w", err)
		}
		out[rule] = append(out[rule], ref)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate rule channels: %w", err)
	}
	return out, nil
}

// LoadHealthChannelIDs returns the channels audit health changes are sent to.
func (s *Store) LoadHealthChannelIDs(ctx context.Context) ([]string, error) {
	var raw string
	err := s.db.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, healthChannelIDsKey).Scan(&raw)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, fmt.Errorf("read %s: %w", healthChannelIDsKey, err)
	}
	var ids []string
	if err := json.Unmarshal([]byte(raw), &ids); err != nil {
		return nil, fmt.Errorf("decode %s: %w", healthChannelIDsKey, err)
	}
	return ids, nil
}

// SaveHealthChannelIDs replaces the health notification channels. Unknown
// channels fail with ErrChannelNotFound and change nothing.
func (s *Store) SaveHealthChannelIDs(ctx context.Context, ids []string) error {
	ids = dedupeStrings(ids)
	for _, id := range ids {
		ok, err := channelExists(ctx, s.db, id)
		if err != nil {
			return err
		}
		if !ok {
			return fmt.Errorf("save health channels: channel %s: %w", id, ErrChannelNotFound)
		}
	}
	raw, err := json.Marshal(ids)
	if err != nil {
		return fmt.Errorf("encode health channels: %w", err)
	}
	if _, err := s.db.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, ?)
		ON CONFLICT (key) DO UPDATE SET value = excluded.value`, healthChannelIDsKey, string(raw)); err != nil {
		return fmt.Errorf("write %s: %w", healthChannelIDsKey, err)
	}
	return nil
}

// channelUsers lists the rules and the health notification that use channel id.
func (s *Store) channelUsers(ctx context.Context, id string) ([]ChannelUser, error) {
	rows, err := s.db.QueryContext(ctx, `SELECT r.id, r.name FROM rule_channels rc
		JOIN alarm_rules r ON r.id = rc.rule_id WHERE rc.channel_id = ? ORDER BY r.name, r.id`, id)
	if err != nil {
		return nil, fmt.Errorf("list users of notification channel %s: %w", id, err)
	}
	defer rows.Close()
	var users []ChannelUser
	for rows.Next() {
		u := ChannelUser{Kind: "rule"}
		if err := rows.Scan(&u.ID, &u.Name); err != nil {
			return nil, fmt.Errorf("scan user of notification channel %s: %w", id, err)
		}
		users = append(users, u)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate users of notification channel %s: %w", id, err)
	}
	healthIDs, err := s.LoadHealthChannelIDs(ctx)
	if err != nil {
		return nil, err
	}
	if slices.Contains(healthIDs, id) {
		users = append(users, ChannelUser{Kind: "health"})
	}
	rows, err = s.db.QueryContext(ctx, `SELECT id, name, channel_ids FROM report_schedules ORDER BY name, id`)
	if err != nil {
		return nil, fmt.Errorf("list report schedules using channel %s: %w", id, err)
	}
	defer rows.Close()
	for rows.Next() {
		var sid, sname string
		var raw []byte
		if err := rows.Scan(&sid, &sname, &raw); err != nil {
			return nil, fmt.Errorf("scan report schedule using channel %s: %w", id, err)
		}
		var ids []string
		if err := json.Unmarshal(raw, &ids); err != nil {
			return nil, fmt.Errorf("decode channel_ids of report schedule %s: %w", sid, err)
		}
		if slices.Contains(ids, id) {
			users = append(users, ChannelUser{Kind: "report_schedule", ID: sid, Name: sname})
		}
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("iterate report schedules using channel %s: %w", id, err)
	}
	return users, nil
}

var channelTypeLabels = map[string]string{
	ChannelEmail: "Email", ChannelWebhook: "Webhook", ChannelSlack: "Slack", ChannelTeams: "Teams",
}

// parseLegacyRecipients splits a comma-separated email list, trimming blanks
// and repeated addresses.
func parseLegacyRecipients(target string) []string {
	var out []string
	for _, raw := range strings.Split(target, ",") {
		if addr := strings.TrimSpace(raw); addr != "" {
			out = append(out, addr)
		}
	}
	return dedupeStrings(out)
}

func sameRecipients(a, b []string) bool {
	a, b = slices.Clone(a), slices.Clone(b)
	slices.Sort(a)
	slices.Sort(b)
	return slices.Equal(a, b)
}

// channelBaseName is the readable name of a channel made from a legacy
// target, e.g. "Slack – hooks.slack.com" or "Email – dba@x.com (+1)".
func channelBaseName(typ string, recipients []string, host string) string {
	label := channelTypeLabels[typ]
	var name string
	if typ == ChannelEmail {
		name = label + " – " + recipients[0]
		if len(recipients) > 1 {
			name += fmt.Sprintf(" (+%d)", len(recipients)-1)
		}
	} else {
		name = label + " – " + host
	}
	if utf8.RuneCountInString(name) > MaxChannelNameLen-channelNameSuffixBudget {
		name = string([]rune(name)[:MaxChannelNameLen-channelNameSuffixBudget])
	}
	return name
}

// EnsureNotificationChannel returns the channel for a (type, target) pair,
// creating it when none exists, and reports whether it was created. target is a
// comma-separated address list for email and a URL otherwise. It is the single
// dedupe rule of legacy targets: the one-time migration (S9), legacy rule
// writes and the legacy health setting all use it. An invalid target fails
// with ErrInvalidChannel and creates nothing.
func (s *Store) EnsureNotificationChannel(ctx context.Context, masterKey []byte, typ, target string, now time.Time) (NotificationChannel, bool, error) {
	needsURL, known := channelNeedsURL(typ)
	if !known {
		return NotificationChannel{}, false, fmt.Errorf("%w: type must be email, webhook, slack or teams", ErrInvalidChannel)
	}
	want := NotificationChannel{Type: typ}
	var host string
	if needsURL {
		want.URL = strings.TrimSpace(target)
		if want.URL == "" {
			return NotificationChannel{}, false, fmt.Errorf("%w: url is required for %s channels", ErrInvalidChannel, typ)
		}
		var err error
		if host, err = channelURLHost(want.URL); err != nil {
			return NotificationChannel{}, false, err
		}
	} else if want.Recipients = parseLegacyRecipients(target); len(want.Recipients) == 0 {
		return NotificationChannel{}, false, fmt.Errorf("%w: email channel needs at least one recipient", ErrInvalidChannel)
	}

	existing, err := s.ListNotificationChannels(ctx)
	if err != nil {
		return NotificationChannel{}, false, err
	}
	for _, c := range existing {
		if c.Type != typ {
			continue
		}
		if !needsURL {
			if sameRecipients(c.Recipients, want.Recipients) {
				return c, false, nil
			}
			continue
		}
		if c.URLHost != host {
			continue
		}
		opened, err := s.OpenNotificationChannel(ctx, masterKey, c.ID)
		if err != nil {
			return NotificationChannel{}, false, err
		}
		if opened.URL == want.URL {
			return c, false, nil
		}
	}

	base := channelBaseName(typ, want.Recipients, host)
	for n := 1; n <= 1000; n++ {
		want.Name = base
		if n > 1 {
			want.Name = fmt.Sprintf("%s (%d)", base, n)
		}
		ch, err := s.CreateNotificationChannel(ctx, masterKey, want, now)
		if errors.Is(err, ErrChannelNameTaken) {
			continue
		}
		if err != nil {
			return NotificationChannel{}, false, err
		}
		return ch, true, nil
	}
	return NotificationChannel{}, false, fmt.Errorf("%w: no free name for %q", ErrChannelNameTaken, base)
}

// NotificationMigration reports what MigrateNotificationTargets did.
type NotificationMigration struct {
	// Ran is false when the migration had already been done.
	Ran             bool
	ChannelsCreated int
	RulesLinked     int
	// Skipped lists the rules whose legacy target was invalid and got no channel.
	Skipped []string
	// HealthChannelID is the channel the legacy health setting became, if any.
	HealthChannelID string
	// HealthSkipped is true when the legacy health target was invalid.
	HealthSkipped bool
}

// MigrateNotificationTargets turns the legacy free-text notification targets
// into channels, once (S9): every distinct (type, target) of the alarm rules
// (log and empty targets excluded) becomes one channel linked to its rules, and
// the health notify setting becomes the health.channel_ids setting. URLs are
// sealed with masterKey, which is why this runs in Go at startup. The legacy
// columns and settings are left untouched and no longer read for delivery. The
// done marker is written last, and every step is idempotent, so a run that
// failed midway is simply repeated.
func (s *Store) MigrateNotificationTargets(ctx context.Context, masterKey []byte, now time.Time) (NotificationMigration, error) {
	var done string
	err := s.db.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, channelsMigratedKey).Scan(&done)
	if err == nil {
		return NotificationMigration{}, nil
	}
	if !errors.Is(err, sql.ErrNoRows) {
		return NotificationMigration{}, fmt.Errorf("read %s: %w", channelsMigratedKey, err)
	}
	res := NotificationMigration{Ran: true}

	type legacyRule struct{ id, channel, target string }
	rows, err := s.db.QueryContext(ctx, `SELECT id, notify_channel, notify_target FROM alarm_rules
		WHERE notify_channel IN ('email', 'webhook', 'slack') AND TRIM(notify_target) <> '' ORDER BY created_at, id`)
	if err != nil {
		return res, fmt.Errorf("list legacy notification targets: %w", err)
	}
	var legacy []legacyRule
	for rows.Next() {
		var r legacyRule
		if err := rows.Scan(&r.id, &r.channel, &r.target); err != nil {
			_ = rows.Close()
			return res, fmt.Errorf("scan legacy notification target: %w", err)
		}
		legacy = append(legacy, r)
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return res, fmt.Errorf("iterate legacy notification targets: %w", err)
	}
	_ = rows.Close()

	for _, r := range legacy {
		ch, created, err := s.EnsureNotificationChannel(ctx, masterKey, r.channel, r.target, now)
		if errors.Is(err, ErrInvalidChannel) {
			res.Skipped = append(res.Skipped, r.id)
			continue
		}
		if err != nil {
			return res, fmt.Errorf("migrate target of rule %s: %w", r.id, err)
		}
		if created {
			res.ChannelsCreated++
		}
		if _, err := s.db.ExecContext(ctx, `INSERT INTO rule_channels (rule_id, channel_id) VALUES (?, ?)
			ON CONFLICT (rule_id, channel_id) DO NOTHING`, r.id, ch.ID); err != nil {
			return res, fmt.Errorf("link rule %s to channel %s: %w", r.id, ch.ID, err)
		}
		res.RulesLinked++
	}

	var haveHealth string
	err = s.db.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, healthChannelIDsKey).Scan(&haveHealth)
	switch {
	case err == nil: // already configured with channels: keep them
	case !errors.Is(err, sql.ErrNoRows):
		return res, fmt.Errorf("read %s: %w", healthChannelIDsKey, err)
	default:
		cfg, err := s.LoadHealthNotify(ctx)
		if err != nil {
			return res, err
		}
		if cfg.Channel != "none" && strings.TrimSpace(cfg.Target) != "" {
			ch, created, err := s.EnsureNotificationChannel(ctx, masterKey, cfg.Channel, cfg.Target, now)
			switch {
			case errors.Is(err, ErrInvalidChannel):
				res.HealthSkipped = true
			case err != nil:
				return res, fmt.Errorf("migrate health notification target: %w", err)
			default:
				if created {
					res.ChannelsCreated++
				}
				if err := s.SaveHealthChannelIDs(ctx, []string{ch.ID}); err != nil {
					return res, err
				}
				res.HealthChannelID = ch.ID
			}
		}
	}

	if _, err := s.db.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, '1')
		ON CONFLICT (key) DO UPDATE SET value = excluded.value`, channelsMigratedKey); err != nil {
		return res, fmt.Errorf("write %s: %w", channelsMigratedKey, err)
	}
	return res, nil
}

const legacyTargetsClearedKey = "notify.legacy_targets_cleared"

// LegacyTargetsCleanup reports what ClearLegacyNotificationTargets did.
type LegacyTargetsCleanup struct {
	// Ran is false when the channels migration is not done yet or the cleanup
	// had already been done.
	Ran          bool
	RulesCleared int
	// Kept lists the rules whose URL target is not represented by a linked channel.
	Kept          []string
	HealthCleared bool
	// HealthKept is true when a URL health target is not covered by the health channels.
	HealthKept bool
}

// ClearLegacyNotificationTargets removes, once, the plaintext URL targets the
// channels migration left behind: the alarm_rules.notify_target of webhook,
// Slack and Teams rules whose URL is held by a channel linked to the rule, and
// the health.notify_target setting when health.channel_ids covers it. Email
// targets stay. A URL no linked channel represents is kept and reported by rule
// id. It does nothing before notify.channels_migrated is set; the done marker
// is written last and every step is idempotent, so an interrupted run repeats.
func (s *Store) ClearLegacyNotificationTargets(ctx context.Context, masterKey []byte) (LegacyTargetsCleanup, error) {
	var res LegacyTargetsCleanup
	for _, key := range []string{channelsMigratedKey, legacyTargetsClearedKey} {
		var v string
		err := s.db.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, key).Scan(&v)
		if errors.Is(err, sql.ErrNoRows) {
			if key == channelsMigratedKey {
				return res, nil
			}
			continue
		}
		if err != nil {
			return res, fmt.Errorf("read %s: %w", key, err)
		}
		if key == legacyTargetsClearedKey {
			return res, nil
		}
	}
	res.Ran = true

	// urlOf opens the URL of a channel once, and only for URL channel types.
	type chKey struct{ typ, url string }
	opened := map[string]chKey{}
	urlOf := func(c NotificationChannel) (chKey, error) {
		if k, ok := opened[c.ID]; ok {
			return k, nil
		}
		o, err := s.OpenNotificationChannel(ctx, masterKey, c.ID)
		if err != nil {
			return chKey{}, err
		}
		k := chKey{o.Type, o.URL}
		opened[c.ID] = k
		return k, nil
	}
	channels, err := s.ListNotificationChannels(ctx)
	if err != nil {
		return res, err
	}
	byID := map[string]NotificationChannel{}
	for _, c := range channels {
		byID[c.ID] = c
	}

	type legacyRule struct{ id, channel, target string }
	rows, err := s.db.QueryContext(ctx, `SELECT id, notify_channel, notify_target FROM alarm_rules
		WHERE notify_channel IN ('webhook', 'slack', 'teams') AND TRIM(notify_target) <> '' ORDER BY created_at, id`)
	if err != nil {
		return res, fmt.Errorf("list legacy notification targets: %w", err)
	}
	var legacy []legacyRule
	for rows.Next() {
		var r legacyRule
		if err := rows.Scan(&r.id, &r.channel, &r.target); err != nil {
			_ = rows.Close()
			return res, fmt.Errorf("scan legacy notification target: %w", err)
		}
		legacy = append(legacy, r)
	}
	if err := rows.Err(); err != nil {
		_ = rows.Close()
		return res, fmt.Errorf("iterate legacy notification targets: %w", err)
	}
	_ = rows.Close()

	for _, r := range legacy {
		ids, err := s.RuleChannelIDs(ctx, r.id)
		if err != nil {
			return res, err
		}
		covered := false
		for _, id := range ids {
			c, ok := byID[id]
			if !ok || c.Type != r.channel {
				continue
			}
			k, err := urlOf(c)
			if err != nil {
				return res, err
			}
			if k.url == strings.TrimSpace(r.target) {
				covered = true
				break
			}
		}
		if !covered {
			res.Kept = append(res.Kept, r.id)
			continue
		}
		if _, err := s.db.ExecContext(ctx, `UPDATE alarm_rules SET notify_target = '' WHERE id = ?`, r.id); err != nil {
			return res, fmt.Errorf("clear legacy target of rule %s: %w", r.id, err)
		}
		res.RulesCleared++
	}

	cfg, err := s.LoadHealthNotify(ctx)
	if err != nil {
		return res, err
	}
	if _, isURL := channelNeedsURL(cfg.Channel); isURL && strings.TrimSpace(cfg.Target) != "" {
		var raw string
		err := s.db.QueryRowContext(ctx, `SELECT value FROM settings WHERE key = ?`, healthChannelIDsKey).Scan(&raw)
		if err != nil && !errors.Is(err, sql.ErrNoRows) {
			return res, fmt.Errorf("read %s: %w", healthChannelIDsKey, err)
		}
		covered := false
		if err == nil {
			ids, err := s.LoadHealthChannelIDs(ctx)
			if err != nil {
				return res, err
			}
			for _, id := range ids {
				c, ok := byID[id]
				if !ok || c.Type != cfg.Channel {
					continue
				}
				k, err := urlOf(c)
				if err != nil {
					return res, err
				}
				if k.url == strings.TrimSpace(cfg.Target) {
					covered = true
					break
				}
			}
		}
		if covered {
			if _, err := s.db.ExecContext(ctx, `DELETE FROM settings WHERE key = ?`, healthNotifyTargetKey); err != nil {
				return res, fmt.Errorf("delete %s: %w", healthNotifyTargetKey, err)
			}
			res.HealthCleared = true
		} else {
			res.HealthKept = true
		}
	}

	if _, err := s.db.ExecContext(ctx, `INSERT INTO settings (key, value) VALUES (?, '1')
		ON CONFLICT (key) DO UPDATE SET value = excluded.value`, legacyTargetsClearedKey); err != nil {
		return res, fmt.Errorf("write %s: %w", legacyTargetsClearedKey, err)
	}
	return res, nil
}
