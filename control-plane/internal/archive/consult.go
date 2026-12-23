package archive

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

const (
	// ConsultDirName is the folder under the data directory that holds the
	// temporary consult databases, never the main database.
	ConsultDirName = "archive-consult"
	// DefaultMaxSessions bounds the concurrent consult sessions.
	DefaultMaxSessions = 3
	// DefaultMaxRows bounds the events one consult session may load, which
	// bounds the size of its temporary database.
	DefaultMaxRows = 1_000_000
	// DefaultIdleTimeout is how long a session survives without being used.
	DefaultIdleTimeout = 30 * time.Minute

	consultFilePrefix = "consult-"
	loadBatch         = 1000
)

var (
	// ErrSessionNotFound reports an unknown, deleted or expired session.
	ErrSessionNotFound = errors.New("archive consult session not found or expired")
	// ErrTooManySessions reports that the concurrent session limit is reached.
	ErrTooManySessions = errors.New("too many archive consult sessions")
	// ErrTooLarge reports a selection with more events than the limit.
	ErrTooLarge = errors.New("archive selection is too large")
)

// VerifyError is returned when an archive file set fails verification; nothing
// is loaded in that case.
type VerifyError struct {
	Day     string
	Segment int
	Err     error
}

func (e *VerifyError) Error() string {
	return fmt.Sprintf("archive file %s failed verification: %v", unitLabel(e.Day, e.Segment), e.Err)
}

func (e *VerifyError) Unwrap() error { return e.Err }

func unitLabel(day string, segment int) string {
	if segment == 0 {
		return day
	}
	return fmt.Sprintf("%s.late-%d", day, segment)
}

// Source is one archive day file (Segment 0) or late segment to load.
type Source struct {
	Dest    string
	Day     string
	Segment int
	// WantSHA256, when set, must equal the verified manifest hash (the hash the
	// database recorded when the file was exported).
	WantSHA256 string
}

// CreateParams describes a consult session: the verified sources to load.
type CreateParams struct {
	From, To string
	Units    []Source
	Pub      ed25519.PublicKey
}

// UnitInfo is one loaded file.
type UnitInfo struct {
	Day     string
	Segment int
	Rows    int64
}

// SessionInfo describes a created session.
type SessionInfo struct {
	ID        string
	From, To  string
	Rows      int64
	Units     []UnitInfo
	CreatedAt time.Time
	ExpiresAt time.Time
}

// ManagerOptions tunes a Manager; zero values use the defaults.
type ManagerOptions struct {
	MaxSessions int
	MaxRows     int64
	IdleTimeout time.Duration
	Now         func() time.Time
}

// Manager owns the temporary consult databases: bounded in number and size,
// expired after an idle period, and removed on Delete, expiry and startup.
type Manager struct {
	dir string
	opt ManagerOptions

	mu       sync.Mutex
	sessions map[string]*session
	reserved int // creations in flight, counted against MaxSessions
}

type session struct {
	info     SessionInfo
	st       *store.Store
	path     string
	lastUsed time.Time
	use      sync.RWMutex // read-held while a query runs; write-held to close
}

// NewManager prepares dir as the consult folder and removes any consult
// database a previous run left behind.
func NewManager(dir string, opt ManagerOptions) (*Manager, error) {
	if opt.MaxSessions <= 0 {
		opt.MaxSessions = DefaultMaxSessions
	}
	if opt.MaxRows <= 0 {
		opt.MaxRows = DefaultMaxRows
	}
	if opt.IdleTimeout <= 0 {
		opt.IdleTimeout = DefaultIdleTimeout
	}
	if opt.Now == nil {
		opt.Now = time.Now
	}
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return nil, fmt.Errorf("create consult folder: %w", err)
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return nil, fmt.Errorf("read consult folder: %w", err)
	}
	for _, en := range entries {
		if strings.HasPrefix(en.Name(), consultFilePrefix) {
			if err := os.RemoveAll(filepath.Join(dir, en.Name())); err != nil {
				return nil, fmt.Errorf("remove stale consult file %s: %w", en.Name(), err)
			}
		}
	}
	return &Manager{dir: dir, opt: opt, sessions: map[string]*session{}}, nil
}

// Create verifies every source (signature, key id, hash, row count), then
// loads their events into a new temporary database. Nothing is loaded and no
// session is created when any file fails: the error is a *VerifyError,
// ErrTooLarge or ErrTooManySessions.
func (m *Manager) Create(ctx context.Context, p CreateParams) (SessionInfo, error) {
	expired, err := m.reserve()
	closeAll(expired)
	if err != nil {
		return SessionInfo{}, err
	}
	info, sess, err := m.load(ctx, p)
	m.mu.Lock()
	m.reserved--
	if err == nil {
		m.sessions[info.ID] = sess
	}
	m.mu.Unlock()
	if err != nil {
		return SessionInfo{}, err
	}
	return info, nil
}

func (m *Manager) reserve() ([]*session, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	expired := m.expireLocked()
	if len(m.sessions)+m.reserved >= m.opt.MaxSessions {
		return expired, fmt.Errorf("%w (at most %d at once): delete one first", ErrTooManySessions, m.opt.MaxSessions)
	}
	m.reserved++
	return expired, nil
}

