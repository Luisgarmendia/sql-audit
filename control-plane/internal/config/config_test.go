package config

import (
	"errors"
	"flag"
	"path/filepath"
	"strings"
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
			RetentionDays: 90, RetentionInterval: time.Hour,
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
		{"public url flag", []string{"--public-url", "https://audit.example.com/"}, nil,
			with(dd("controld-data"), func(c *Config) { c.PublicURL = "https://audit.example.com" }), false},
		{"public url env", nil, map[string]string{"CONTROLD_PUBLIC_URL": "http://10.0.0.5:8080"},
			with(dd("controld-data"), func(c *Config) { c.PublicURL = "http://10.0.0.5:8080" }), false},
		{"public url scheme", []string{"--public-url", "ftp://audit.example.com"}, nil, Config{}, true},
		{"public url no host", []string{"--public-url", "https://"}, nil, Config{}, true},
		{"rules interval flag", []string{"--rules-interval", "5s"}, nil,
			with(dd("controld-data"), func(c *Config) { c.RulesInterval = 5 * time.Second }), false},
		{"rules interval env", nil, map[string]string{"CONTROLD_RULES_INTERVAL": "2m"},
			with(dd("controld-data"), func(c *Config) { c.RulesInterval = 2 * time.Minute }), false},
		{"rules interval flag wins over env", []string{"--rules-interval", "5s"}, map[string]string{"CONTROLD_RULES_INTERVAL": "2m"},
			with(dd("controld-data"), func(c *Config) { c.RulesInterval = 5 * time.Second }), false},
		{"rules interval zero", []string{"--rules-interval", "0s"}, nil, Config{}, true},
		{"rules interval negative", []string{"--rules-interval", "-1s"}, nil, Config{}, true},
		{"rules interval invalid env", nil, map[string]string{"CONTROLD_RULES_INTERVAL": "soon"}, Config{}, true},
		{"retention days flag", []string{"--retention-days", "30"}, nil,
			with(dd("controld-data"), func(c *Config) { c.RetentionDays = 30 }), false},
		{"retention days env", nil, map[string]string{"CONTROLD_RETENTION_DAYS": "45"},
			with(dd("controld-data"), func(c *Config) { c.RetentionDays = 45 }), false},
		{"retention days flag wins over env", []string{"--retention-days", "7"}, map[string]string{"CONTROLD_RETENTION_DAYS": "45"},
			with(dd("controld-data"), func(c *Config) { c.RetentionDays = 7 }), false},
		{"retention days zero keeps forever", []string{"--retention-days", "0"}, nil,
			with(dd("controld-data"), func(c *Config) { c.RetentionDays = 0 }), false},
		{"retention days negative", []string{"--retention-days", "-1"}, nil, Config{}, true},
		{"retention days negative env", nil, map[string]string{"CONTROLD_RETENTION_DAYS": "-1"}, Config{}, true},
		{"retention days invalid env", nil, map[string]string{"CONTROLD_RETENTION_DAYS": "forever"}, Config{}, true},
		{"retention interval flag", []string{"--retention-interval", "5m"}, nil,
			with(dd("controld-data"), func(c *Config) { c.RetentionInterval = 5 * time.Minute }), false},
		{"retention interval env", nil, map[string]string{"CONTROLD_RETENTION_INTERVAL": "2h"},
			with(dd("controld-data"), func(c *Config) { c.RetentionInterval = 2 * time.Hour }), false},
		{"retention interval flag wins over env", []string{"--retention-interval", "5m"}, map[string]string{"CONTROLD_RETENTION_INTERVAL": "2h"},
			with(dd("controld-data"), func(c *Config) { c.RetentionInterval = 5 * time.Minute }), false},
		{"retention interval zero", []string{"--retention-interval", "0s"}, nil, Config{}, true},
		{"retention interval negative", []string{"--retention-interval", "-1s"}, nil, Config{}, true},
		{"retention interval invalid env", nil, map[string]string{"CONTROLD_RETENTION_INTERVAL": "often"}, Config{}, true},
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

func TestLoadHTTPTLSAndHosts(t *testing.T) {
	old := hostname
	hostname = func() (string, error) { return "testhost", nil }
	t.Cleanup(func() { hostname = old })
	env := func(m map[string]string) func(string) string { return func(k string) string { return m[k] } }

	tests := []struct {
		name         string
		args         []string
		env          map[string]string
		wantErr      string
		wantCert     string
		wantKey      string
		wantHosts    string
		wantListener string
	}{
		{
			name: "non-loopback with tls flags accepted",
			args: []string{
				"--http-addr", "0.0.0.0:8443",
				"--http-tls-cert", "http.crt", "--http-tls-key", "http.key",
			},
			wantCert: "http.crt", wantKey: "http.key", wantListener: "0.0.0.0:8443",
		},
		{
			name: "non-loopback with tls env accepted",
			env: map[string]string{
				"CONTROLD_HTTP_ADDR":     "192.168.1.10:8443",
				"CONTROLD_HTTP_TLS_CERT": "env.crt",
				"CONTROLD_HTTP_TLS_KEY":  "env.key",
			},
			wantCert: "env.crt", wantKey: "env.key", wantListener: "192.168.1.10:8443",
		},
		{
			name: "loopback with tls accepted",
			args: []string{
				"--http-addr", "127.0.0.1:8443",
				"--http-tls-cert", "http.crt", "--http-tls-key", "http.key",
			},
			wantCert: "http.crt", wantKey: "http.key", wantListener: "127.0.0.1:8443",
		},
		{
			name:    "non-loopback plaintext refused",
			args:    []string{"--http-addr", "0.0.0.0:8080"},
			wantErr: "refusing to serve the admin API in plaintext on a non-loopback address; configure --http-tls-cert/--http-tls-key or bind to loopback",
		},
		{
			name:    "cert without key",
			args:    []string{"--http-tls-cert", "http.crt"},
			wantErr: "http tls cert and key",
		},
		{
			name:    "key without cert",
			args:    []string{"--http-tls-key", "http.key"},
			wantErr: "http tls cert and key",
		},
		{
			name:      "hosts normalized",
			args:      []string{"--http-hosts", "SQL-Audit.Corp.Local:8443, ctl.example ,[2001:DB8::1]:9443"},
			wantHosts: "sql-audit.corp.local,ctl.example,2001:db8::1",
		},
		{
			name:      "hosts from env",
			env:       map[string]string{"CONTROLD_HTTP_HOSTS": "env.example:443"},
			wantHosts: "env.example",
		},
		{
			name:      "hosts flag wins over env",
			args:      []string{"--http-hosts", "flag.example"},
			env:       map[string]string{"CONTROLD_HTTP_HOSTS": "env.example"},
			wantHosts: "flag.example",
		},
		{
			name:      "hosts deduplicated",
			args:      []string{"--http-hosts", "a.example, A.EXAMPLE:8443"},
			wantHosts: "a.example",
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, err := Load(tt.args, env(tt.env))
			if tt.wantErr != "" {
				if err == nil {
					t.Fatalf("expected error containing %q, got config %+v", tt.wantErr, got)
				}
				if !strings.Contains(err.Error(), tt.wantErr) {
					t.Fatalf("error = %v, want containing %q", err, tt.wantErr)
				}
				return
			}
			if err != nil {
				t.Fatalf("Load: %v", err)
			}
			if got.HTTPTLSCert != tt.wantCert || got.HTTPTLSKey != tt.wantKey {
				t.Fatalf("tls = (%q,%q), want (%q,%q)", got.HTTPTLSCert, got.HTTPTLSKey, tt.wantCert, tt.wantKey)
			}
			if got.HTTPHosts != tt.wantHosts {
				t.Fatalf("http hosts = %q, want %q", got.HTTPHosts, tt.wantHosts)
			}
			if tt.wantListener != "" && got.HTTPAddr != tt.wantListener {
				t.Fatalf("http addr = %q, want %q", got.HTTPAddr, tt.wantListener)
			}
		})
	}
}

