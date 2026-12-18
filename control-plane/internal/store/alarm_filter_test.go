package store

import (
	"context"
	"encoding/json"
	"reflect"
	"strings"
	"testing"
	"time"
)

func decodeAlarmFilter(t *testing.T, raw string) (AlarmFilter, error) {
	t.Helper()
	var f AlarmFilter
	err := json.Unmarshal([]byte(raw), &f)
	return f, err
}

func TestAlarmFilterValidationMatrix(t *testing.T) {
	ctx := context.Background()
	now := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	valid := []string{
		`{"object":"Clientes"}`,
		`{"application":"AppUno"}`,
		`{"principal":"alice"}`,
		`{"client_host":"HostA"}`,
		`{"statement":"SELECT 1"}`,
		`{"statement":{"contains":"DROP"}}`,
		`{"object":{"eq":"Clientes"}}`,
		`{"object":{"contains":"Clientes"}}`,
		`{"object":{"prefix":"Cli"}}`,
		`{"object":{"ne":"Pedidos"}}`,
		`{"object":{"in":["Clientes","Pedidos"]}}`,
		`{"object":{"in":["v1","v2","v3","v4","v5","v6","v7","v8","v9","v10","v11","v12","v13","v14","v15","v16","v17","v18","v19","v20"]}}`,
		`{"object":{"suffix":"ntes"}}`,
		`{"object":{"not_contains":"Ped"}}`,
		`{"object":{"not_prefix":"Ped"}}`,
		`{"object":{"not_suffix":"idos"}}`,
		`{"object":{"not_in":["Pedidos","Otros"]}}`,
		`{"object":{"not_in":["v1","v2","v3","v4","v5","v6","v7","v8","v9","v10","v11","v12","v13","v14","v15","v16","v17","v18","v19","v20"]}}`,
		`{"object":[{"contains":"Cli"}]}`,
		`{"statement":[{"contains":"DELETE"},{"not_contains":"WHERE"}]}`,
		`{"object":[{"eq":"a"},{"contains":"b"},{"prefix":"c"},{"suffix":"d"},{"ne":"e"},{"in":["f"]},{"not_contains":"g"},{"not_in":["h"]}]}`,
		`{"action":{"contains":"LOGIN"}}`,
		`{"category":{"eq":"login"}}`,
		`{"database":{"prefix":"Sales"}}`,
		`{"instance":{"in":["i1","i2"]}}`,
		`{"success":true}`,
		`{"category":"login","action":"LOGIN_FAILED","success":false,"instance":"i1","database":"db1"}`,
	}
	for _, raw := range valid {
		t.Run("valid "+raw, func(t *testing.T) {
			s := openAlarmStore(t)
			f, err := decodeAlarmFilter(t, raw)
			if err != nil {
				t.Fatalf("decode %s: %v", raw, err)
			}
			if _, err := s.CreateRule(ctx, AlarmRule{Name: "r", Filter: f, GroupBy: []string{"principal"},
				Threshold: 1, WindowSeconds: 60, NotifyChannel: "log"}, now); err != nil {
				t.Fatalf("create with %s: %v", raw, err)
			}
			rules, err := s.ListRules(ctx)
			if err != nil || len(rules) != 1 {
				t.Fatalf("rules = %+v, %v", rules, err)
			}
			got, err := json.Marshal(rules[0].Filter)
			if err != nil {
				t.Fatal(err)
			}
			var want, have any
			if err := json.Unmarshal([]byte(raw), &want); err != nil {
				t.Fatal(err)
			}
			if err := json.Unmarshal(got, &have); err != nil {
				t.Fatalf("stored filter %s: %v", got, err)
			}
			if !reflect.DeepEqual(want, have) {
				t.Fatalf("stored filter = %s, want %s", got, raw)
			}
		})
	}

	invalid := []struct {
		name, raw, key string
	}{
		{"unknown key", `{"bogus":"x"}`, "bogus"},
		{"unknown operator", `{"object":{"matches":"x"}}`, "object"},
		{"text number", `{"object":1}`, "object"},
		{"text array", `{"object":["a"]}`, "object"},
		{"text null", `{"object":null}`, "object"},
		{"statement number", `{"statement":1}`, "statement"},
		{"statement empty in", `{"statement":{"in":[]}}`, "statement"},
		{"success string", `{"success":"yes"}`, "success"},
		{"success number", `{"success":1}`, "success"},
		{"success null", `{"success":null}`, "success"},
		{"empty in", `{"object":{"in":[]}}`, "object"},
		{"in with empty value", `{"object":{"in":["a",""]}}`, "object"},
		{"in too many values", `{"object":{"in":["a","b","c","d","e","f","g","h","i","j","k","l","m","n","o","p","q","r","s","t","u"]}}`, "object"},
		{"two operators", `{"object":{"eq":"a","ne":"b"}}`, "object"},
		{"operator wrong type", `{"object":{"eq":1}}`, "object"},
		{"operator null", `{"object":{"eq":null}}`, "object"},
		{"in null", `{"object":{"in":null}}`, "object"},
		{"in not array", `{"object":{"in":"a"}}`, "object"},
		{"in element not string", `{"object":{"in":[1]}}`, "object"},
		{"legacy action number", `{"action":1}`, "action"},
		{"legacy category operator wrong type", `{"category":{"eq":true}}`, "category"},
		{"empty conditions array", `{"object":[]}`, "object"},
		{"too many conditions", `{"object":[{"eq":"a"},{"contains":"a"},{"prefix":"a"},{"suffix":"a"},{"ne":"a"},{"in":["a"]},{"not_contains":"a"},{"not_prefix":"a"},{"not_suffix":"a"}]}`, "object"},
		{"repeated operator", `{"object":[{"contains":"a"},{"contains":"b"}]}`, "object"},
		{"repeated in operator", `{"object":[{"in":["a"]},{"in":["b"]}]}`, "object"},
		{"condition is string", `{"object":["a"]}`, "object"},
		{"condition is number", `{"object":[1]}`, "object"},
		{"condition is null", `{"object":[null]}`, "object"},
		{"condition unknown operator", `{"object":[{"matches":"x"}]}`, "object"},
		{"condition two operators", `{"object":[{"eq":"a","ne":"b"}]}`, "object"},
		{"condition empty operator", `{"object":[{}]}`, "object"},
		{"not_in empty", `{"object":{"not_in":[]}}`, "object"},
		{"not_in with empty value", `{"object":{"not_in":["a",""]}}`, "object"},
		{"not_in too many values", `{"object":{"not_in":["a","b","c","d","e","f","g","h","i","j","k","l","m","n","o","p","q","r","s","t","u"]}}`, "object"},
		{"not_in not array", `{"object":{"not_in":"a"}}`, "object"},
		{"not_in null", `{"object":{"not_in":null}}`, "object"},
		{"suffix wrong type", `{"object":{"suffix":1}}`, "object"},
		{"not_contains wrong type", `{"object":{"not_contains":true}}`, "object"},
		{"not_prefix null", `{"object":{"not_prefix":null}}`, "object"},
		{"not_suffix array", `{"object":{"not_suffix":["a"]}}`, "object"},
	}
	for _, tc := range invalid {
		t.Run("invalid "+tc.name, func(t *testing.T) {
			s := openAlarmStore(t)
			f, err := decodeAlarmFilter(t, tc.raw)
			if err == nil {
				_, err = s.CreateRule(ctx, AlarmRule{Name: "r", Filter: f, GroupBy: []string{"principal"},
					Threshold: 1, WindowSeconds: 60, NotifyChannel: "log"}, now)
			}
			if err == nil {
				t.Fatalf("filter %s accepted", tc.raw)
			}
			if !strings.Contains(err.Error(), tc.key) {
				t.Fatalf("error %q does not name key %q", err, tc.key)
			}
			if rules, _ := s.ListRules(ctx); len(rules) != 0 {
				t.Fatalf("rejected filter stored a rule: %+v", rules)
			}
		})
	}
}

