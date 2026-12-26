package store

import (
	"encoding/hex"
	"strings"
	"testing"
	"time"
)

func skBaseEvent() Event {
	return Event{
		ID: "e1", OccurredAt: time.Date(2026, 2, 1, 10, 0, 0, 123000000, time.UTC),
		ReceivedAt: time.Date(2026, 2, 1, 10, 5, 0, 0, time.UTC), InstanceID: "i1",
		Engine: "sql_server", Category: "dml", Action: "SELECT", Principal: "alice",
		Success: true, Severity: "info", SessionID: "s1", SequenceNo: 5,
		Raw: "{}",
	}
}

func skStr(v string) *string { return &v }

func TestEventSourceKeyPositionAndFallback(t *testing.T) {
	fileHex := hex.EncodeToString([]byte("audit_01.sqlaudit"))
	uniHex := hex.EncodeToString([]byte("C:\\Audit\\ñandú.sqlaudit"))
	tests := []struct {
		name       string
		raw        string
		wantExact  string
		wantPrefix string
	}{
		{
			name:      "numeric position",
			raw:       `{"file_name":"audit_01.sqlaudit","audit_file_offset":100,"sequence_number":7}`,
			wantExact: "p:" + fileHex + ":100:7",
		},
		{
			name:      "string position normalized",
			raw:       `{"file_name":"audit_01.sqlaudit","audit_file_offset":"000100","sequence_number":"007"}`,
			wantExact: "p:" + fileHex + ":100:7",
		},
		{
			name:      "unicode file name",
			raw:       `{"file_name":"C:\\Audit\\ñandú.sqlaudit","audit_file_offset":0,"sequence_number":0}`,
			wantExact: "p:" + uniHex + ":0:0",
		},
		{name: "empty file name", raw: `{"file_name":"","audit_file_offset":1,"sequence_number":2}`, wantPrefix: "c:"},
		{name: "null file name", raw: `{"file_name":null,"audit_file_offset":1,"sequence_number":2}`, wantPrefix: "c:"},
		{name: "numeric file name", raw: `{"file_name":5,"audit_file_offset":1,"sequence_number":2}`, wantPrefix: "c:"},
		{name: "missing offset", raw: `{"file_name":"f","sequence_number":2}`, wantPrefix: "c:"},
		{name: "non numeric offset", raw: `{"file_name":"f","audit_file_offset":"abc","sequence_number":2}`, wantPrefix: "c:"},
		{name: "padded offset string", raw: `{"file_name":"f","audit_file_offset":" 1","sequence_number":2}`, wantPrefix: "c:"},
		{name: "negative offset", raw: `{"file_name":"f","audit_file_offset":-1,"sequence_number":2}`, wantPrefix: "c:"},
		{name: "19 digit offset", raw: `{"file_name":"f","audit_file_offset":1000000000000000000,"sequence_number":2}`, wantPrefix: "c:"},
		{name: "decimal offset", raw: `{"file_name":"f","audit_file_offset":1.5,"sequence_number":2}`, wantPrefix: "c:"},
		{name: "invalid json", raw: `not json`, wantPrefix: "c:"},
		{name: "json array", raw: `["file_name"]`, wantPrefix: "c:"},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			e := skBaseEvent()
			e.Raw = tc.raw
			got := eventSourceKey(e)
			if tc.wantExact != "" && got != tc.wantExact {
				t.Fatalf("source key = %q, want %q", got, tc.wantExact)
			}
			if tc.wantPrefix != "" && !strings.HasPrefix(got, tc.wantPrefix) {
				t.Fatalf("source key = %q, want prefix %q", got, tc.wantPrefix)
			}
		})
	}
}

