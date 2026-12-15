package config

import (
	"path/filepath"
	"testing"
)

func TestLoad(t *testing.T) {
	env := func(m map[string]string) func(string) string { return func(k string) string { return m[k] } }
	dd := func(d string) Config {
		return Config{
			GRPCAddr: "127.0.0.1:9443", DBPath: "controld.db", DataDir: d,
			TLSCert: filepath.Join(d, "server.crt"), TLSKey: filepath.Join(d, "server.key"), TLSCA: filepath.Join(d, "ca.crt"),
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
		{"env", nil, map[string]string{"CONTROLD_GRPC_ADDR": ":1", "CONTROLD_DB_PATH": "x.db"},
			with(dd("controld-data"), func(c *Config) { c.GRPCAddr = ":1"; c.DBPath = "x.db" }), false},
		{"flags override env", []string{"--grpc-addr", ":2", "--db-path", "y.db"}, map[string]string{"CONTROLD_GRPC_ADDR": ":1"},
			with(dd("controld-data"), func(c *Config) { c.GRPCAddr = ":2"; c.DBPath = "y.db" }), false},
		{"cert paths follow the data dir", []string{"--data-dir", "d"}, nil, dd("d"), false},
		{"explicit cert paths", []string{"--tls-cert", "a.crt", "--tls-key", "a.key", "--tls-ca", "c.crt"}, nil,
			with(dd("controld-data"), func(c *Config) { c.TLSCert = "a.crt"; c.TLSKey = "a.key"; c.TLSCA = "c.crt" }), false},
		{"cert paths from env", nil, map[string]string{"CONTROLD_TLS_CERT": "e.crt"},
			with(dd("controld-data"), func(c *Config) { c.TLSCert = "e.crt" }), false},
		{"insecure flag opts in", []string{"--insecure"}, nil,
			with(dd("controld-data"), func(c *Config) { c.Insecure = true }), false},
		{"insecure is not enabled by env", nil, map[string]string{"CONTROLD_INSECURE": "true"}, dd("controld-data"), false},
		{"empty addr", []string{"--grpc-addr", ""}, nil, Config{}, true},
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