func alarmStrPtr(s string) *string { return &s }

func seedAlarmMatcherEvents(t *testing.T, s *Store, now time.Time) {
	t.Helper()
	events := []Event{
		{
			ID: "e1", OccurredAt: now.Add(-3 * time.Minute), ReceivedAt: now.Add(-3 * time.Minute),
			InstanceID: "i1", DatabaseName: alarmStrPtr("SalesDB"), Engine: "sql_server", Category: "login",
			Action: "LOGIN_FAILED", Principal: "Alice", ClientHost: alarmStrPtr("HostA"),
			ObjectName: alarmStrPtr("Clientes"), ApplicationName: alarmStrPtr("AppUno"), Success: false,
			Statement: alarmStrPtr("DROP TABLE dbo.Clientes"),
			Severity:  "high", SessionID: "s", SequenceNo: 1, Raw: "{}",
		},
		{
			ID: "e2", OccurredAt: now.Add(-2 * time.Minute), ReceivedAt: now.Add(-2 * time.Minute),
			InstanceID: "i1", DatabaseName: alarmStrPtr("SalesDB"), Engine: "sql_server", Category: "query",
			Action: "SELECT", Principal: "bob", ClientHost: alarmStrPtr("HostB"),
			ObjectName: alarmStrPtr("Pedidos"), ApplicationName: alarmStrPtr("AppDos"), Success: true,
			Statement: alarmStrPtr("SELECT * FROM dbo.Pedidos"),
			Severity:  "info", SessionID: "s", SequenceNo: 2, Raw: "{}",
		},
		{
			ID: "e3", OccurredAt: now.Add(-time.Minute), ReceivedAt: now.Add(-time.Minute),
			InstanceID: "i2", Engine: "sql_server", Category: "login",
			Action: "LOGIN_FAILED", Principal: "carol", Success: false,
			Severity: "high", SessionID: "s", SequenceNo: 3, Raw: "{}",
		},
	}
	for _, e := range events {
		if err := s.Insert(context.Background(), e); err != nil {
			t.Fatalf("insert %s: %v", e.ID, err)
		}
	}
}

