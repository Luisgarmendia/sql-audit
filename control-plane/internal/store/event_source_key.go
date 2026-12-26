package store

import (
	"encoding/hex"
	"encoding/json"
	"strconv"
	"strings"
)

// maxSourceKeyPositionDigits bounds raw position numbers so the canonical
// decimal form is identical in Go and in SQLite's 64-bit integer cast. A raw
// position with a longer number falls back to the content key.
const maxSourceKeyPositionDigits = 18

// eventSourceKey returns the canonical identity of an audit event source:
// the position key from raw when it carries usable SQL Server audit file
// coordinates, otherwise the content key from the stable stored columns. The
// SQL backfill in migration 0046 uses the same encoding.
func eventSourceKey(e Event) string {
	if key, ok := rawPositionSourceKey(e.Raw); ok {
		return key
	}
	return contentSourceKey(e)
}

func rawPositionSourceKey(raw string) (string, bool) {
	var fields map[string]json.RawMessage
	if err := json.Unmarshal([]byte(raw), &fields); err != nil || fields == nil {
		return "", false
	}
	fileRaw, ok := fields["file_name"]
	if !ok {
		return "", false
	}
	var fileName string
	if err := json.Unmarshal(fileRaw, &fileName); err != nil || fileName == "" {
		return "", false
	}
	offsetRaw, ok := fields["audit_file_offset"]
	if !ok {
		return "", false
	}
	offset, ok := canonicalPositionNumber(offsetRaw)
	if !ok {
		return "", false
	}
	seqRaw, ok := fields["sequence_number"]
	if !ok {
		return "", false
	}
	seq, ok := canonicalPositionNumber(seqRaw)
	if !ok {
		return "", false
	}
	return "p:" + hex.EncodeToString([]byte(fileName)) + ":" + offset + ":" + seq, true
}

func canonicalPositionNumber(raw json.RawMessage) (string, bool) {
	s := strings.TrimSpace(string(raw))
	if s == "" {
		return "", false
	}
	if s[0] == '"' {
		var decoded string
		if err := json.Unmarshal(raw, &decoded); err != nil {
			return "", false
		}
		s = decoded
	}
	if len(s) == 0 || len(s) > maxSourceKeyPositionDigits {
		return "", false
	}
	for i := 0; i < len(s); i++ {
		if s[i] < '0' || s[i] > '9' {
			return "", false
		}
	}
	n, err := strconv.ParseUint(s, 10, 64)
	if err != nil {
		return "", false
	}
	return strconv.FormatUint(n, 10), true
}

func contentSourceKey(e Event) string {
	var b strings.Builder
	b.WriteString("c:")
	writeSourceText(&b, e.OccurredAt.UTC().Format(timeLayout))
	b.WriteByte('|')
	writeSourceText(&b, e.InstanceID)
	b.WriteByte('|')
	writeSourceNullable(&b, e.DatabaseName)
	b.WriteByte('|')
	writeSourceText(&b, e.Engine)
	b.WriteByte('|')
	writeSourceText(&b, e.Category)
	b.WriteByte('|')
	writeSourceText(&b, e.Action)
	b.WriteByte('|')
	writeSourceText(&b, e.Principal)
	b.WriteByte('|')
	writeSourceNullable(&b, e.ClientHost)
	b.WriteByte('|')
	writeSourceNullable(&b, e.ObjectName)
	b.WriteByte('|')
	if e.Success {
		b.WriteByte('1')
	} else {
		b.WriteByte('0')
	}
	b.WriteByte('|')
	writeSourceText(&b, e.Severity)
	b.WriteByte('|')
	writeSourceText(&b, e.SessionID)
	b.WriteByte('|')
	writeSourceNullable(&b, e.ApplicationName)
	b.WriteByte('|')
	writeSourceNullable(&b, e.Statement)
	return b.String()
}

func writeSourceText(b *strings.Builder, v string) {
	b.WriteByte('x')
	b.WriteString(hex.EncodeToString([]byte(v)))
}

func writeSourceNullable(b *strings.Builder, v *string) {
	if v == nil {
		b.WriteByte('n')
		return
	}
	writeSourceText(b, *v)
}
