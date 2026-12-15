// Package config loads the control-plane daemon settings from flags and environment.
package config

import (
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"path/filepath"
	"strings"
)

// Config holds the daemon settings.
type Config struct {
	GRPCAddr string // ingest gRPC listen address
	HTTPAddr string // read API and web UI listen address (no auth yet; localhost by default)
	DBPath   string // embedded database file
	DataDir  string // CA, certificates and master key file

	// mTLS (ADR A3/A8). Paths default to server.crt, server.key and ca.crt in DataDir.
	TLSCert string // server certificate
	TLSKey  string // server private key
	TLSCA   string // CA bundle that client certificates must chain to

	// Insecure serves plaintext gRPC with no agent authentication. Development
	// only; it can be enabled solely by the explicit --insecure flag.
	Insecure bool
}

// Load parses args (without the program name) over the environment (flags win)
// and validates the result. getenv is os.Getenv in production. For -h/--help
// it returns an error wrapping flag.ErrHelp whose text is the usage.
func Load(args []string, getenv func(string) string) (Config, error) {
	def := func(key, fallback string) string {
		if v := getenv(key); v != "" {
			return v
		}
		return fallback
	}
	var c Config
	fs := flag.NewFlagSet("controld", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	fs.StringVar(&c.GRPCAddr, "grpc-addr", def("CONTROLD_GRPC_ADDR", "127.0.0.1:9443"), "gRPC listen address (env CONTROLD_GRPC_ADDR)")
	fs.StringVar(&c.HTTPAddr, "http-addr", def("CONTROLD_HTTP_ADDR", "127.0.0.1:8080"), "read API and web UI listen address; no authentication yet (env CONTROLD_HTTP_ADDR)")
	fs.StringVar(&c.DBPath, "db-path", def("CONTROLD_DB_PATH", "controld.db"), "embedded database path (env CONTROLD_DB_PATH)")
	fs.StringVar(&c.DataDir, "data-dir", def("CONTROLD_DATA_DIR", "controld-data"), "directory for the CA, certificates and key file (env CONTROLD_DATA_DIR); master key from env CONTROLD_MASTER_KEY (base64, 32 bytes) or generated into this directory")
	fs.StringVar(&c.TLSCert, "tls-cert", def("CONTROLD_TLS_CERT", ""), "server certificate (env CONTROLD_TLS_CERT; default <data-dir>/server.crt)")
	fs.StringVar(&c.TLSKey, "tls-key", def("CONTROLD_TLS_KEY", ""), "server private key (env CONTROLD_TLS_KEY; default <data-dir>/server.key)")
	fs.StringVar(&c.TLSCA, "tls-ca", def("CONTROLD_TLS_CA", ""), "CA certificate that agent certificates must chain to (env CONTROLD_TLS_CA; default <data-dir>/ca.crt)")
	fs.BoolVar(&c.Insecure, "insecure", false, "DEVELOPMENT ONLY: serve plaintext gRPC without mTLS or agent authentication (default off)")
	if err := fs.Parse(args); err != nil {
		if errors.Is(err, flag.ErrHelp) {
			var b strings.Builder
			fs.SetOutput(&b)
			fs.PrintDefaults()
			return Config{}, &helpError{usage: b.String()}
		}
		return Config{}, fmt.Errorf("parse flags: %w", err)
	}
	if c.GRPCAddr == "" {
		return Config{}, errors.New("grpc listen address must not be empty")
	}
	if c.HTTPAddr == "" {
		return Config{}, errors.New("http listen address must not be empty")
	}
	httpHost, _, err := net.SplitHostPort(c.HTTPAddr)
	if err != nil {
		return Config{}, fmt.Errorf("http listen address %q must be host:port: %w", c.HTTPAddr, err)
	}
	if !isLoopbackHost(httpHost) {
		return Config{}, fmt.Errorf("http listen address %q must bind to a loopback host (localhost, 127.0.0.0/8, or ::1)", c.HTTPAddr)
	}
	if c.DBPath == "" {
		return Config{}, errors.New("database path must not be empty")
	}
	if c.DataDir == "" {
		return Config{}, errors.New("data directory must not be empty")
	}
	for _, p := range []struct {
		path *string
		name string
	}{
		{&c.TLSCert, "server.crt"}, {&c.TLSKey, "server.key"}, {&c.TLSCA, "ca.crt"},
	} {
		if *p.path == "" {
			*p.path = filepath.Join(c.DataDir, p.name)
		}
	}
	return c, nil
}

// isLoopbackHost reports whether host is localhost, a 127.0.0.0/8 address,
// or ::1.
func isLoopbackHost(host string) bool {
	if strings.EqualFold(host, "localhost") {
		return true
	}
	ip := net.ParseIP(host)
	return ip != nil && ip.IsLoopback()
}

// helpError carries the usage text and matches flag.ErrHelp.
type helpError struct{ usage string }

func (e *helpError) Error() string        { return "usage of controld:\n" + e.usage }
func (e *helpError) Is(target error) bool { return target == flag.ErrHelp }