func (m *Manager) load(ctx context.Context, p CreateParams) (SessionInfo, *session, error) {
	var total int64
	manifests := make([]Manifest, len(p.Units))
	for i, u := range p.Units {
		man, err := VerifySegment(u.Dest, u.Day, u.Segment, p.Pub)
		if err == nil && u.WantSHA256 != "" && man.SHA256 != u.WantSHA256 {
			err = fmt.Errorf("sha256 %s differs from the recorded %s", man.SHA256, u.WantSHA256)
		}
		if err != nil {
			return SessionInfo{}, nil, &VerifyError{Day: u.Day, Segment: u.Segment, Err: err}
		}
		manifests[i] = man
		total += man.RowCount
	}
	if total > m.opt.MaxRows {
		return SessionInfo{}, nil, fmt.Errorf("%w: %d events, the limit is %d; choose fewer days", ErrTooLarge, total, m.opt.MaxRows)
	}
	var rnd [16]byte
	if _, err := rand.Read(rnd[:]); err != nil {
		return SessionInfo{}, nil, fmt.Errorf("session id: %w", err)
	}
	id := hex.EncodeToString(rnd[:])
	path := filepath.Join(m.dir, consultFilePrefix+id+".db")
	st, err := store.OpenConsult(path)
	if err != nil {
		removeDBFiles(path)
		return SessionInfo{}, nil, fmt.Errorf("create consult database: %w", err)
	}
	fail := func(err error) (SessionInfo, *session, error) {
		_ = st.Close()
		removeDBFiles(path)
		return SessionInfo{}, nil, err
	}
	units := make([]UnitInfo, len(p.Units))
	for i, u := range p.Units {
		n, err := loadUnit(ctx, st, u)
		if err != nil {
			return fail(fmt.Errorf("load %s: %w", unitLabel(u.Day, u.Segment), err))
		}
		if n != manifests[i].RowCount {
			return fail(&VerifyError{Day: u.Day, Segment: u.Segment, Err: fmt.Errorf("loaded %d events, manifest says %d", n, manifests[i].RowCount)})
		}
		units[i] = UnitInfo{Day: u.Day, Segment: u.Segment, Rows: n}
	}
	now := m.opt.Now()
	info := SessionInfo{ID: id, From: p.From, To: p.To, Rows: total, Units: units, CreatedAt: now, ExpiresAt: now.Add(m.opt.IdleTimeout)}
	return info, &session{info: info, st: st, path: path, lastUsed: now}, nil
}

func loadUnit(ctx context.Context, st *store.Store, u Source) (int64, error) {
	var n int64
	batch := make([]store.Event, 0, loadBatch)
	flush := func() error {
		if len(batch) == 0 {
			return nil
		}
		if err := ctx.Err(); err != nil {
			return err
		}
		accepted, _, _, err := st.InsertBatch(ctx, batch)
		if err != nil {
			return err
		}
		if accepted != len(batch) {
			return fmt.Errorf("%d of %d events were duplicates or rejected", len(batch)-accepted, len(batch))
		}
		n += int64(accepted)
		batch = batch[:0]
		return nil
	}
	err := ReadEvents(u.Dest, u.Day, u.Segment, func(e store.Event) error {
		batch = append(batch, e)
		if len(batch) == loadBatch {
			return flush()
		}
		return nil
	})
	if err == nil {
		err = flush()
	}
	return n, err
}

// Use runs fn with the session's database and counts it as activity, which
// resets the idle timer. fn must not retain the store.
func (m *Manager) Use(id string, fn func(*store.Store) error) error {
	m.mu.Lock()
	expired := m.expireLocked()
	s, ok := m.sessions[id]
	if ok {
		s.lastUsed = m.opt.Now()
		s.use.RLock()
	}
	m.mu.Unlock()
	closeAll(expired)
	if !ok {
		return ErrSessionNotFound
	}
	defer s.use.RUnlock()
	return fn(s.st)
}

// Delete drops the session and its temporary database.
func (m *Manager) Delete(id string) error {
	m.mu.Lock()
	expired := m.expireLocked()
	s, ok := m.sessions[id]
	delete(m.sessions, id)
	m.mu.Unlock()
	closeAll(expired)
	if !ok {
		return ErrSessionNotFound
	}
	closeAll([]*session{s})
	return nil
}

// Sweep drops the sessions that have been idle longer than the timeout.
func (m *Manager) Sweep() {
	m.mu.Lock()
	expired := m.expireLocked()
	m.mu.Unlock()
	closeAll(expired)
}

// Run sweeps expired sessions every interval until ctx is done, then drops
// every session so no temporary database outlives the service.
func (m *Manager) Run(ctx context.Context, interval time.Duration) {
	t := time.NewTicker(interval)
	defer t.Stop()
	for {
		select {
		case <-ctx.Done():
			m.CloseAll()
			return
		case <-t.C:
			m.Sweep()
		}
	}
}

// CloseAll drops every session (shutdown and tests).
func (m *Manager) CloseAll() {
	m.mu.Lock()
	all := make([]*session, 0, len(m.sessions))
	for id, s := range m.sessions {
		all = append(all, s)
		delete(m.sessions, id)
	}
	m.mu.Unlock()
	closeAll(all)
}

// expireLocked removes the sessions idle for longer than the timeout from the
// map and returns them to be closed by the caller after unlocking.
func (m *Manager) expireLocked() []*session {
	now := m.opt.Now()
	var out []*session
	for id, s := range m.sessions {
		if !now.Before(s.lastUsed.Add(m.opt.IdleTimeout)) {
			out = append(out, s)
			delete(m.sessions, id)
		}
	}
	return out
}

func closeAll(list []*session) {
	for _, s := range list {
		s.use.Lock()
		_ = s.st.Close()
		removeDBFiles(s.path)
		s.use.Unlock()
	}
}

func removeDBFiles(path string) {
	for _, suffix := range []string{"", "-wal", "-shm"} {
		_ = os.Remove(path + suffix)
	}
}
