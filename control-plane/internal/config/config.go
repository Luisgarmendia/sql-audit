// Package config loads the control-plane daemon settings from flags and environment.
package config

import (
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"net/url"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

// Config holds the daemon settings.
type Config struct {
	GRPCAddr string // ingest gRPC listen address
	HTTPAddr string // read API and web UI listen address (API requires the admin token; localhost by default)
	DBPath   string // embedded database file
	DataDir  string // CA, certificates and master key file

	// HTTPS for the HTTP API. Both HTTPTLSCert and HTTPTLSKey must be set.
	HTTPTLSCert string
	HTTPTLSKey  string
	// HTTPHosts is the normalized comma-separated allowlist of Host header
	// names/IPs in addition to loopback hosts.
	HTTPHosts string

	// mTLS (ADR A3/A8). Paths default to server.crt, server.key and ca.crt in DataDir.
	TLSCert string // server certificate
	TLSKey  string // server private key
	TLSCA   string // CA bundle that client certificates must chain to

	// Insecure serves plaintext gRPC with no agent authentication. Development
	// only; it can be enabled solely by the explicit --insecure flag.
	Insecure bool

	// AgentBinaryDir holds the prebuilt agent executables ("agent-bin.exe" and
	// "agent-bin") bundled by the agent factory; default <data-dir>/agent-bin.
	AgentBinaryDir string
	// AdvertiseAddr is the https://host:port endpoint agents dial; default
	// derived from GRPCAddr.
	AdvertiseAddr string

	// AdminTokenFile holds the bearer token that protects the HTTP API;
	// default <data-dir>/admin.token (see AdminToken).
	AdminTokenFile string

	// RulesInterval is how often the alarm engine evaluates the rules; default 30s.
	RulesInterval time.Duration

	// RetentionDays deletes audit events older than this many days on the
	// retention schedule; 0 keeps events forever. Default 90.
	RetentionDays int
	// RetentionInterval is how often retention deletes old events; default 1h.
	RetentionInterval time.Duration

	// PublicURL is the optional public base URL of the web console, used to
	// link incidents in alarm notifications; empty emits no link.
	PublicURL string

	// SMTP settings for email alarm notifications. When any SMTP setting is
	// provided, port defaults to 587, tls to starttls and from to user.
	// SMTPPassword is never logged.
	SMTPHost     string
	SMTPPort     int
	SMTPUser     string
	SMTPPassword string
	SMTPFrom     string
	SMTPTLS      string
}

// hostname is overridable in tests.
var hostname = os.Hostname

// Load parses args (without the program name) over the environment (flags win)
// and validates the result. getenv is os.Getenv in production. For -h/--help
// it returns an error wrapping flag.ErrHelp whose text is the usage.
func Load(args []string, getenv func(string) string) (Config, error) {
	return load(args, getenv, "controld-data", false)
}

// LoadService parses the daemon flags for `controld service`. It keeps the
// foreground flags and defaults, except that --data-dir defaults to
// defaultDataDir (the platform service data directory) and the embedded
// database defaults to <data-dir>/controld.db when --db-path and
// CONTROLD_DB_PATH are unset.
func LoadService(args []string, getenv func(string) string, defaultDataDir string) (Config, error) {
	return load(args, getenv, defaultDataDir, true)
}

func load(args []string, getenv func(string) string, defaultDataDir string, serviceDB bool) (Config, error) {
	def := func(key, fallback string) string {
		if v := getenv(key); v != "" {
			return v
		}
		return fallback
	}
	dbDefault := "controld.db"
	if serviceDB {
		dbDefault = ""
	}
	var c Config
	fs := flag.NewFlagSet("controld", flag.ContinueOnError)
	fs.SetOutput(io.Discard)
	fs.StringVar(&c.GRPCAddr, "grpc-addr", def("CONTROLD_GRPC_ADDR", "127.0.0.1:9443"), "gRPC listen address (env CONTROLD_GRPC_ADDR)")
	fs.StringVar(&c.HTTPAddr, "http-addr", def("CONTROLD_HTTP_ADDR", "127.0.0.1:8080"), "read API and web UI listen address; non-loopback requires --http-tls-cert/--http-tls-key (env CONTROLD_HTTP_ADDR)")
	fs.StringVar(&c.HTTPTLSCert, "http-tls-cert", def("CONTROLD_HTTP_TLS_CERT", ""), "PEM certificate for HTTPS on the HTTP API; requires --http-tls-key (env CONTROLD_HTTP_TLS_CERT)")
	fs.StringVar(&c.HTTPTLSKey, "http-tls-key", def("CONTROLD_HTTP_TLS_KEY", ""), "PEM private key for HTTPS on the HTTP API; requires --http-tls-cert (env CONTROLD_HTTP_TLS_KEY)")
	fs.StringVar(&c.HTTPHosts, "http-hosts", def("CONTROLD_HTTP_HOSTS", ""), "comma-separated additional Host header names/IPs allowed for the HTTP API; loopback always allowed (env CONTROLD_HTTP_HOSTS)")
	fs.StringVar(&c.DBPath, "db-path", def("CONTROLD_DB_PATH", dbDefault), "embedded database path (env CONTROLD_DB_PATH)")
	fs.StringVar(&c.DataDir, "data-dir", def("CONTROLD_DATA_DIR", defaultDataDir), "directory for the CA, certificates and key file (env CONTROLD_DATA_DIR); master key from env CONTROLD_MASTER_KEY (base64, 32 bytes) or generated into this directory")
	fs.StringVar(&c.TLSCert, "tls-cert", def("CONTROLD_TLS_CERT", ""), "server certificate (env CONTROLD_TLS_CERT; default <data-dir>/server.crt)")
	fs.StringVar(&c.TLSKey, "tls-key", def("CONTROLD_TLS_KEY", ""), "server private key (env CONTROLD_TLS_KEY; default <data-dir>/server.key)")
	fs.StringVar(&c.TLSCA, "tls-ca", def("CONTROLD_TLS_CA", ""), "CA certificate that agent certificates must chain to (env CONTROLD_TLS_CA; default <data-dir>/ca.crt)")
	fs.StringVar(&c.AgentBinaryDir, "agent-binary-dir", def("CONTROLD_AGENT_BINARY_DIR", ""), "directory with prebuilt agent binaries agent-bin.exe and agent-bin and the Windows setup stub sqlaudit-agent-setup.exe (env CONTROLD_AGENT_BINARY_DIR; default <data-dir>/agent-bin)")
	fs.StringVar(&c.AdvertiseAddr, "advertise-addr", def("CONTROLD_ADVERTISE_ADDR", ""), "https://host:port that agents dial (env CONTROLD_ADVERTISE_ADDR; default derived from --grpc-addr)")
	fs.StringVar(&c.AdminTokenFile, "admin-token-file", def("CONTROLD_ADMIN_TOKEN_FILE", ""), "file with the HTTP API admin bearer token (env CONTROLD_ADMIN_TOKEN_FILE; default <data-dir>/admin.token); env CONTROLD_ADMIN_TOKEN overrides it, otherwise a token is generated there")
	rulesDefault := 30 * time.Second
	if v := getenv("CONTROLD_RULES_INTERVAL"); v != "" {
		d, err := time.ParseDuration(v)
		if err != nil {
			return Config{}, fmt.Errorf("CONTROLD_RULES_INTERVAL %q: %w", v, err)
		}
		rulesDefault = d
	}
	fs.DurationVar(&c.RulesInterval, "rules-interval", rulesDefault, "how often the alarm engine evaluates rules (env CONTROLD_RULES_INTERVAL, e.g. 30s)")
	retentionDaysDefault := 90
	if v := getenv("CONTROLD_RETENTION_DAYS"); v != "" {
		n, err := strconv.Atoi(strings.TrimSpace(v))
		if err != nil {
			return Config{}, fmt.Errorf("CONTROLD_RETENTION_DAYS %q: %w", v, err)
		}
		retentionDaysDefault = n
	}
	fs.IntVar(&c.RetentionDays, "retention-days", retentionDaysDefault, "delete audit events older than this many days; 0 keeps them forever (env CONTROLD_RETENTION_DAYS; default 90)")
	retentionIntervalDefault := time.Hour
	if v := getenv("CONTROLD_RETENTION_INTERVAL"); v != "" {
		d, err := time.ParseDuration(v)
		if err != nil {
			return Config{}, fmt.Errorf("CONTROLD_RETENTION_INTERVAL %q: %w", v, err)
		}
		retentionIntervalDefault = d
	}
	fs.DurationVar(&c.RetentionInterval, "retention-interval", retentionIntervalDefault, "how often retention deletes old events (env CONTROLD_RETENTION_INTERVAL, default 1h)")
	smtpHostDefault := def("CONTROLD_SMTP_HOST", "")
	smtpUserDefault := def("CONTROLD_SMTP_USER", "")
	smtpFromDefault := def("CONTROLD_SMTP_FROM", "")
	smtpTLSDefault := def("CONTROLD_SMTP_TLS", "")
	smtpPortDefault := 0
	if v := getenv("CONTROLD_SMTP_PORT"); v != "" {
		p, err := strconv.Atoi(strings.TrimSpace(v))
		if err != nil {
			return Config{}, fmt.Errorf("CONTROLD_SMTP_PORT %q: %w", v, err)
		}
		if p < 1 || p > 65535 {
			return Config{}, fmt.Errorf("CONTROLD_SMTP_PORT %d must be between 1 and 65535", p)
		}
		smtpPortDefault = p
	}
	fs.StringVar(&c.SMTPHost, "smtp-host", smtpHostDefault, "SMTP host used to seed the SMTP settings on first run; afterwards edit them in the UI (env CONTROLD_SMTP_HOST)")
	fs.IntVar(&c.SMTPPort, "smtp-port", smtpPortDefault, "SMTP server port (env CONTROLD_SMTP_PORT; default 587)")
	fs.StringVar(&c.SMTPUser, "smtp-user", smtpUserDefault, "SMTP username (env CONTROLD_SMTP_USER)")
	fs.StringVar(&c.SMTPPassword, "smtp-password", "", "SMTP password (env CONTROLD_SMTP_PASSWORD; never logged)")
	fs.StringVar(&c.SMTPFrom, "smtp-from", smtpFromDefault, "SMTP from address (env CONTROLD_SMTP_FROM; default --smtp-user)")
	fs.StringVar(&c.SMTPTLS, "smtp-tls", smtpTLSDefault, "SMTP TLS mode: starttls, tls or none (env CONTROLD_SMTP_TLS; default starttls)")
	fs.StringVar(&c.PublicURL, "public-url", def("CONTROLD_PUBLIC_URL", ""), "public base URL of the web console, used for incident links in alarm notifications; http or https, empty disables links (env CONTROLD_PUBLIC_URL)")
	fs.BoolVar(&c.Insecure, "insecure", false, "DEVELOPMENT ONLY: serve plaintext gRPC without mTLS or agent authentication; only allowed on loopback listen addresses (default off)")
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
	if err := ValidateHTTPConfig(c.HTTPAddr, c.HTTPTLSCert, c.HTTPTLSKey); err != nil {
		return Config{}, err
	}
	hosts, err := ParseHTTPHosts(c.HTTPHosts)
	if err != nil {
		return Config{}, err
	}
	c.HTTPHosts = strings.Join(hosts, ",")
	if c.RulesInterval <= 0 {
		return Config{}, fmt.Errorf("rules interval must be positive, got %s", c.RulesInterval)
	}
	if c.RetentionDays < 0 {
		return Config{}, fmt.Errorf("retention days must be non-negative, got %d", c.RetentionDays)
	}
	if c.RetentionInterval <= 0 {
		return Config{}, fmt.Errorf("retention interval must be positive, got %s", c.RetentionInterval)
	}
	publicURL, err := NormalizePublicURL(c.PublicURL)
	if err != nil {
		return Config{}, err
	}
	c.PublicURL = publicURL
	seenFlags := make(map[string]bool)
	fs.Visit(func(f *flag.Flag) { seenFlags[f.Name] = true })
	if !seenFlags["smtp-password"] {
		c.SMTPPassword = getenv("CONTROLD_SMTP_PASSWORD")
	}
	if seenFlags["smtp-port"] && c.SMTPPort == 0 {
		return Config{}, errors.New("smtp port must be between 1 and 65535")
	}
	smtpConfigured := c.SMTPHost != "" || c.SMTPUser != "" || c.SMTPPassword != "" ||
		c.SMTPFrom != "" || c.SMTPPort != 0 || c.SMTPTLS != ""
	if smtpConfigured {
		if c.SMTPPort == 0 {
			c.SMTPPort = 587
		}
		if c.SMTPTLS == "" {
			c.SMTPTLS = "starttls"
		}
		if c.SMTPFrom == "" {
			c.SMTPFrom = c.SMTPUser
		}
		if c.SMTPPort < 1 || c.SMTPPort > 65535 {
			return Config{}, fmt.Errorf("smtp port %d must be between 1 and 65535", c.SMTPPort)
		}
		switch c.SMTPTLS {
		case "starttls", "tls", "none":
		default:
			return Config{}, fmt.Errorf("smtp tls mode %q must be starttls, tls or none", c.SMTPTLS)
		}
	}
	if c.DataDir == "" {
		return Config{}, errors.New("data directory must not be empty")
	}
	dbFlagSet := false
	fs.Visit(func(f *flag.Flag) {
		if f.Name == "db-path" {
			dbFlagSet = true
		}
	})
	if c.DBPath == "" {
		if serviceDB && !dbFlagSet && getenv("CONTROLD_DB_PATH") == "" {
			c.DBPath = filepath.Join(c.DataDir, "controld.db")
		} else {
			return Config{}, errors.New("database path must not be empty")
		}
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
	if c.AdminTokenFile == "" {
		c.AdminTokenFile = filepath.Join(c.DataDir, "admin.token")
	}
	if c.AgentBinaryDir == "" {
		c.AgentBinaryDir = filepath.Join(c.DataDir, "agent-bin")
	}
	if c.AdvertiseAddr == "" {
		adv, err := DeriveAdvertiseAddr(c.GRPCAddr)
		if err != nil {
			return Config{}, err
		}
		c.AdvertiseAddr = adv
	}
	if err := ValidateAdvertiseAddr(c.AdvertiseAddr); err != nil {
		return Config{}, err
	}
	return c, nil
}

// NormalizePublicURL validates the optional public console URL (http or https
// with a host) and returns it without trailing slashes. Empty stays empty.
func NormalizePublicURL(raw string) (string, error) {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return "", nil
	}
	u, err := url.Parse(raw)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" {
		return "", fmt.Errorf("public url %q must be an http or https URL with a host", raw)
	}
	return strings.TrimRight(raw, "/"), nil
}

