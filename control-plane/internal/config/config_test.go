package config

import (
	"path/filepath"
	"testing"
	"time"
)

func TestLoad(t *testing.T) {
	old := hostname
	hostname = func() (string, error) { return "testhost", nil }
	t.Cleanup(func() { hostname = old })
	env := func(m map[string]string) func(string) string { return func(k string) string { return m[k] } }
	dd := func(d string) Config {
		return Config{
			GRPCAddr: "127.0.0.1:9443", HTTPAddr: "127.0.0.1:8080", DBPath: "controld.db", DataDir: d,
			TLSCert: filepath.Join(d, "server.crt"), TLSKey: filepath.Join(d, "server.key"), TLSCA: filepath.Join(d, "ca.crt"),
			AgentBinaryDir: filepath.Join(d, "agent-bin"), AdvertiseAddr: "https://127.0.0.1:9443",
			AdminTokenFile: filepath.Join(d, "admin.token"), RulesInterval: 30 * time.Second,
		}
	}
	with := func(c Config, f func(*Config)) Config { f(&c); return c }
	tests := []struct {
		name    string
		args    []string
		env     map[string]string
		want    Config
		wantErr bool
	}{
		{"defaults are mTLS under the data dir", nil, nil, dd("controld-data"), false},
		{"env", nil, map[string]string{"CONTROLD_GRPC_ADDR": ":1", "CONTROLD_DB_PATH": "x.db", "CONTROLD_HTTP_ADDR": "127.0.0.1:9090"},
			with(dd("controld-data"), func(c *Config) {
				c.GRPCAddr = ":1"
				c.DBPath = "x.db"
				c.HTTPAddr = "127.0.0.1:9090"
				c.AdvertiseAddr = "https://testhost:1"
			}), false},
		{"flags override env", []string{"--grpc-addr", ":2", "--db-path", "y.db", "--http-addr", "127.0.0.1:9091"}, map[string]string{"CONTROLD_GRPC_ADDR": ":1", "CONTROLD_HTTP_ADDR": "127.0.0.1:9090"},
			with(dd("controld-data"), func(c *Config) {
				c.GRPCAddr = ":2"
				c.DBPath = "y.db"
				c.HTTPAddr = "127.0.0.1:9091"
				c.AdvertiseAddr = "https://testhost:2"
			}), false},
		{"cert paths follow the data dir", []string{"--data-dir", "d"}, nil, dd("d"), false},
		{"explicit cert paths", []string{"--tls-cert", "a.crt", "--tls-key", "a.key", "--tls-ca", "c.crt"}, nil,
			with(dd("controld-data"), func(c *Config) { c.TLSCert = "a.crt"; c.TLSKey = "a.key"; c.TLSCA = "c.crt" }), false},
		{"cert paths from env", nil, map[string]string{"CONTROLD_TLS_CERT": "e.crt"},
			with(dd("controld-data"), func(c *Config) { c.TLSCert = "e.crt" }), false},
		{"insecure flag opts in", []string{"--insecure"}, nil,
			with(dd("controld-data"), func(c *Config) { c.Insecure = true }), false},
		{"insecure is not enabled by env", nil, map[string]string{"CONTROLD_INSECURE": "true"}, dd("controld-data"), false},
		{"empty addr", []string{"--grpc-addr", ""}, nil, Config{}, true},
		{"empty http addr", []string{"--http-addr", ""}, nil, Config{}, true},
		{"http addr wildcard ipv4", []string{"--http-addr", "0.0.0.0:8080"}, nil, Config{}, true},
		{"http addr empty host", []string{"--http-addr", ":8080"}, nil, Config{}, true},
		{"http addr non-loopback ip", []string{"--http-addr", "192.168.1.10:8080"}, nil, Config{}, true},
		{"http addr wildcard ipv6", []string{"--http-addr", "::"}, nil, Config{}, true},
		{"http addr non-loopback hostname", []string{"--http-addr", "evil.example.com:8080"}, nil, Config{}, true},
		{"http addr localhost", []string{"--http-addr", "localhost:8080"}, nil,
			with(dd("controld-data"), func(c *Config) { c.HTTPAddr = "localhost:8080" }), false},
		{"http addr ipv6 loopback", []string{"--http-addr", "[::1]:8080"}, nil,
			with(dd("controld-data"), func(c *Config) { c.HTTPAddr = "[::1]:8080" }), false},
		{"agent binary dir flag", []string{"--agent-binary-dir", "bins"}, nil,
			with(dd("controld-data"), func(c *Config) { c.AgentBinaryDir = "bins" }), false},
		{"agent binary dir env", nil, map[string]string{"CONTROLD_AGENT_BINARY_DIR": "envbins"},
			with(dd("controld-data"), func(c *Config) { c.AgentBinaryDir = "envbins" }), false},
		{"agent binary dir follows data dir", []string{"--data-dir", "d"}, nil, dd("d"), false},
		{"advertise addr flag", []string{"--advertise-addr", "https://ctl.example:7443"}, nil,
			with(dd("controld-data"), func(c *Config) { c.AdvertiseAddr = "https://ctl.example:7443" }), false},
		{"advertise addr env", nil, map[string]string{"CONTROLD_ADVERTISE_ADDR": "https://ctl.example:7443"},
			with(dd("controld-data"), func(c *Config) { c.AdvertiseAddr = "https://ctl.example:7443" }), false},
		{"advertise derived from ipv6 grpc addr", []string{"--grpc-addr", "[::1]:9443"}, nil,
			with(dd("controld-data"), func(c *Config) { c.GRPCAddr = "[::1]:9443"; c.AdvertiseAddr = "https://[::1]:9443" }), false},
		{"advertise derived from named host", []string{"--grpc-addr", "ctl.example:9000"}, nil,
			with(dd("controld-data"), func(c *Config) { c.GRPCAddr = "ctl.example:9000"; c.AdvertiseAddr = "https://ctl.example:9000" }), false},
		{"advertise derived from wildcard uses hostname", []string{"--grpc-addr", "0.0.0.0:9000"}, nil,
			with(dd("controld-data"), func(c *Config) { c.GRPCAddr = "0.0.0.0:9000"; c.AdvertiseAddr = "https://testhost:9000" }), false},
		{"advertise addr http scheme", []string{"--advertise-addr", "http://ctl.example:9443"}, nil, Config{}, true},
		{"advertise addr no port", []string{"--advertise-addr", "https://ctl.example"}, nil, Config{}, true},
		{"advertise addr port out of range", []string{"--advertise-addr", "https://ctl.example:70000"}, nil, Config{}, true},
		{"rules interval flag", []string{"--rules-interval", "5s"}, nil,
			with(dd("controld-data"), func(c *Config) { c.RulesInterval = 5 * time.Second }), false},
		{"rules interval env", nil, map[string]string{"CONTROLD_RULES_INTERVAL": "2m"},
			with(dd("controld-data"), func(c *Config) { c.RulesInterval = 2 * time.Minute }), false},
		{"rules interval flag wins over env", []string{"--rules-interval", "5s"}, map[string]string{"CONTROLD_RULES_INTERVAL": "2m"},
			with(dd("controld-data"), func(c *Config) { c.RulesInterval = 5 * time.Second }), false},
		{"rules interval zero", []string{"--rules-interval", "0s"}, nil, Config{}, true},
		{"rules interval negative", []string{"--rules-interval", "-1s"}, nil, Config{}, true},
		{"rules interval invalid env", nil, map[string]string{"CONTROLD_RULES_INTERVAL": "soon"}, Config{}, true},
		{"unknown flag", []string{"--nope"}, nil, Config{}, true},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, err := Load(tt.args, env(tt.env))
			if (err != nil) != tt.wantErr {
				t.Fatalf("err = %v, wantErr %v", err, tt.wantErr)
			}
			if err == nil && got != tt.want {
				t.Fatalf("got %+v, want %+v", got, tt.want)
			}
		})
	}
}
