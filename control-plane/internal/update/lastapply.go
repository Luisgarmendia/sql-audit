package update

import (
	"io"
	"os"
	"path/filepath"
	"strings"
	"time"
	"unicode/utf8"
)

// SetupLogName is the host installer log under <data dir>\logs.
const SetupLogName = "platform-setup.log"

const (
	// tailBytes bounds how much of the append-only log is read: the last
	// result is always near the end.
	tailBytes = 256 * 1024
	// maxReasonLen bounds the failure reason, in runes.
	maxReasonLen = 300
	// setupTimeLayout is the installer's local-time line prefix.
	setupTimeLayout = "2006-01-02 15:04:05"

	resultOK     = "ok"
	resultFailed = "failed"
)

// LastApply is the last result recorded by the host installer.
type LastApply struct {
	Result string `json:"result"`
	At     string `json:"at"`
	Error  string `json:"error,omitempty"`
}

// ReadLastApply parses <dataDir>\logs\platform-setup.log and returns the last
// installer result, or nil when the log is missing, unreadable or holds no
// result line (for example one written by an older installer). Timestamps in
// the log are local time in loc (nil means time.Local).
func ReadLastApply(dataDir string, loc *time.Location) *LastApply {
	if dataDir == "" {
		return nil
	}
	if loc == nil {
		loc = time.Local
	}
	text, ok := readTail(filepath.Join(dataDir, "logs", SetupLogName))
	if !ok {
		return nil
	}
	lines := strings.Split(text, "\n")
	for i := len(lines) - 1; i >= 0; i-- {
		stamp, _, msg, ok := splitSetupLine(lines[i])
		if !ok {
			continue
		}
		var result string
		switch msg {
		case "result: success":
			result = resultOK
		case "result: failed":
			result = resultFailed
		default:
			continue
		}
		at, err := time.ParseInLocation(setupTimeLayout, stamp, loc)
		if err != nil {
			return nil
		}
		last := &LastApply{Result: result, At: at.UTC().Format(time.RFC3339)}
		if result == resultFailed {
			last.Error = failureReason(lines[:i])
		}
		return last
	}
	return nil
}

// failureReason is the nearest [FAIL] line before the result line, back to the
// previous result line.
func failureReason(before []string) string {
	for i := len(before) - 1; i >= 0; i-- {
		_, prefix, msg, ok := splitSetupLine(before[i])
		if !ok {
			continue
		}
		if strings.HasPrefix(msg, "result: ") {
			break
		}
		if prefix == "FAIL" {
			return truncateRunes(msg, maxReasonLen)
		}
	}
	return "installer failed"
}

// splitSetupLine splits `YYYY-MM-DD HH:MM:SS [PREFIX] message`.
func splitSetupLine(line string) (stamp, prefix, msg string, ok bool) {
	line = strings.TrimSpace(line)
	if len(line) < len(setupTimeLayout)+4 || line[len(setupTimeLayout)] != ' ' || line[len(setupTimeLayout)+1] != '[' {
		return "", "", "", false
	}
	stamp = line[:len(setupTimeLayout)]
	rest := line[len(setupTimeLayout)+2:]
	end := strings.IndexByte(rest, ']')
	if end < 0 {
		return "", "", "", false
	}
	return stamp, rest[:end], strings.TrimSpace(rest[end+1:]), true
}

func truncateRunes(s string, n int) string {
	if utf8.RuneCountInString(s) <= n {
		return s
	}
	r := []rune(s)
	return string(r[:n-1]) + "…"
}

func readTail(path string) (string, bool) {
	f, err := os.Open(path)
	if err != nil {
		return "", false
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil || info.IsDir() {
		return "", false
	}
	if info.Size() > tailBytes {
		if _, err := f.Seek(info.Size()-tailBytes, io.SeekStart); err != nil {
			return "", false
		}
	}
	b, err := io.ReadAll(f)
	if err != nil {
		return "", false
	}
	return string(b), true
}