// ValidateHTTPConfig checks the HTTP API listen address and TLS pair. A
// non-loopback listener requires both TLS files; setting only one of cert/key
// is always an error.
func ValidateHTTPConfig(addr, certFile, keyFile string) error {
	httpHost, _, err := net.SplitHostPort(addr)
	if err != nil {
		return fmt.Errorf("http listen address %q must be host:port: %w", addr, err)
	}
	certSet := strings.TrimSpace(certFile) != ""
	keySet := strings.TrimSpace(keyFile) != ""
	if certSet != keySet {
		return errors.New("http tls cert and key must be configured together (--http-tls-cert/--http-tls-key)")
	}
	if !certSet && !isLoopbackHost(httpHost) {
		return errors.New("refusing to serve the admin API in plaintext on a non-loopback address; configure --http-tls-cert/--http-tls-key or bind to loopback")
	}
	return nil
}

// ValidateHTTPAddr checks that addr is a host:port bound to a loopback host.
func ValidateHTTPAddr(addr string) error {
	return ValidateHTTPConfig(addr, "", "")
}

// ParseHTTPHosts splits and validates a comma-separated list of Host header
// names/IPs. Entries are trimmed, lowercased, stripped of an optional port, and
// deduplicated; schemes and paths are rejected.
func ParseHTTPHosts(csv string) ([]string, error) {
	if strings.TrimSpace(csv) == "" {
		return nil, nil
	}
	var out []string
	seen := make(map[string]bool)
	for _, raw := range strings.Split(csv, ",") {
		entry := strings.TrimSpace(raw)
		if entry == "" {
			return nil, errors.New("http host entry must not be empty")
		}
		if strings.Contains(entry, "://") {
			return nil, fmt.Errorf("http host entry %q must not include a scheme", entry)
		}
		if strings.ContainsAny(entry, "/\\?#") {
			return nil, fmt.Errorf("http host entry %q must not include a path", entry)
		}
		if strings.ContainsAny(entry, " \t\r\n") {
			return nil, fmt.Errorf("http host entry %q must not contain whitespace", entry)
		}
		if strings.Contains(entry, "@") {
			return nil, fmt.Errorf("http host entry %q is invalid", entry)
		}
		host := entry
		switch {
		case strings.HasPrefix(entry, "["):
			if h, port, err := net.SplitHostPort(entry); err == nil {
				if err := validateHTTPHostPort(port); err != nil {
					return nil, fmt.Errorf("http host entry %q: %w", entry, err)
				}
				host = h
			} else if strings.HasSuffix(entry, "]") {
				host = entry[1 : len(entry)-1]
			} else {
				return nil, fmt.Errorf("http host entry %q is invalid", entry)
			}
		case strings.Count(entry, ":") == 1:
			h, port, err := net.SplitHostPort(entry)
			if err != nil {
				return nil, fmt.Errorf("http host entry %q is invalid: %w", entry, err)
			}
			if err := validateHTTPHostPort(port); err != nil {
				return nil, fmt.Errorf("http host entry %q: %w", entry, err)
			}
			host = h
		case strings.Count(entry, ":") > 1:
			if net.ParseIP(entry) == nil {
				return nil, fmt.Errorf("http host entry %q is invalid", entry)
			}
		}
		host = strings.TrimSpace(host)
		if host == "" {
			return nil, fmt.Errorf("http host entry %q must not be empty", raw)
		}
		if strings.Contains(host, ":") && net.ParseIP(host) == nil {
			return nil, fmt.Errorf("http host entry %q is invalid", entry)
		}
		normalized := strings.ToLower(host)
		if !seen[normalized] {
			seen[normalized] = true
			out = append(out, normalized)
		}
	}
	return out, nil
}

