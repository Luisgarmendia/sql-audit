package archive

import (
	"bufio"
	"bytes"
	"compress/gzip"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/store"
)

const eventTimeLayout = "2006-01-02T15:04:05.000000000Z"

// record is one archived event. Field order here is the canonical order of the
// JSON lines; do not reorder (it would change the bytes of future archives).
type record struct {
	ID              string  `json:"id"`
	OccurredAt      string  `json:"occurred_at"`
	ReceivedAt      string  `json:"received_at"`
	InstanceID      string  `json:"instance_id"`
	DatabaseName    *string `json:"database_name"`
	Engine          string  `json:"engine"`
	Category        string  `json:"category"`
	Action          string  `json:"action"`
	Principal       string  `json:"principal"`
	ClientHost      *string `json:"client_host"`
	ObjectName      *string `json:"object_name"`
	Success         bool    `json:"success"`
	Severity        string  `json:"severity"`
	SessionID       string  `json:"session_id"`
	SequenceNo      uint64  `json:"sequence_no"`
	Raw             string  `json:"raw"`
	ApplicationName *string `json:"application_name"`
	Statement       *string `json:"statement"`
}

func toRecord(e store.Event) record {
	return record{
		ID: e.ID, OccurredAt: e.OccurredAt.UTC().Format(eventTimeLayout), ReceivedAt: e.ReceivedAt.UTC().Format(eventTimeLayout),
		InstanceID: e.InstanceID, DatabaseName: e.DatabaseName, Engine: e.Engine, Category: e.Category, Action: e.Action,
		Principal: e.Principal, ClientHost: e.ClientHost, ObjectName: e.ObjectName, Success: e.Success, Severity: e.Severity,
		SessionID: e.SessionID, SequenceNo: e.SequenceNo, Raw: e.Raw, ApplicationName: e.ApplicationName, Statement: e.Statement,
	}
}

// Manifest describes one archived day. Its exact JSON bytes are what the
// detached signature covers.
type Manifest struct {
	Day             string `json:"day"`
	RowCount        int64  `json:"row_count"`
	FirstEventID    string `json:"first_event_id"`
	LastEventID     string `json:"last_event_id"`
	SHA256          string `json:"sha256"`
	CreatedAt       string `json:"created_at"`
	ControldVersion string `json:"controld_version"`
	KeyID           string `json:"key_id"`
	// Segment is 0 for the day file and n for the supplemental
	// <day>.late-<n> file holding events that arrived after the day was archived.
	Segment int `json:"segment,omitempty"`
}

// DayParams describes one day export.
type DayParams struct {
	Dest    string // archive root folder
	Day     string // UTC day, YYYY-MM-DD
	Segment int    // 0 = the day file, n > 0 = late segment n
	Key     *Key
	Version string // controld version
	Now     time.Time
	// Stream calls emit for each event of the day, in order, one at a time.
	Stream func(ctx context.Context, emit func(store.Event) error) error
	// AfterWrite, when set, runs after the temporary .gz is written and before
	// it is verified (a seam for failure-injection tests).
	AfterWrite func(gzTmpPath string) error
}

// DayResult is the outcome of a verified export.
type DayResult struct {
	Manifest Manifest
	Path     string // final .jsonl.gz path
	Bytes    int64  // size of the .jsonl.gz
}

// Paths returns the final file paths of a day (segment 0) or of its late
// segment n under dest.
func Paths(dest, day string, segment int) (gz, manifest, sig string) {
	dir := filepath.Join(dest, day[:4])
	base := day
	if segment > 0 {
		base = fmt.Sprintf("%s.late-%d", day, segment)
	}
	return filepath.Join(dir, base+".jsonl.gz"), filepath.Join(dir, base+".manifest.json"), filepath.Join(dir, base+".manifest.sig")
}

// DestOf returns the archive root of a final .jsonl.gz path.
func DestOf(gzPath string) string { return filepath.Dir(filepath.Dir(gzPath)) }

// ReadIDs calls fn with the id of every event in a day (or late segment) file,
// streaming the gzip so memory stays bounded. Callers verify the file first.
func ReadIDs(dest, day string, segment int, fn func(id string) error) error {
	gzPath, _, _ := Paths(dest, day, segment)
	f, err := os.Open(gzPath)
	if err != nil {
		return err
	}
	defer f.Close()
	zr, err := gzip.NewReader(f)
	if err != nil {
		return fmt.Errorf("open gzip: %w", err)
	}
	dec := json.NewDecoder(zr)
	for {
		var rec struct {
			ID string `json:"id"`
		}
		if err := dec.Decode(&rec); err == io.EOF {
			return nil
		} else if err != nil {
			return fmt.Errorf("read archived event: %w", err)
		}
		if err := fn(rec.ID); err != nil {
			return err
		}
	}
}

