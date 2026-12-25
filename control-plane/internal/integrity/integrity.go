// Package integrity computes the tamper-evident SHA-256 chain over stored
// audit events and verifies seals for closed UTC hours.
package integrity

import (
	"context"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"hash"
	"sync"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

// ZeroHashHex is the prev_hash of the first seal of an instance (32 zero bytes).
const ZeroHashHex = "0000000000000000000000000000000000000000000000000000000000000000"

// sealMu serializes sealing end-to-end across the background job and manual API
// requests so concurrent ranges never compute prev_hash from the same latest seal.
var sealMu sync.Mutex

const canonicalTimeLayout = "2006-01-02T15:04:05.000000000Z"

// Store is the persistence the seal functions need; *store.Store satisfies it.
type Store interface {
	ListIntegrityInstances(ctx context.Context) ([]string, error)
	LatestIntegritySeal(ctx context.Context, instanceID string) (*store.IntegritySeal, error)
	MissingIntegrityHours(ctx context.Context, instanceID string, from, to time.Time, limit int) ([]time.Time, error)
	EventsForPeriod(ctx context.Context, instanceID string, start, end time.Time) ([]store.Event, error)
	InsertIntegritySeal(ctx context.Context, seal store.IntegritySeal) (bool, error)
	ListIntegritySeals(ctx context.Context, instanceID string, from, to *time.Time) ([]store.IntegritySeal, error)
}

// Mismatch is one sealed hour whose recomputed content does not match its seal.
type Mismatch struct {
	PeriodStart time.Time
	PeriodEnd   time.Time
	Reason      string
}

// VerifyResult is the outcome of verifying an instance's seals in a range.
type VerifyResult struct {
	Valid      bool
	Checked    int
	Mismatches []Mismatch
}

func writeString(h hash.Hash, s string) {
	var n [8]byte
	binary.BigEndian.PutUint64(n[:], uint64(len(s)))
	_, _ = h.Write(n[:])
	_, _ = h.Write([]byte(s))
}

// EventHash returns the canonical SHA-256 of one stored event over the fields
// id, sequence_no, received_at, occurred_at, instance, database (nullable),
// category, action, principal, success and raw. Each field is length-prefixed
// (or fixed-width for numbers/booleans) so no concatenation is ambiguous.
func EventHash(e store.Event) [sha256.Size]byte {
	h := sha256.New()
	writeString(h, e.ID)
	var seq [8]byte
	binary.BigEndian.PutUint64(seq[:], e.SequenceNo)
	_, _ = h.Write(seq[:])
	writeString(h, e.ReceivedAt.UTC().Format(canonicalTimeLayout))
	writeString(h, e.OccurredAt.UTC().Format(canonicalTimeLayout))
	writeString(h, e.InstanceID)
	if e.DatabaseName == nil {
		_, _ = h.Write([]byte{0})
	} else {
		_, _ = h.Write([]byte{1})
		writeString(h, *e.DatabaseName)
	}
	writeString(h, e.Category)
	writeString(h, e.Action)
	writeString(h, e.Principal)
	if e.Success {
		_, _ = h.Write([]byte{1})
	} else {
		_, _ = h.Write([]byte{0})
	}
	writeString(h, e.Raw)
	var out [sha256.Size]byte
	copy(out[:], h.Sum(nil))
	return out
}

// PeriodHash returns SHA-256(prev_hash bytes || concatenated event hashes of
// events in the given order). prevHash must be 32 bytes.
func PeriodHash(events []store.Event, prevHash []byte) ([sha256.Size]byte, error) {
	var out [sha256.Size]byte
	if len(prevHash) != sha256.Size {
		return out, fmt.Errorf("previous hash must be %d bytes, got %d", sha256.Size, len(prevHash))
	}
	h := sha256.New()
	_, _ = h.Write(prevHash)
	for _, e := range events {
		eh := EventHash(e)
		_, _ = h.Write(eh[:])
	}
	copy(out[:], h.Sum(nil))
	return out, nil
}

func prevHashBytes(hexHash string) ([]byte, error) {
	b, err := hex.DecodeString(hexHash)
	if err != nil {
		return nil, fmt.Errorf("invalid previous hash: %w", err)
	}
	if len(b) != sha256.Size {
		return nil, fmt.Errorf("previous hash must be %d bytes, got %d", sha256.Size, len(b))
	}
	return b, nil
}

// SealRange seals missing closed UTC hours with stored events in [from, to).
// A zero from starts after the latest existing seal (or from the beginning);
// to defaults to the current hour start. Now's current open hour and future
// hours are never sealed. limit > 0 bounds how many hours are sealed in this
// call (the next run continues with the rest). It returns the number created.
func SealRange(ctx context.Context, st Store, instanceID string, from, to, now time.Time, limit int) (int, error) {
	sealMu.Lock()
	defer sealMu.Unlock()
	if instanceID == "" {
		return 0, errors.New("instance_id is required")
	}
	currentHour := now.UTC().Truncate(time.Hour)
	if to.IsZero() {
		to = currentHour
	}
	to = to.UTC()
	if !to.Equal(to.Truncate(time.Hour)) {
		return 0, errors.New("to must be an exact UTC hour")
	}
	if to.After(currentHour) {
		return 0, errors.New("cannot seal the current or a future open hour")
	}
	if !from.IsZero() {
		from = from.UTC()
		if !from.Equal(from.Truncate(time.Hour)) {
			return 0, errors.New("from must be an exact UTC hour")
		}
		if !from.Before(to) {
			return 0, errors.New("from must be before to")
		}
	}
	latest, err := st.LatestIntegritySeal(ctx, instanceID)
	if err != nil {
		return 0, err
	}
	lower := from
	if latest != nil {
		after := latest.PeriodEnd.UTC()
		if lower.IsZero() || after.After(lower) {
			lower = after
		}
	}
	if !lower.IsZero() && !lower.Before(to) {
		return 0, nil
	}
	hours, err := st.MissingIntegrityHours(ctx, instanceID, lower, to, limit)
	if err != nil {
		return 0, err
	}
	created := 0
	for _, hour := range hours {
		hour = hour.UTC().Truncate(time.Hour)
		if !hour.Before(currentHour) {
			break
		}
		end := hour.Add(time.Hour)
		events, err := st.EventsForPeriod(ctx, instanceID, hour, end)
		if err != nil {
			return created, err
		}
		if len(events) == 0 {
			continue
		}
		prev, err := st.LatestIntegritySeal(ctx, instanceID)
		if err != nil {
			return created, err
		}
		prevHex := ZeroHashHex
		prevBytes := make([]byte, sha256.Size)
		if prev != nil {
			prevHex = prev.Hash
			if prevBytes, err = prevHashBytes(prev.Hash); err != nil {
				return created, fmt.Errorf("seal instance %s hour %s: %w", instanceID, hour.Format(time.RFC3339), err)
			}
		}
		sum, err := PeriodHash(events, prevBytes)
		if err != nil {
			return created, err
		}
		seal := store.IntegritySeal{
			InstanceID:  instanceID,
			PeriodStart: hour,
			PeriodEnd:   end,
			EventCount:  int64(len(events)),
			PrevHash:    prevHex,
			Hash:        hex.EncodeToString(sum[:]),
			CreatedAt:   now.UTC(),
		}
		inserted, err := st.InsertIntegritySeal(ctx, seal)
		if err != nil {
			return created, err
		}
		if inserted {
			created++
		}
	}
	return created, nil
}

// SealMissing seals missing completed UTC hours for every instance with stored
// events, sealing at most perInstanceLimit hours per instance (<= 0: no limit).
func SealMissing(ctx context.Context, st Store, now time.Time, perInstanceLimit int) (int, error) {
	ids, err := st.ListIntegrityInstances(ctx)
	if err != nil {
		return 0, err
	}
	currentHour := now.UTC().Truncate(time.Hour)
	var errs []error
	total := 0
	for _, id := range ids {
		n, err := SealRange(ctx, st, id, time.Time{}, currentHour, now, perInstanceLimit)
		if err != nil {
			errs = append(errs, fmt.Errorf("seal instance %s: %w", id, err))
			continue
		}
		total += n
	}
	return total, errors.Join(errs...)
}

// Verify recomputes every seal of the instance in [from, to) (nil bounds mean
// all) from the currently stored events and compares count, hash and chain
// continuity. It detects events changed, removed or added after sealing.
func Verify(ctx context.Context, st Store, instanceID string, from, to *time.Time) (VerifyResult, error) {
	if instanceID == "" {
		return VerifyResult{}, errors.New("instance_id is required")
	}
	seals, err := st.ListIntegritySeals(ctx, instanceID, nil, nil)
	if err != nil {
		return VerifyResult{}, err
	}
	res := VerifyResult{Valid: true, Mismatches: []Mismatch{}}
	hasPrev := false
	prevHash := ZeroHashHex
	for _, seal := range seals {
		if to != nil && !seal.PeriodStart.Before(*to) {
			break
		}
		if from != nil && seal.PeriodStart.Before(*from) {
			hasPrev = true
			prevHash = seal.Hash
			continue
		}
		res.Checked++
		reason := ""
		prevBytes, derr := prevHashBytes(seal.PrevHash)
		if derr != nil {
			reason = "prev_hash_mismatch"
		} else {
			events, err := st.EventsForPeriod(ctx, instanceID, seal.PeriodStart, seal.PeriodEnd)
			if err != nil {
				return VerifyResult{}, err
			}
			sum, err := PeriodHash(events, prevBytes)
			if err != nil {
				return VerifyResult{}, err
			}
			switch {
			case int64(len(events)) != seal.EventCount:
				reason = "event_count_mismatch"
			case hex.EncodeToString(sum[:]) != seal.Hash:
				reason = "hash_mismatch"
			case (!hasPrev && seal.PrevHash != ZeroHashHex) || (hasPrev && seal.PrevHash != prevHash):
				reason = "prev_hash_mismatch"
			}
		}
		if reason != "" {
			res.Valid = false
			res.Mismatches = append(res.Mismatches, Mismatch{
				PeriodStart: seal.PeriodStart, PeriodEnd: seal.PeriodEnd, Reason: reason,
			})
		}
		hasPrev = true
		prevHash = seal.Hash
	}
	return res, nil
}
