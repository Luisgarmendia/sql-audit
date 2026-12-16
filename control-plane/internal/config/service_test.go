package config

import (
	"path/filepath"
	"testing"
	"time"
)

func TestLoadServiceDefaults(t *testing.T) {
	old := hostname
	hostname = func() (string, error) { return "testhost", nil }
	t.Cleanup(func() { hostname = old })
	env := func(m map[string]string) func(string) string { return func(k string) string { return m[k] } }
	dd := func(dataDir, dbPath string) Config {
		return Config{
			GRPCAddr: "127.0.0.1:9443", HTTPAddr: "127.0.0.1:8080", DBPath: dbPath, DataDir: dataDir,
			TLSCert: filepath.Join(dataDir, "server.crt"), TLSKey: filepath.Join(dataDir, "server.key"),
			TLSCA: filepath.Join(dataDir, "ca.crt"), AgentBinaryDir: filepath.Join(dataDir, "agent-bin"),
			AdvertiseAddr: "https://127.0.0.1:9443", AdminTokenFile: filepath.Join(dataDir, "admin.token"),
			RulesInterval: 30 * time.Second, RetentionDays: 90, RetentionInterval: time.Hour,
		}
	}
	tests := []struct {
		name       string
		args       []string
		env        map[string]string
		defaultDir string
		want       Config
	}{
		{"platform data dir and database inside it", nil, nil, "/var/lib/sql-audit-platform/platform",
			dd("/var/lib/sql-audit-platform/platform", filepath.Join("/var/lib/sql-audit-platform/platform", "controld.db"))},
		{"explicit data dir keeps db inside it", []string{"--data-dir", "/srv/ctl"}, nil, "/var/lib/sql-audit-platform/platform",
			dd("/srv/ctl", filepath.Join("/srv/ctl", "controld.db"))},
		{"env data dir wins over platform default", nil, map[string]string{"CONTROLD_DATA_DIR": "/env/ctl"}, "/var/lib/sql-audit-platform/platform",
			dd("/env/ctl", filepath.Join("/env/ctl", "controld.db"))},
		{"explicit db path wins", []string{"--data-dir", "/srv/ctl", "--db-path", "/db/audit.db"}, nil, "/var/lib/sql-audit-platform/platform",
			func() Config {
				c := dd("/srv/ctl", "/db/audit.db")
				return c
			}()},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, err := LoadService(tt.args, env(tt.env), tt.defaultDir)
			if err != nil {
				t.Fatalf("LoadService: %v", err)
			}
			if got != tt.want {
				t.Fatalf("got  %+v\nwant %+v", got, tt.want)
			}
		})
	}
}

func TestLoadKeepsForegroundDefaults(t *testing.T) {
	old := hostname
	hostname = func() (string, error) { return "testhost", nil }
	t.Cleanup(func() { hostname = old })
	c, err := Load(nil, func(string) string { return "" })
	if err != nil {
		t.Fatalf("Load: %v", err)
	}
	if c.DataDir != "controld-data" || c.DBPath != "controld.db" {
		t.Fatalf("foreground defaults changed: data-dir=%q db=%q", c.DataDir, c.DBPath)
	}
}