func validDay(day string) error {
	if _, err := time.Parse("2006-01-02", day); err != nil || len(day) != 10 {
		return fmt.Errorf("day %q must be YYYY-MM-DD", day)
	}
	return nil
}

// WriteDay exports one day to <Dest>/<YYYY>/<day>.jsonl.gz plus its signed
// manifest. Everything is written to temporary names, verified (re-read hash
// and row count), and renamed into place with the signature last; the final
// files are verified once more. On any error no final file of this call is
// left behind. A previous partial run is overwritten, never trusted.
func WriteDay(ctx context.Context, p DayParams) (DayResult, error) {
	if err := validDay(p.Day); err != nil {
		return DayResult{}, err
	}
	if p.Key == nil || p.Stream == nil {
		return DayResult{}, errors.New("archive day: signing key and stream are required")
	}
	gzPath, manPath, sigPath := Paths(p.Dest, p.Day, p.Segment)
	if err := os.MkdirAll(filepath.Dir(gzPath), 0o700); err != nil {
		return DayResult{}, fmt.Errorf("create archive folder: %w", err)
	}
	gzTmp, manTmp, sigTmp := gzPath+".tmp", manPath+".tmp", sigPath+".tmp"
	renaming := false
	defer func() {
		_ = os.Remove(gzTmp)
		_ = os.Remove(manTmp)
		_ = os.Remove(sigTmp)
	}()
	fail := func(err error) (DayResult, error) {
		if renaming {
			_ = os.Remove(sigPath)
			_ = os.Remove(manPath)
			_ = os.Remove(gzPath)
		}
		return DayResult{}, err
	}

	m, size, err := writeGzip(ctx, gzTmp, p)
	if err != nil {
		return fail(err)
	}
	if p.AfterWrite != nil {
		if err := p.AfterWrite(gzTmp); err != nil {
			return fail(fmt.Errorf("after write: %w", err))
		}
	}
	if err := checkGzip(gzTmp, m); err != nil {
		return fail(fmt.Errorf("verify written archive: %w", err))
	}
	manBytes, err := json.MarshalIndent(m, "", "  ")
	if err != nil {
		return fail(fmt.Errorf("encode manifest: %w", err))
	}
	manBytes = append(manBytes, '\n')
	if err := writeSynced(manTmp, manBytes); err != nil {
		return fail(err)
	}
	if err := writeSynced(sigTmp, p.Key.Sign(manBytes)); err != nil {
		return fail(err)
	}
	renaming = true
	for _, mv := range [][2]string{{gzTmp, gzPath}, {manTmp, manPath}, {sigTmp, sigPath}} {
		if err := os.Rename(mv[0], mv[1]); err != nil {
			return fail(fmt.Errorf("move %s into place: %w", filepath.Base(mv[1]), err))
		}
	}
	if _, err := VerifySegment(p.Dest, p.Day, p.Segment, p.Key.Public()); err != nil {
		return fail(fmt.Errorf("verify final archive: %w", err))
	}
	return DayResult{Manifest: m, Path: gzPath, Bytes: size}, nil
}

func writeGzip(ctx context.Context, path string, p DayParams) (Manifest, int64, error) {
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_TRUNC, 0o600)
	if err != nil {
		return Manifest{}, 0, fmt.Errorf("create %s: %w", filepath.Base(path), err)
	}
	if err := f.Chmod(0o600); err != nil {
		_ = f.Close()
		return Manifest{}, 0, fmt.Errorf("chmod %s: %w", filepath.Base(path), err)
	}
	h := sha256.New()
	cw := &countWriter{}
	zw := gzip.NewWriter(io.MultiWriter(f, h, cw))
	bw := bufio.NewWriter(zw)
	enc := json.NewEncoder(bw)
	enc.SetEscapeHTML(false)
	m := Manifest{Day: p.Day, Segment: p.Segment, CreatedAt: p.Now.UTC().Format(time.RFC3339), ControldVersion: p.Version, KeyID: p.Key.ID}
	emit := func(e store.Event) error {
		if err := enc.Encode(toRecord(e)); err != nil {
			return fmt.Errorf("encode event %s: %w", e.ID, err)
		}
		if m.RowCount == 0 {
			m.FirstEventID = e.ID
		}
		m.LastEventID = e.ID
		m.RowCount++
		return nil
	}
	if err := p.Stream(ctx, emit); err != nil {
		_ = f.Close()
		return Manifest{}, 0, fmt.Errorf("read events of %s: %w", p.Day, err)
	}
	for _, step := range []func() error{bw.Flush, zw.Close, f.Sync, f.Close} {
		if err := step(); err != nil {
			_ = f.Close()
			return Manifest{}, 0, fmt.Errorf("write %s: %w", filepath.Base(path), err)
		}
	}
	if m.RowCount == 0 {
		return Manifest{}, 0, fmt.Errorf("day %s has no events to archive", p.Day)
	}
	m.SHA256 = hex.EncodeToString(h.Sum(nil))
	return m, cw.n, nil
}