func validateHTTPHostPort(port string) error {
	p, err := strconv.Atoi(port)
	if err != nil || p < 1 || p > 65535 {
		return errors.New("port must be between 1 and 65535")
	}
	return nil
}

// HTTPHostList returns the validated HTTP Host allowlist entries.
func (c Config) HTTPHostList() []string {
	hosts, _ := ParseHTTPHosts(c.HTTPHosts)
	return hosts
}

// DeriveAdvertiseAddr builds https://host:port from the gRPC listen address,
// using the machine hostname when the listener binds all interfaces.
func DeriveAdvertiseAddr(grpcAddr string) (string, error) {
	host, port, err := net.SplitHostPort(grpcAddr)
	if err != nil {
		return "", fmt.Errorf("grpc listen address %q must be host:port: %w", grpcAddr, err)
	}
	if ip := net.ParseIP(host); host == "" || (ip != nil && ip.IsUnspecified()) {
		if h, err := hostname(); err == nil && h != "" {
			host = h
		} else {
			host = "localhost"
		}
	}
	return "https://" + net.JoinHostPort(host, port), nil
}

// ValidateAdvertiseAddr checks that addr is an https://host:port URL.
func ValidateAdvertiseAddr(addr string) error {
	u, err := url.Parse(addr)
	if err != nil || u.Scheme != "https" || u.Hostname() == "" {
		return fmt.Errorf("advertise address %q must be an https://host:port URL", addr)
	}
	if p, err := strconv.Atoi(u.Port()); err != nil || p < 1 || p > 65535 {
		return fmt.Errorf("advertise address %q must include a port between 1 and 65535", addr)
	}
	return nil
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