func TestAlarmFilterMatcherMatrix(t *testing.T) {
	ctx := context.Background()
	s := openAlarmStore(t)
	now := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	seedAlarmMatcherEvents(t, s, now)
	cases := []struct {
		name, filter string
		want         int
	}{
		{"new key plain is case-insensitive", `{"object":"clientes"}`, 1},
		{"eq is case-insensitive", `{"object":{"eq":"CLIENTES"}}`, 1},
		{"contains is case-insensitive", `{"object":{"contains":"LIE"}}`, 1},
		{"prefix is case-insensitive", `{"object":{"prefix":"ped"}}`, 1},
		{"ne excludes absent field", `{"object":{"ne":"Clientes"}}`, 1},
		{"in is OR", `{"object":{"in":["nope","CLIENTES"]}}`, 1},
		{"suffix is case-insensitive", `{"object":{"suffix":"NTES"}}`, 1},
		{"not_suffix excludes absent field", `{"object":{"not_suffix":"clientes"}}`, 1},
		{"not_contains excludes absent field", `{"object":{"not_contains":"cli"}}`, 1},
		{"not_prefix excludes absent field", `{"object":{"not_prefix":"ped"}}`, 1},
		{"not_in excludes absent field", `{"object":{"not_in":["Clientes","Pedidos"]}}`, 0},
		{"not_in keeps other values", `{"object":{"not_in":["Clientes","nope"]}}`, 1},
		{"not_contains over absent field never matches", `{"client_host":{"not_contains":"host"}}`, 0},
		{"array AND", `{"statement":[{"contains":"TABLE"},{"not_contains":"WHERE"}]}`, 1},
		{"array AND requires every condition", `{"statement":[{"contains":"SELECT"},{"prefix":"DROP"}]}`, 0},
		{"array AND mixed like keeps args aligned", `{"statement":[{"contains":"drop"},{"not_contains":"where"}]}`, 1},
		{"array AND with in and not_in", `{"object":[{"in":["Clientes","Pedidos"]},{"not_in":["Pedidos"]}]}`, 1},
		{"array AND combined with other keys", `{"statement":[{"contains":"table"},{"not_contains":"where"}],"principal":"ALICE"}`, 1},
		{"array on legacy action", `{"action":[{"contains":"login"},{"not_contains":"ok"}]}`, 2},
		{"positive eq empty treats absent as empty text", `{"client_host":{"eq":""}}`, 1},
		{"positive prefix empty matches absent too", `{"client_host":{"prefix":""}}`, 3},
		{"application", `{"application":"appdos"}`, 1},
		{"principal", `{"principal":{"contains":"ali"}}`, 1},
		{"client_host", `{"client_host":{"prefix":"host"}}`, 2},
		{"statement plain is case-insensitive", `{"statement":"drop table DBO.clientes"}`, 1},
		{"statement contains is case-insensitive", `{"statement":{"contains":"TABLE dbo.cli"}}`, 1},
		{"statement eq is case-insensitive", `{"statement":{"eq":"SELECT * FROM DBO.PEDIDOS"}}`, 1},
		{"statement prefix is case-insensitive", `{"statement":{"prefix":"select"}}`, 1},
		{"statement ne excludes absent field", `{"statement":{"ne":"DROP TABLE dbo.Clientes"}}`, 1},
		{"statement in is OR", `{"statement":{"in":["nope","select * from dbo.pedidos"]}}`, 1},
		{"operator on legacy action", `{"action":{"contains":"login"}}`, 2},
		{"operator on legacy category", `{"category":{"eq":"LOGIN"}}`, 2},
		{"operator on legacy database", `{"database":{"prefix":"sales"}}`, 2},
		{"operator on legacy instance", `{"instance":{"eq":"I2"}}`, 1},
		{"success true", `{"success":true}`, 1},
		{"success false", `{"success":false}`, 2},
		{"AND across keys", `{"object":{"contains":"cli"},"principal":"alice"}`, 1},
		{"AND across keys no match", `{"object":{"contains":"cli"},"principal":"bob"}`, 0},
		{"in OR across values", `{"principal":{"in":["nobody","ALICE"]}}`, 1},
		{"empty string is no constraint", `{"object":""}`, 3},
		{"legacy action exact match", `{"action":"LOGIN_FAILED"}`, 2},
		{"legacy action stays case-sensitive", `{"action":"login_failed"}`, 0},
		{"legacy category exact match", `{"category":"login"}`, 2},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			f, err := decodeAlarmFilter(t, tc.filter)
			if err != nil {
				t.Fatalf("decode %s: %v", tc.filter, err)
			}
			rule := AlarmRule{Filter: f, GroupBy: []string{"principal"}, Threshold: 1, WindowSeconds: 600}
			p, err := s.PreviewAlarmRule(ctx, rule, "24h", now)
			if err != nil {
				t.Fatalf("preview %s: %v", tc.filter, err)
			}
			if p.Matched != int64(tc.want) {
				t.Fatalf("matched for %s = %d, want %d", tc.filter, p.Matched, tc.want)
			}
			if p.Total != 3 {
				t.Fatalf("total = %d, want 3", p.Total)
			}
		})
	}
}