type countWriter struct{ n int64 }

func (c *countWriter) Write(b []byte) (int, error) { c.n += int64(len(b)); return len(b), nil }

// checkGzip re-reads the file: its SHA-256 and decompressed line count must
// match the manifest. Memory use is constant.
func checkGzip(path string, m Manifest) error {
	f, err := os.Open(path)
	if err != nil {
		return err
	}
	defer f.Close()
	h := sha256.New()
	if _, err := io.Copy(h, f); err != nil {
		return fmt.Errorf("hash archive: %w", err)
	}
	if got := hex.EncodeToString(h.Sum(nil)); got != m.SHA256 {
		return fmt.Errorf("sha256 is %s, manifest says %s", got, m.SHA256)
	}
	if _, err := f.Seek(0, io.SeekStart); err != nil {
		return err
	}
	zr, err := gzip.NewReader(f)
	if err != nil {
		return fmt.Errorf("open gzip: %w", err)
	}
	var lines lineCounter
	if _, err := io.Copy(&lines, zr); err != nil {
		return fmt.Errorf("read gzip: %w", err)
	}
	if lines.n != m.RowCount {
		return fmt.Errorf("archive holds %d rows, manifest says %d", lines.n, m.RowCount)
	}
	return nil
}

type lineCounter struct{ n int64 }

func (l *lineCounter) Write(b []byte) (int, error) {
	l.n += int64(bytes.Count(b, []byte{'\n'}))
	return len(b), nil
}

// VerifyDay checks a day under dest: the manifest signature against pub, the
// key id, the SHA-256 of the .jsonl.gz and its row count. It returns the
// verified manifest.
func VerifyDay(dest, day string, pub ed25519.PublicKey) (Manifest, error) {
	return VerifySegment(dest, day, 0, pub)
}

// VerifySegment is VerifyDay for the day file (segment 0) or late segment n.
func VerifySegment(dest, day string, segment int, pub ed25519.PublicKey) (Manifest, error) {
	if err := validDay(day); err != nil {
		return Manifest{}, err
	}
	gzPath, manPath, sigPath := Paths(dest, day, segment)
	return verifyFiles(gzPath, manPath, sigPath, day, segment, pub)
}

// VerifyManifestFile verifies the file set next to a manifest at manPath
// (<base>.manifest.json, <base>.manifest.sig and <base>.jsonl.gz) the way
// VerifySegment does. The day and segment are taken from the file name, so a
// set renamed to another day does not verify. It needs no database and is what
// an external auditor runs.
func VerifyManifestFile(manPath string, pub ed25519.PublicKey) (Manifest, error) {
	name := filepath.Base(manPath)
	base, ok := strings.CutSuffix(name, ".manifest.json")
	if !ok {
		return Manifest{}, fmt.Errorf("%s is not a manifest file name (<day>.manifest.json)", name)
	}
	day, segment, err := parseUnitName(base)
	if err != nil {
		return Manifest{}, err
	}
	prefix := filepath.Join(filepath.Dir(manPath), base)
	return verifyFiles(prefix+".jsonl.gz", manPath, prefix+".manifest.sig", day, segment, pub)
}

// parseUnitName splits "<day>" or "<day>.late-<n>" into day and segment.
func parseUnitName(base string) (string, int, error) {
	day, rest, late := strings.Cut(base, ".")
	if err := validDay(day); err != nil {
		return "", 0, fmt.Errorf("file name %q does not start with a YYYY-MM-DD day", base)
	}
	if !late {
		return day, 0, nil
	}
	n, err := strconv.Atoi(strings.TrimPrefix(rest, "late-"))
	if !strings.HasPrefix(rest, "late-") || err != nil || n < 1 || strconv.Itoa(n) != strings.TrimPrefix(rest, "late-") {
		return "", 0, fmt.Errorf("file name %q is neither <day> nor <day>.late-<n>", base)
	}
	return day, n, nil
}

