// Package config loads the control-plane daemon settings from flags and environment.
package config

import (
	"errors"
	"flag"
	"fmt"
	"io"
	"strings"
)

// Config holds the daemon settings.
type Config struct {
	GRPCAddr string // ingest gRPC listen address
	DBPath   string // embedded database file
	DataDir  string // CA, certificates and master key file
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
	fs.StringVar(&c.DBPath, "db-path", def("CONTROLD_DB_PATH", "controld.db"), "embedded database path (env CONTROLD_DB_PATH)")
	fs.StringVar(&c.DataDir, "data-dir", def("CONTROLD_DATA_DIR", "controld-data"), "directory for the CA, certificates and key file (env CONTROLD_DATA_DIR); master key from env CONTROLD_MASTER_KEY (base64, 32 bytes) or generated into this directory")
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
	if c.DBPath == "" {
		return Config{}, errors.New("database path must not be empty")
	}
	if c.DataDir == "" {
		return Config{}, errors.New("data directory must not be empty")
	}
	return c, nil
}

// helpError carries the usage text and matches flag.ErrHelp.
type helpError struct{ usage string }

func (e *helpError) Error() string        { return "usage of controld:\n" + e.usage }
func (e *helpError) Is(target error) bool { return target == flag.ErrHelp }