func TestParseHTTPHostsRejectsInvalidEntries(t *testing.T) {
	tests := []struct {
		name string
		csv  string
	}{
		{"scheme", "https://sql-audit.corp.local"},
		{"path", "sql-audit.corp.local/api"},
		{"empty entry", "a.example,,b.example"},
		{"trailing comma", "a.example,"},
		{"port without host", ":8443"},
		{"non-numeric port", "a.example:https"},
		{"whitespace in host", "bad host"},
		{"userinfo", "user@host.example"},
		{"malformed ipv6", "2001:db8::1::2"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if got, err := ParseHTTPHosts(tt.csv); err == nil {
				t.Fatalf("ParseHTTPHosts(%q) = %v, want error", tt.csv, got)
			}
		})
	}
}

func TestParseHTTPHostsEmpty(t *testing.T) {
	for _, csv := range []string{"", " ", "\t"} {
		got, err := ParseHTTPHosts(csv)
		if err != nil {
			t.Fatalf("ParseHTTPHosts(%q): %v", csv, err)
		}
		if len(got) != 0 {
			t.Fatalf("ParseHTTPHosts(%q) = %v, want empty", csv, got)
		}
	}
}

func TestSMTPConfig(t *testing.T) {
	old := hostname
	hostname = func() (string, error) { return "testhost", nil }
	t.Cleanup(func() { hostname = old })
	env := func(m map[string]string) func(string) string { return func(k string) string { return m[k] } }
	base, err := Load(nil, env(nil))
	if err != nil {
		t.Fatalf("baseline Load: %v", err)
	}
	with := func(f func(*Config)) Config {
		c := base
		f(&c)
		return c
	}
	tests := []struct {
		name    string
		args    []string
		env     map[string]string
		want    Config
		wantErr bool
	}{
		{
			name: "host applies defaults",
			args: []string{"--smtp-host", "mail.example.com"},
			want: with(func(c *Config) {
				c.SMTPHost = "mail.example.com"
				c.SMTPPort = 587
				c.SMTPTLS = "starttls"
			}),
		},
		{
			name: "user sets from and password flag",
			args: []string{"--smtp-host", "mail.example.com", "--smtp-user", "alerts@example.com", "--smtp-password", "s3cret"},
			want: with(func(c *Config) {
				c.SMTPHost = "mail.example.com"
				c.SMTPPort = 587
				c.SMTPUser = "alerts@example.com"
				c.SMTPPassword = "s3cret"
				c.SMTPFrom = "alerts@example.com"
				c.SMTPTLS = "starttls"
			}),
		},
		{
			name: "env values",
			env: map[string]string{
				"CONTROLD_SMTP_HOST": "smtp.env.example", "CONTROLD_SMTP_PORT": "2525",
				"CONTROLD_SMTP_USER": "u@env.example", "CONTROLD_SMTP_PASSWORD": "envpass",
				"CONTROLD_SMTP_FROM": "from@env.example", "CONTROLD_SMTP_TLS": "tls",
			},
			want: with(func(c *Config) {
				c.SMTPHost = "smtp.env.example"
				c.SMTPPort = 2525
				c.SMTPUser = "u@env.example"
				c.SMTPPassword = "envpass"
				c.SMTPFrom = "from@env.example"
				c.SMTPTLS = "tls"
			}),
		},
		{
			name: "flags override env",
			args: []string{"--smtp-host", "flag.example", "--smtp-port", "1025", "--smtp-from", "from@flag.example", "--smtp-tls", "none"},
			env: map[string]string{
				"CONTROLD_SMTP_HOST": "env.example", "CONTROLD_SMTP_PORT": "2525",
				"CONTROLD_SMTP_FROM": "from@env.example", "CONTROLD_SMTP_TLS": "tls",
			},
			want: with(func(c *Config) {
				c.SMTPHost = "flag.example"
				c.SMTPPort = 1025
				c.SMTPFrom = "from@flag.example"
				c.SMTPTLS = "none"
			}),
		},
		{name: "invalid tls flag", args: []string{"--smtp-host", "h", "--smtp-tls", "ssl"}, wantErr: true},
		{name: "invalid tls env", env: map[string]string{"CONTROLD_SMTP_HOST": "h", "CONTROLD_SMTP_TLS": "ssl"}, wantErr: true},
		{name: "negative port", args: []string{"--smtp-host", "h", "--smtp-port", "-1"}, wantErr: true},
		{name: "port out of range", args: []string{"--smtp-host", "h", "--smtp-port", "70000"}, wantErr: true},
		{name: "explicit zero port", args: []string{"--smtp-host", "h", "--smtp-port", "0"}, wantErr: true},
		{name: "zero port env", env: map[string]string{"CONTROLD_SMTP_HOST": "h", "CONTROLD_SMTP_PORT": "0"}, wantErr: true},
		{name: "invalid port env", env: map[string]string{"CONTROLD_SMTP_HOST": "h", "CONTROLD_SMTP_PORT": "smtp"}, wantErr: true},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			got, err := Load(tt.args, env(tt.env))
			if (err != nil) != tt.wantErr {
				t.Fatalf("err = %v, wantErr %v", err, tt.wantErr)
			}
			if err == nil && got != tt.want {
				t.Fatalf("got  %+v\nwant %+v", got, tt.want)
			}
		})
	}
}