func verifyFiles(gzPath, manPath, sigPath, day string, segment int, pub ed25519.PublicKey) (Manifest, error) {
	manBytes, err := os.ReadFile(manPath)
	if err != nil {
		return Manifest{}, fmt.Errorf("read manifest: %w", err)
	}
	sig, err := os.ReadFile(sigPath)
	if err != nil {
		return Manifest{}, fmt.Errorf("read signature: %w", err)
	}
	if !ed25519.Verify(pub, manBytes, sig) {
		return Manifest{}, errors.New("manifest signature is invalid")
	}
	var m Manifest
	if err := json.Unmarshal(manBytes, &m); err != nil {
		return Manifest{}, fmt.Errorf("parse manifest: %w", err)
	}
	if m.Day != day {
		return Manifest{}, fmt.Errorf("manifest is for day %q, not %q", m.Day, day)
	}
	if m.Segment != segment {
		return Manifest{}, fmt.Errorf("manifest is for segment %d, not %d", m.Segment, segment)
	}
	if m.KeyID != KeyID(pub) {
		return Manifest{}, fmt.Errorf("manifest key id %q does not match the verification key", m.KeyID)
	}
	if err := checkGzip(gzPath, m); err != nil {
		return Manifest{}, err
	}
	return m, nil
}

func writeSynced(path string, data []byte) error {
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_TRUNC, 0o600)
	if err != nil {
		return fmt.Errorf("create %s: %w", filepath.Base(path), err)
	}
	if err := f.Chmod(0o600); err != nil {
		_ = f.Close()
		return fmt.Errorf("chmod %s: %w", filepath.Base(path), err)
	}
	if _, err := f.Write(data); err != nil {
		_ = f.Close()
		return fmt.Errorf("write %s: %w", filepath.Base(path), err)
	}
	if err := f.Sync(); err != nil {
		_ = f.Close()
		return fmt.Errorf("sync %s: %w", filepath.Base(path), err)
	}
	return f.Close()
}

// ProbeTimeout bounds ProbeDir; an unreachable share can otherwise hang.
const ProbeTimeout = 20 * time.Second

// ProbeDir checks that dir is an existing absolute folder the process can
// write to, read back from and delete from, leaving nothing behind.
func ProbeDir(ctx context.Context, dir string) error {
	if dir == "" {
		return errors.New("destination folder is empty")
	}
	if !filepath.IsAbs(dir) {
		return errors.New("destination must be an absolute path (a local folder or a UNC share such as \\\\server\\share\\folder)")
	}
	ctx, cancel := context.WithTimeout(ctx, ProbeTimeout)
	defer cancel()
	done := make(chan error, 1)
	go func() { done <- probeDir(dir) }()
	select {
	case err := <-done:
		return err
	case <-ctx.Done():
		return fmt.Errorf("destination %s did not answer in time: %w", dir, ctx.Err())
	}
}

func probeDir(dir string) error {
	info, err := os.Stat(dir)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return fmt.Errorf("destination folder %s does not exist or is not reachable", dir)
		}
		return fmt.Errorf("cannot access destination folder %s: %w", dir, err)
	}
	if !info.IsDir() {
		return fmt.Errorf("destination %s is not a folder", dir)
	}
	var rnd [6]byte
	if _, err := rand.Read(rnd[:]); err != nil {
		return fmt.Errorf("probe: %w", err)
	}
	name := filepath.Join(dir, ".sqlaudit-probe-"+hex.EncodeToString(rnd[:]))
	want := []byte("sqlaudit archive probe " + hex.EncodeToString(rnd[:]))
	if err := os.WriteFile(name, want, 0o600); err != nil {
		return fmt.Errorf("the service account cannot write to %s: %w", dir, err)
	}
	got, err := os.ReadFile(name)
	if err != nil {
		_ = os.Remove(name)
		return fmt.Errorf("the service account cannot read back from %s: %w", dir, err)
	}
	if err := os.Remove(name); err != nil {
		return fmt.Errorf("the service account cannot delete files in %s: %w", dir, err)
	}
	if !bytes.Equal(got, want) {
		return fmt.Errorf("probe file in %s read back different content", dir)
	}
	return nil
}