func TestEventSourceKeyContentEncoding(t *testing.T) {
	e := skBaseEvent()
	e.DatabaseName, e.ClientHost, e.ObjectName = nil, nil, nil
	e.ApplicationName, e.Statement = nil, nil
	e.Success = false
	tok := func(v string) string { return "x" + hex.EncodeToString([]byte(v)) }
	want := "c:" + tok("2026-02-01T10:00:00.123000000Z") + "|" + tok("i1") + "|n|" +
		tok("sql_server") + "|" + tok("dml") + "|" + tok("SELECT") + "|" + tok("alice") + "|n|n|0|" +
		tok("info") + "|" + tok("s1") + "|n|n"
	if got := eventSourceKey(e); got != want {
		t.Fatalf("content key = %q, want %q", got, want)
	}
}

func TestEventSourceKeyContentFields(t *testing.T) {
	base := skBaseEvent()
	base.DatabaseName = skStr("db1")
	base.ClientHost = skStr("10.0.0.1")
	base.ObjectName = skStr("dbo.t")
	base.ApplicationName = skStr("SSMS")
	base.Statement = skStr("SELECT 1")
	base.Raw = "{}"
	baseKey := eventSourceKey(base)
	if !strings.HasPrefix(baseKey, "c:") {
		t.Fatalf("base key = %q, want content key", baseKey)
	}

	t.Run("identity and receipt fields do not change content key", func(t *testing.T) {
		other := base
		other.ID = "e2"
		other.SequenceNo = 99
		other.ReceivedAt = base.ReceivedAt.Add(time.Hour)
		other.Raw = "not json"
		if got := eventSourceKey(other); got != baseKey {
			t.Fatalf("identity fields changed key: %q vs %q", got, baseKey)
		}
	})
	t.Run("each stored content column changes key", func(t *testing.T) {
		cases := []struct {
			name   string
			mutate func(*Event)
		}{
			{"occurred_at", func(e *Event) { e.OccurredAt = e.OccurredAt.Add(time.Nanosecond) }},
			{"instance_id", func(e *Event) { e.InstanceID = "i2" }},
			{"database_name", func(e *Event) { e.DatabaseName = skStr("db2") }},
			{"engine", func(e *Event) { e.Engine = "postgres" }},
			{"category", func(e *Event) { e.Category = "login" }},
			{"action", func(e *Event) { e.Action = "UPDATE" }},
			{"principal", func(e *Event) { e.Principal = "bob" }},
			{"client_host", func(e *Event) { e.ClientHost = skStr("10.0.0.2") }},
			{"object_name", func(e *Event) { e.ObjectName = skStr("dbo.u") }},
			{"success", func(e *Event) { e.Success = false }},
			{"severity", func(e *Event) { e.Severity = "high" }},
			{"session_id", func(e *Event) { e.SessionID = "s2" }},
			{"application_name", func(e *Event) { e.ApplicationName = skStr("sqlcmd") }},
			{"statement", func(e *Event) { e.Statement = skStr("SELECT 2") }},
		}
		for _, tc := range cases {
			t.Run(tc.name, func(t *testing.T) {
				changed := base
				tc.mutate(&changed)
				if got := eventSourceKey(changed); got == baseKey {
					t.Fatalf("changing %s did not change source key %q", tc.name, baseKey)
				}
			})
		}
	})
	t.Run("nullable columns distinguish null from empty string", func(t *testing.T) {
		cases := []struct {
			name string
			set  func(*Event, *string)
		}{
			{"database_name", func(e *Event, v *string) { e.DatabaseName = v }},
			{"client_host", func(e *Event, v *string) { e.ClientHost = v }},
			{"object_name", func(e *Event, v *string) { e.ObjectName = v }},
			{"application_name", func(e *Event, v *string) { e.ApplicationName = v }},
			{"statement", func(e *Event, v *string) { e.Statement = v }},
		}
		for _, tc := range cases {
			t.Run(tc.name, func(t *testing.T) {
				nullEv, emptyEv := base, base
				tc.set(&nullEv, nil)
				tc.set(&emptyEv, skStr(""))
				if eventSourceKey(nullEv) == eventSourceKey(emptyEv) {
					t.Fatalf("%s null and empty share key", tc.name)
				}
			})
		}
	})
}