func TestInsecureHelpStatesLoopbackOnly(t *testing.T) {
	_, err := Load([]string{"--help"}, func(string) string { return "" })
	if !errors.Is(err, flag.ErrHelp) {
		t.Fatalf("help err = %v, want flag.ErrHelp", err)
	}
	if !strings.Contains(err.Error(), "only allowed on loopback listen addresses") {
		t.Fatalf("help output does not document the loopback-only insecure guard: %s", err)
	}
}

func TestSMTPPasswordNeverLogged(t *testing.T) {
	old := hostname
	hostname = func() (string, error) { return "testhost", nil }
	t.Cleanup(func() { hostname = old })
	const secret = "top-secret-smtp-pw"
	env := func(k string) string {
		if k == "CONTROLD_SMTP_PASSWORD" {
			return secret
		}
		return ""
	}
	_, err := Load([]string{"--help"}, env)
	if !errors.Is(err, flag.ErrHelp) {
		t.Fatalf("help err = %v, want flag.ErrHelp", err)
	}
	if strings.Contains(err.Error(), secret) {
		t.Fatalf("help output leaked SMTP password: %s", err)
	}
	c, err := Load([]string{"--smtp-host", "mail.example.com", "--smtp-user", "u@example.com"}, env)
	if err != nil {
		t.Fatalf("load: %v", err)
	}
	if c.SMTPPassword != secret {
		t.Fatal("env SMTP password not loaded")
	}
	c, err = Load([]string{"--smtp-host", "mail.example.com", "--smtp-password", "flagpw"}, env)
	if err != nil {
		t.Fatalf("load flag password: %v", err)
	}
	if c.SMTPPassword != "flagpw" {
		t.Fatal("flag SMTP password did not override env")
	}
}
