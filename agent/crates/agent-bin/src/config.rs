//! Agent configuration. Precedence: flags > env (`SQLAUDIT_*`) > config file > defaults.
//!
//! The config file (`agent.conf`) is `KEY=VALUE` lines; see [`parse_conf`].

use agent_core::pb::Category;
use agent_core::{AuditPathSetting, Secret, SqlAuth, SqlConnection, StartFrom};
use anyhow::{bail, Context, Result};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const DEFAULT_CONTROLD_ADDR: &str = "https://127.0.0.1:50051";
const DEFAULT_TLS_CERT: &str = "client.crt";
const DEFAULT_TLS_KEY: &str = "client.key";
const DEFAULT_TLS_CA: &str = "ca.crt";
pub(crate) const DEFAULT_INSTANCE_ID: &str = "mock-instance";
const DEFAULT_BUFFER_PATH: &str = "audit-buffer.dat";
const DEFAULT_BUFFER_MAX_BYTES: u64 = 64 * 1024 * 1024;
const DEFAULT_POLL_SECONDS: u64 = 5;
const DEFAULT_SQL_HOST: &str = "localhost";
const DEFAULT_SQL_PORT: u16 = 1433;
/// File name looked up next to the executable when no config path is given.
pub const DEFAULT_CONFIG_FILE: &str = "agent.conf";

/// Key in `agent.conf` that stores the interface language (`es` or `en`).
pub const LANGUAGE_KEY: &str = "LANGUAGE";

/// Keys accepted in `agent.conf`.
const FILE_KEYS: &[&str] = &[
    LANGUAGE_KEY,
    "CONTROLD_ADDR",
    "INSTANCE_ID",
    "TLS_CERT",
    "TLS_KEY",
    "TLS_CA",
    "TLS_DOMAIN",
    "BUFFER_PATH",
    "BUFFER_MAX_MB",
    "SOURCE",
    "SQL_HOST",
    "SQL_PORT",
    "SQL_AUTH",
    "SQL_USER",
    "SQL_PASSWORD",
    "SQL_PASSWORD_ENC",
    "SQL_TRUST_CERT",
    "AUDIT_PATH",
    "AUDIT_EXCLUDE",
    "POLL_SECONDS",
    "START_FROM",
    "CATEGORIES",
];
/// Keys that exist only as flag/env overrides, not in the file.
const EXTRA_KEYS: &[&str] = &["CONFIG", "SQL_CONN", "BUFFER_MAX_BYTES"];

/// Flag name -> canonical key.
const FLAGS: &[(&str, &str)] = &[
    ("--config", "CONFIG"),
    ("--controld-addr", "CONTROLD_ADDR"),
    ("--instance-id", "INSTANCE_ID"),
    ("--buffer-path", "BUFFER_PATH"),
    ("--buffer-max-bytes", "BUFFER_MAX_BYTES"),
    ("--tls-cert", "TLS_CERT"),
    ("--tls-key", "TLS_KEY"),
    ("--tls-ca", "TLS_CA"),
    ("--tls-domain", "TLS_DOMAIN"),
    ("--source", "SOURCE"),
    ("--sql-conn", "SQL_CONN"),
    ("--sql-host", "SQL_HOST"),
    ("--sql-port", "SQL_PORT"),
    ("--sql-auth", "SQL_AUTH"),
    ("--sql-user", "SQL_USER"),
    ("--sql-trust-cert", "SQL_TRUST_CERT"),
    ("--audit-path", "AUDIT_PATH"),
    ("--audit-exclude", "AUDIT_EXCLUDE"),
    ("--poll-seconds", "POLL_SECONDS"),
    ("--start-from", "START_FROM"),
    ("--categories", "CATEGORIES"),
];

/// Which audit source feeds the pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Mock,
    SqlServer,
}

/// Runtime settings of the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub controld_addr: String,
    pub instance_id: String,
    pub buffer_path: PathBuf,
    pub buffer_max_bytes: u64,
    /// Client certificate written by `controld issue-agent`.
    pub tls_cert: PathBuf,
    /// Client private key written by `controld issue-agent`.
    pub tls_key: PathBuf,
    /// CA certificate written by `controld issue-agent`.
    pub tls_ca: PathBuf,
    /// Name checked against the server certificate SAN; the controld host when unset.
    pub tls_domain: Option<String>,
    pub source: SourceKind,
    /// How to reach SQL Server; set when `source` is `SqlServer`. Secrets are redacted in `Debug`.
    pub sql: Option<SqlConnection>,
    /// Audit paths to read: explicit patterns, or AUTO discovery (optionally
    /// excluding audit names). Required for the sqlserver source.
    pub audit_path: Option<AuditPathSetting>,
    pub poll_seconds: u64,
    pub start_from: StartFrom,
    /// Categories to collect; empty means all.
    pub categories: Vec<Category>,
}

/// Result of loading the configuration.
#[derive(Debug)]
pub struct Invocation {
    pub config: Config,
    /// `--check`: diagnose and exit instead of running.
    pub check: bool,
    /// `--discover-audits`: print the SQL Server audits as JSON and exit.
    pub discover_audits: bool,
    /// `--peek <n>`: print the next `n` mapped events without advancing the cursor.
    pub peek: Option<usize>,
    /// The config file that was loaded, if any.
    pub config_file: Option<PathBuf>,
    /// Non-fatal findings (unknown config keys).
    pub warnings: Vec<String>,
}

/// Command-line flags, keyed by canonical config key.
#[derive(Debug, Default)]
struct Flags {
    values: BTreeMap<&'static str, String>,
    check: bool,
    discover_audits: bool,
    peek: Option<usize>,
}

impl Flags {
    fn parse(args: impl IntoIterator<Item = String>) -> Result<Self> {
        let mut flags = Self::default();
        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            if flag == "--check" {
                flags.check = true;
                continue;
            }
            if flag == "--discover-audits" {
                flags.discover_audits = true;
                continue;
            }
            if flag == "--peek" {
                let n = args.next().context("missing value for --peek")?;
                let n: usize = n
                    .parse()
                    .ok()
                    .filter(|n| *n > 0)
                    .context("--peek needs a positive number of events")?;
                flags.peek = Some(n);
                continue;
            }
            let Some((_, key)) = FLAGS.iter().find(|(f, _)| *f == flag) else {
                bail!("unknown argument: {flag}");
            };
            let value = args
                .next()
                .with_context(|| format!("missing value for {flag}"))?;
            flags.values.insert(key, value);
        }
        Ok(flags)
    }
}

/// A config file read from disk: its text and the directory relative paths resolve against.
#[derive(Debug, Clone)]
pub struct FileInput {
    pub dir: PathBuf,
    pub text: String,
}

/// Parses `agent.conf` text: `KEY=VALUE` lines, `#` full-line comments, trailing
/// ` # ...` comments, blank lines ignored, optional surrounding double quotes stripped.
/// Unknown keys are returned as warnings. Malformed lines are errors.
pub fn parse_conf(text: &str) -> Result<(BTreeMap<String, String>, Vec<String>)> {
    let mut values = BTreeMap::new();
    let mut warnings = Vec::new();
    for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            bail!("config line {}: expected KEY=VALUE", i + 1);
        };
        let key = key.trim();
        if !FILE_KEYS.contains(&key) {
            warnings.push(format!("config line {}: unknown key {key}", i + 1));
            continue;
        }
        values.insert(key.to_string(), parse_value(value));
    }
    Ok((values, warnings))
}

/// `INSTANCE_ID` from the file values (the AAD of the encrypted password), else the default.
pub(crate) fn file_instance_id(values: &BTreeMap<String, String>) -> &str {
    values
        .get("INSTANCE_ID")
        .map(String::as_str)
        .filter(|v| !v.is_empty())
        .unwrap_or(DEFAULT_INSTANCE_ID)
}

/// Reads `LANGUAGE` from the config file at `path`; a missing, malformed or unreadable
/// file yields `None` so language resolution never fails startup.
pub fn read_language(path: &Path) -> Option<String> {
    let text = crate::safefs::read_plain_text(path).ok()?;
    let (values, _) = parse_conf(&text).ok()?;
    values.get(LANGUAGE_KEY).cloned()
}

fn parse_value(raw: &str) -> String {
    let v = raw.trim();
    if let Some(rest) = v.strip_prefix('"') {
        // Closing quote: the last one followed only by blank or a comment.
        if let Some(end) = rest.rfind('"') {
            let after = rest[end + 1..].trim();
            if after.is_empty() || after.starts_with('#') {
                return rest[..end].to_string();
            }
        }
    }
    let cut = [" #", "\t#"]
        .iter()
        .filter_map(|m| v.find(m))
        .min()
        .unwrap_or(v.len());
    v[..cut].trim().to_string()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    Flag,
    Env,
    File,
}

/// The three layers, highest precedence first.
struct Layers {
    flags: BTreeMap<String, String>,
    env: BTreeMap<String, String>,
    file: BTreeMap<String, String>,
    file_dir: Option<PathBuf>,
}

impl Layers {
    /// First value for any of `keys` from the highest layer that has one (within a
    /// layer, earlier keys win). An empty env or file value means "unset" and falls
    /// through to the next layer or the default; an explicit empty flag is kept so
    /// it can clear a lower layer (e.g. `--categories ""`).
    fn get(&self, keys: &[&str]) -> Option<(&str, Origin)> {
        for (map, origin) in [
            (&self.flags, Origin::Flag),
            (&self.env, Origin::Env),
            (&self.file, Origin::File),
        ] {
            for key in keys {
                if let Some(v) = map
                    .get(*key)
                    .filter(|v| origin == Origin::Flag || !v.is_empty())
                {
                    return Some((v.as_str(), origin));
                }
            }
        }
        None
    }

    fn text(&self, key: &str) -> Option<&str> {
        self.get(&[key]).map(|(v, _)| v)
    }

    /// True when a layer sets `key` to an empty value (normally treated as unset).
    fn has_empty(&self, key: &str) -> bool {
        [&self.flags, &self.env, &self.file]
            .iter()
            .any(|map| map.get(key).is_some_and(|v| v.trim().is_empty()))
    }

    /// The SQL password: a flag or env value, else the file's `SQL_PASSWORD_ENC` decrypted with
    /// the host key next to the file, else the file's plain `SQL_PASSWORD` (compatibility).
    fn sql_password(&self) -> Result<Option<String>> {
        let file_enc = self
            .file
            .get(crate::secret::ENC_KEY)
            .filter(|v| !v.is_empty());
        match (self.get(&["SQL_PASSWORD"]), file_enc, &self.file_dir) {
            (Some((v, origin)), _, _) if origin != Origin::File => Ok(Some(v.to_string())),
            (_, Some(enc), Some(dir)) => {
                let instance_id = file_instance_id(&self.file);
                crate::secret::decrypt_password(dir, instance_id, enc)
                    .map(Some)
                    .context("SQL_PASSWORD_ENC")
            }
            (plain, _, _) => Ok(plain.map(|(v, _)| v.to_string())),
        }
    }

    /// Non-blank value, if any.
    fn set(&self, key: &str) -> Option<&str> {
        self.text(key).map(str::trim).filter(|v| !v.is_empty())
    }

    /// A path setting. Values from the config file and the defaults resolve against the
    /// config file's directory; flag and env values are used as given.
    fn path(&self, key: &str, default: &str) -> PathBuf {
        let (value, origin) = match self.get(&[key]).filter(|(v, _)| !v.trim().is_empty()) {
            Some((v, o)) => (v, o),
            None => (default, Origin::File),
        };
        let p = PathBuf::from(value);
        match (&self.file_dir, origin) {
            (Some(dir), Origin::File) if p.is_relative() => dir.join(p),
            _ => p,
        }
    }

    fn number<T: std::str::FromStr>(&self, key: &str, what: &str) -> Result<Option<T>> {
        self.set(key)
            .map(|v| v.parse().map_err(|_| anyhow::anyhow!("{what}")))
            .transpose()
    }

    fn boolean(&self, key: &str) -> Result<Option<bool>> {
        match self.set(key).map(str::to_ascii_lowercase).as_deref() {
            None => Ok(None),
            Some("true") => Ok(Some(true)),
            Some("false") => Ok(Some(false)),
            Some(_) => bail!("{key} must be true or false"),
        }
    }
}

fn parse_categories(value: &str) -> Result<Vec<Category>> {
    let mut out = Vec::new();
    for name in value.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        let c = match name.to_ascii_lowercase().as_str() {
            "login" => Category::Login,
            "ddl" => Category::Ddl,
            "dml" => Category::Dml,
            "permission" => Category::Permission,
            "admin" => Category::Admin,
            other => bail!("unknown category {other}: use login, ddl, dml, permission, admin"),
        };
        if !out.contains(&c) {
            out.push(c);
        }
    }
    Ok(out)
}

/// Splits a `;`-separated setting, trimming entries and dropping repeats.
fn split_list(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in value
        .split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        if !out.iter().any(|seen| seen == part) {
            out.push(part.to_string());
        }
    }
    out
}

/// Parses `AUDIT_PATH`: one pattern, a `;` list, or `AUTO` (with `AUDIT_EXCLUDE`).
fn parse_audit_path(value: &str, exclude: &str) -> Result<AuditPathSetting> {
    let parts = split_list(value);
    if parts.is_empty() {
        bail!("AUDIT_PATH must not be empty");
    }
    if parts.iter().any(|part| part == "AUTO") {
        if parts.len() > 1 {
            bail!("AUDIT_PATH=AUTO cannot be combined with explicit patterns");
        }
        return Ok(AuditPathSetting::Auto {
            exclude: split_list(exclude),
        });
    }
    Ok(AuditPathSetting::Patterns(parts))
}

/// Checks one `agent.conf` value the way [`Config::build`] would, for editors (console,
/// `config set`). An empty value means "unset" (the default) except for `AUDIT_PATH` and
/// `INSTANCE_ID`. The password keys are not handled here: they have their own commands.
pub(crate) fn validate_field(key: &str, value: &str) -> Result<()> {
    let v = value.trim();
    if v.is_empty() && key != "AUDIT_PATH" && key != "INSTANCE_ID" {
        return if FILE_KEYS.contains(&key) {
            Ok(())
        } else {
            bail!("unknown key {key}")
        };
    }
    match key {
        "CONTROLD_ADDR" if !v.starts_with("https://") => {
            bail!("controld address must start with https:// (mTLS is mandatory)")
        }
        "INSTANCE_ID" if v.is_empty() => bail!("instance id must not be empty"),
        "BUFFER_MAX_MB" => {
            let n: u64 = v
                .parse()
                .context("buffer max size must be a positive integer")?;
            if n == 0 {
                bail!("buffer max bytes must be greater than zero");
            }
        }
        "SOURCE" if !matches!(v, "mock" | "sqlserver") => {
            bail!("source must be mock or sqlserver")
        }
        "SQL_HOST" => {
            if let Some((name, instance)) = v.split_once('\\') {
                if name.is_empty() || instance.is_empty() || instance.contains('\\') {
                    bail!("SQL_HOST must be HOST or HOST\\INSTANCE, got {v:?}");
                }
            }
        }
        "SQL_PORT" => {
            if v.parse::<u16>().ok().filter(|p| *p != 0).is_none() {
                bail!("SQL_PORT must be a port number");
            }
        }
        "SQL_AUTH" => match v {
            "sql" => {}
            "windows" if cfg!(windows) => {}
            "windows" => bail!(
                "SQL_AUTH=windows is only supported on Windows; use SQL_AUTH=sql with SQL_USER and SQL_PASSWORD"
            ),
            _ => bail!("SQL_AUTH must be windows or sql"),
        },
        "SQL_TRUST_CERT" if !matches!(v.to_ascii_lowercase().as_str(), "true" | "false") => {
            bail!("SQL_TRUST_CERT must be true or false")
        }
        "AUDIT_PATH" => {
            parse_audit_path(v, "")?;
        }
        "POLL_SECONDS" => {
            let n: u64 = v
                .parse()
                .context("poll seconds must be a positive integer")?;
            if n == 0 {
                bail!("poll seconds must be greater than zero");
            }
        }
        "START_FROM" if !matches!(v, "now" | "beginning") => {
            bail!("START_FROM must be now or beginning")
        }
        "CATEGORIES" => {
            parse_categories(v)?;
        }
        "LANGUAGE" if crate::i18n::Lang::parse(v).is_none() => {
            bail!("LANGUAGE must be es or en")
        }
        k if FILE_KEYS.contains(&k) => {}
        _ => bail!("unknown key {key}"),
    }
    Ok(())
}

/// Validates a whole `agent.conf` text (relative paths resolve against `dir`), without
/// environment or flags. Used to warn about an incomplete or inconsistent result.
pub(crate) fn validate_conf_text(text: &str, dir: &Path) -> Result<()> {
    let flags = Flags::parse(std::iter::empty::<String>())?;
    let file = FileInput {
        dir: dir.to_path_buf(),
        text: text.to_string(),
    };
    Config::build(&flags, &|_| None, Some(&file)).map(|_| ())
}

fn build_sql(l: &Layers) -> Result<SqlConnection> {
    if let Some(conn) = l.set("SQL_CONN") {
        return Ok(SqlConnection::ConnectionString(Secret::new(conn)));
    }
    let auth = match l.set("SQL_AUTH") {
        None | Some("windows") => {
            if !cfg!(windows) {
                bail!("SQL_AUTH=windows is only supported on Windows; use SQL_AUTH=sql with SQL_USER and SQL_PASSWORD");
            }
            SqlAuth::Windows
        }
        Some("sql") => {
            let (Some(user), Some(password)) = (l.set("SQL_USER"), l.sql_password()?) else {
                bail!("SQL_USER and SQL_PASSWORD are required when SQL_AUTH=sql");
            };
            if password.is_empty() {
                bail!("SQL_USER and SQL_PASSWORD are required when SQL_AUTH=sql");
            }
            SqlAuth::Sql {
                user: user.to_string(),
                password: Secret::new(password),
            }
        }
        Some(_) => bail!("SQL_AUTH must be windows or sql"),
    };
    let explicit_port = l.number::<u16>("SQL_PORT", "SQL_PORT must be a port number")?;
    let port = explicit_port.unwrap_or(DEFAULT_SQL_PORT);
    if port == 0 {
        bail!("SQL_PORT must be a port number");
    }
    let host = l.set("SQL_HOST").unwrap_or(DEFAULT_SQL_HOST);
    let host = match host.split_once('\\') {
        // HOST\INSTANCE: the agent does not use the SQL Browser (UDP), so the instance
        // is reached by its own TCP port, which must be given.
        Some((name, instance)) => {
            if name.is_empty() || instance.is_empty() || instance.contains('\\') {
                bail!("SQL_HOST must be HOST or HOST\\INSTANCE, got {host:?}");
            }
            if explicit_port.is_none() {
                bail!(
                    "SQL_HOST {host:?} is a named instance: set SQL_PORT to the TCP port of \
                     that instance (the SQL Browser is not used)"
                );
            }
            name
        }
        None => host,
    };
    Ok(SqlConnection::Direct {
        host: host.to_string(),
        port,
        auth,
        trust_cert: l.boolean("SQL_TRUST_CERT")?.unwrap_or(false),
    })
}

impl Config {
    /// Merges flags, env and the optional config file into a validated [`Invocation`].
    /// `env` looks up an environment variable.
    fn build(
        flags: &Flags,
        env: &dyn Fn(&str) -> Option<String>,
        file: Option<&FileInput>,
    ) -> Result<Invocation> {
        let (file_values, warnings) = match file {
            Some(f) => parse_conf(&f.text)?,
            None => (BTreeMap::new(), Vec::new()),
        };
        let layers = Layers {
            flags: flags
                .values
                .iter()
                .map(|(k, v)| ((*k).to_string(), v.clone()))
                .collect(),
            env: FILE_KEYS
                .iter()
                .chain(EXTRA_KEYS)
                .filter_map(|k| env(&format!("SQLAUDIT_{k}")).map(|v| ((*k).to_string(), v)))
                .collect(),
            file: file_values,
            file_dir: file.map(|f| f.dir.clone()),
        };
        let l = &layers;

        let instance_id = l.text("INSTANCE_ID").unwrap_or(DEFAULT_INSTANCE_ID);
        if instance_id.trim().is_empty() {
            bail!("instance id must not be empty");
        }
        let buffer_max_bytes = match l.get(&["BUFFER_MAX_BYTES", "BUFFER_MAX_MB"]) {
            None => DEFAULT_BUFFER_MAX_BYTES,
            Some((v, _)) => {
                let in_mb = l.get(&["BUFFER_MAX_BYTES"]).map(|(b, _)| b) != Some(v);
                let n: u64 = v
                    .trim()
                    .parse()
                    .context("buffer max size must be a positive integer")?;
                if in_mb {
                    n.checked_mul(1024 * 1024)
                        .context("buffer max size is too large")?
                } else {
                    n
                }
            }
        };
        if buffer_max_bytes == 0 {
            bail!("buffer max bytes must be greater than zero");
        }
        let controld_addr = l.text("CONTROLD_ADDR").unwrap_or(DEFAULT_CONTROLD_ADDR);
        if !controld_addr.starts_with("https://") {
            bail!("controld address must start with https:// (mTLS is mandatory)");
        }
        let source = match l.text("SOURCE") {
            None | Some("mock") => SourceKind::Mock,
            Some("sqlserver") => SourceKind::SqlServer,
            Some(_) => bail!("source must be mock or sqlserver"),
        };
        let audit_path = match l.get(&["AUDIT_PATH"]) {
            Some((value, _)) => Some(parse_audit_path(
                value,
                l.text("AUDIT_EXCLUDE").unwrap_or_default(),
            )?),
            None if l.has_empty("AUDIT_PATH") => bail!("AUDIT_PATH must not be empty"),
            None => None,
        };
        let sql = if source == SourceKind::SqlServer || flags.discover_audits {
            if source == SourceKind::SqlServer && audit_path.is_none() && !flags.discover_audits {
                bail!("AUDIT_PATH (--audit-path) is required for the sqlserver source");
            }
            Some(build_sql(l)?)
        } else {
            None
        };
        let poll_seconds = l
            .number("POLL_SECONDS", "poll seconds must be a positive integer")?
            .unwrap_or(DEFAULT_POLL_SECONDS);
        if poll_seconds == 0 {
            bail!("poll seconds must be greater than zero");
        }
        let start_from = match l.set("START_FROM") {
            None | Some("now") => StartFrom::Now,
            Some("beginning") => StartFrom::Beginning,
            Some(_) => bail!("START_FROM must be now or beginning"),
        };
        let categories = parse_categories(l.text("CATEGORIES").unwrap_or_default())?;

        Ok(Invocation {
            config: Self {
                controld_addr: controld_addr.to_string(),
                instance_id: instance_id.to_string(),
                buffer_path: l.path("BUFFER_PATH", DEFAULT_BUFFER_PATH),
                buffer_max_bytes,
                tls_cert: l.path("TLS_CERT", DEFAULT_TLS_CERT),
                tls_key: l.path("TLS_KEY", DEFAULT_TLS_KEY),
                tls_ca: l.path("TLS_CA", DEFAULT_TLS_CA),
                tls_domain: l.set("TLS_DOMAIN").map(str::to_string),
                source,
                sql,
                audit_path,
                poll_seconds,
                start_from,
                categories,
            },
            check: flags.check,
            discover_audits: flags.discover_audits,
            peek: flags.peek,
            config_file: None,
            warnings,
        })
    }
}

/// The agent data directory derived from a buffer path: where the buffer,
/// exclusions, order ledger and staged updates live.
pub fn data_dir_of_buffer(buffer_path: &Path) -> PathBuf {
    buffer_path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

fn early_flag_values(args: &[String]) -> (Option<String>, Option<String>) {
    let (mut config, mut buffer) = (None, None);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--check" || arg == "--discover-audits" {
            continue;
        }
        if arg == "--peek" {
            let _ = args.next();
            continue;
        }
        let Some((_, key)) = FLAGS.iter().find(|(flag, _)| *flag == arg) else {
            continue;
        };
        let Some(value) = args.next() else {
            break;
        };
        match *key {
            "CONFIG" => config = Some(value.clone()),
            "BUFFER_PATH" => buffer = Some(value.clone()),
            _ => {}
        }
    }
    (config, buffer)
}

/// `BUFFER_PATH` from a config file without requiring the rest of it to validate.
fn early_file_buffer_path(path: &Path) -> Option<String> {
    let text = crate::safefs::read_plain_text(path).ok()?;
    let mut found = None;
    for raw in text.trim_start_matches('\u{feff}').lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() == "BUFFER_PATH" {
            found = Some(parse_value(value));
        }
    }
    found
}

/// Derives the data directory needed by the startup update rollback before the
/// full configuration is validated.
///
/// Resolves `BUFFER_PATH` with the same precedence and path rules as
/// [`Config::build`] (flags > env > file > default, file/default relative to the
/// config file directory), tolerating invalid arguments and malformed or
/// unreadable config lines. When the config cannot be read it falls back to the
/// default buffer next to that config path, which is what a valid run with the
/// same path would have used.
pub fn early_data_dir(
    args: &[String],
    env: impl Fn(&str) -> Option<String>,
    exe_dir: Option<&Path>,
) -> PathBuf {
    let (config_flag, buffer_flag) = early_flag_values(args);
    let explicit = config_flag
        .or_else(|| env("SQLAUDIT_CONFIG"))
        .filter(|path| !path.trim().is_empty())
        .map(PathBuf::from);
    let path = explicit.or_else(|| {
        exe_dir
            .map(|dir| dir.join(DEFAULT_CONFIG_FILE))
            .filter(|path| path.is_file())
    });
    let file_dir = path.as_ref().map(|path| {
        path.parent()
            .filter(|dir| !dir.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
    });
    let file_buffer = path.as_deref().and_then(early_file_buffer_path);
    let buffer_flag = buffer_flag.filter(|value| !value.trim().is_empty());
    let env_buffer = env("SQLAUDIT_BUFFER_PATH").filter(|value| !value.trim().is_empty());
    let file_buffer = file_buffer.filter(|value| !value.trim().is_empty());
    let (value, from_file) = if let Some(value) = buffer_flag {
        (value, false)
    } else if let Some(value) = env_buffer {
        (value, false)
    } else if let Some(value) = file_buffer {
        (value, true)
    } else {
        (DEFAULT_BUFFER_PATH.to_string(), true)
    };
    let buffer = PathBuf::from(value);
    let buffer = match (&file_dir, from_file) {
        (Some(dir), true) if buffer.is_relative() => dir.join(buffer),
        _ => buffer,
    };
    data_dir_of_buffer(&buffer)
}

/// Loads the configuration from `args` (without the program name), the environment and
/// the config file: `--config`, else `SQLAUDIT_CONFIG`, else `agent.conf` in
/// `exe_dir` when it exists. Flags: see `FLAGS` plus `--check`. Env: `SQLAUDIT_<KEY>`.
/// mTLS is mandatory; there is no plaintext option.
pub fn load(
    args: impl IntoIterator<Item = String>,
    env: impl Fn(&str) -> Option<String>,
    exe_dir: Option<&Path>,
) -> Result<Invocation> {
    let flags = Flags::parse(args)?;
    let explicit = flags
        .values
        .get("CONFIG")
        .cloned()
        .or_else(|| env("SQLAUDIT_CONFIG"))
        .filter(|p| !p.trim().is_empty())
        .map(PathBuf::from);
    let path = explicit.or_else(|| {
        exe_dir
            .map(|d| d.join(DEFAULT_CONFIG_FILE))
            .filter(|p| p.is_file())
    });
    let file = match &path {
        Some(p) => {
            let text = crate::safefs::read_plain_text(p)
                .with_context(|| format!("reading config file {}", p.display()))?;
            let dir = p
                .parent()
                .filter(|d| !d.as_os_str().is_empty())
                .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
            Some(FileInput { dir, text })
        }
        None => None,
    };
    let mut inv = Config::build(&flags, &env, file.as_ref())?;
    inv.config_file = path;
    Ok(inv)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(
        args: &[&str],
        env: &[(&str, &str)],
        file: Option<(&str, &str)>,
    ) -> Result<Invocation> {
        let flags = Flags::parse(args.iter().map(ToString::to_string))?;
        let env = |k: &str| {
            env.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_string())
        };
        let file = file.map(|(dir, text)| FileInput {
            dir: PathBuf::from(dir),
            text: text.to_string(),
        });
        Config::build(&flags, &env, file.as_ref())
    }

    fn parse(args: &[&str], env: &[(&str, &str)]) -> Result<Config> {
        build(args, env, None).map(|i| i.config)
    }

    fn from_file(text: &str) -> Result<Config> {
        build(&[], &[], Some(("/cfg", text))).map(|i| i.config)
    }

    #[test]
    fn audit_path_parses_single_list_auto_exclude_and_trimming() {
        assert_eq!(
            parse_audit_path(" C:\\a\\*.sqlaudit ", "").unwrap(),
            AuditPathSetting::Patterns(vec!["C:\\a\\*.sqlaudit".into()])
        );
        assert_eq!(
            parse_audit_path(
                "C:\\a\\*.sqlaudit; D:\\b\\*.sqlaudit ;C:\\a\\*.sqlaudit;",
                ""
            )
            .unwrap(),
            AuditPathSetting::Patterns(vec![
                "C:\\a\\*.sqlaudit".into(),
                "D:\\b\\*.sqlaudit".into()
            ])
        );
        assert_eq!(
            parse_audit_path("AUTO", "").unwrap(),
            AuditPathSetting::Auto { exclude: vec![] }
        );
        assert_eq!(
            parse_audit_path("AUTO", " A ; B;A ").unwrap(),
            AuditPathSetting::Auto {
                exclude: vec!["A".into(), "B".into()]
            }
        );
        assert!(parse_audit_path("", "").is_err());
        assert!(parse_audit_path("   ", "").is_err());
        assert!(parse_audit_path("AUTO;C:\\a\\*.sqlaudit", "").is_err());
    }

    #[test]
    fn audit_path_accepts_posix_patterns_for_sql_server_on_linux() {
        assert_eq!(
            parse_audit_path(" /var/opt/mssql/audit/*.sqlaudit ; /data/a/*.sqlaudit", "").unwrap(),
            AuditPathSetting::Patterns(vec![
                "/var/opt/mssql/audit/*.sqlaudit".into(),
                "/data/a/*.sqlaudit".into()
            ])
        );
    }

    #[test]
    fn audit_path_configures_single_list_auto_and_exclude() {
        let base = ["--source", "sqlserver", "--sql-conn", "Server=h"];
        let with = |extra: &[&str]| {
            let mut args = base.to_vec();
            args.extend_from_slice(extra);
            parse(&args, &[]).unwrap().audit_path.unwrap()
        };
        assert_eq!(
            with(&["--audit-path", "C:\\a\\*.sqlaudit"]),
            AuditPathSetting::Patterns(vec!["C:\\a\\*.sqlaudit".into()])
        );
        assert_eq!(
            with(&["--audit-path", "C:\\a\\*.sqlaudit;D:\\b\\*.sqlaudit"]),
            AuditPathSetting::Patterns(vec![
                "C:\\a\\*.sqlaudit".into(),
                "D:\\b\\*.sqlaudit".into()
            ])
        );
        assert_eq!(
            with(&["--audit-path", "AUTO"]),
            AuditPathSetting::Auto { exclude: vec![] }
        );
        assert_eq!(
            with(&["--audit-path", "AUTO", "--audit-exclude", "A;B"]),
            AuditPathSetting::Auto {
                exclude: vec!["A".into(), "B".into()]
            }
        );
        // AUDIT_EXCLUDE is applied only in AUTO mode.
        assert_eq!(
            with(&["--audit-path", "C:\\a\\*.sqlaudit", "--audit-exclude", "A"]),
            AuditPathSetting::Patterns(vec!["C:\\a\\*.sqlaudit".into()])
        );
        // The file accepts both keys without an unknown-key warning.
        let inv = build(
            &[],
            &[],
            Some((
                "/cfg",
                "SOURCE=sqlserver\nSQL_AUTH=sql\nSQL_USER=u\nSQL_PASSWORD=p\nAUDIT_PATH=AUTO\nAUDIT_EXCLUDE=A\n",
            )),
        )
        .unwrap();
        assert_eq!(
            inv.config.audit_path,
            Some(AuditPathSetting::Auto {
                exclude: vec!["A".into()]
            })
        );
        assert!(inv.warnings.is_empty(), "{:?}", inv.warnings);
    }

    #[test]
    fn empty_audit_path_is_rejected() {
        for value in ["", "   ", "; ;"] {
            let args = [
                "--source",
                "sqlserver",
                "--sql-conn",
                "Server=h",
                "--audit-path",
                value,
            ];
            assert!(parse(&args, &[]).is_err(), "{value:?} was accepted");
        }
        assert!(from_file(
            "SOURCE=sqlserver\nSQL_AUTH=sql\nSQL_USER=u\nSQL_PASSWORD=p\nAUDIT_PATH=\n"
        )
        .is_err());
        assert!(parse(
            &[
                "--source",
                "sqlserver",
                "--sql-conn",
                "Server=h",
                "--audit-path",
                "AUTO;C:\\a\\*.sqlaudit"
            ],
            &[]
        )
        .is_err());
    }

    #[test]
    fn discover_audits_needs_sql_but_no_audit_path() {
        let inv = build(&["--discover-audits", "--sql-conn", "Server=h"], &[], None).unwrap();
        assert!(inv.discover_audits);
        assert_eq!(inv.config.audit_path, None);
        assert!(inv.config.sql.is_some());
        // Without the flag the sqlserver source still requires a path.
        assert!(build(
            &["--source", "sqlserver", "--sql-conn", "Server=h"],
            &[],
            None
        )
        .is_err());
    }

    #[test]
    fn defaults() {
        let c = parse(&[], &[]).unwrap();
        assert_eq!(c.controld_addr, "https://127.0.0.1:50051");
        assert_eq!(c.tls_cert, PathBuf::from("client.crt"));
        assert_eq!(c.tls_key, PathBuf::from("client.key"));
        assert_eq!(c.tls_ca, PathBuf::from("ca.crt"));
        assert_eq!(c.tls_domain, None);
        assert_eq!(c.instance_id, "mock-instance");
        assert_eq!(c.buffer_max_bytes, 64 * 1024 * 1024);
        assert_eq!(c.source, SourceKind::Mock);
        assert_eq!(c.sql, None);
        assert_eq!(c.poll_seconds, 5);
        assert_eq!(c.start_from, StartFrom::Now);
        assert!(c.categories.is_empty());
    }

    #[test]
    fn conf_parses_comments_quotes_and_blank_lines() {
        let (v, w) = parse_conf(
            "\u{feff}# full line\n\nINSTANCE_ID=prod-1  # trailing\nSQL_PASSWORD=\"p w#d\" # why\nTLS_CA = \"ca.crt\"\nAUDIT_PATH=C:\\a#b\\*.sqlaudit\nTLS_DOMAIN=\n",
        )
        .unwrap();
        assert!(w.is_empty());
        assert_eq!(v["INSTANCE_ID"], "prod-1");
        assert_eq!(v["SQL_PASSWORD"], "p w#d");
        assert_eq!(v["TLS_CA"], "ca.crt");
        assert_eq!(v["AUDIT_PATH"], "C:\\a#b\\*.sqlaudit");
        assert_eq!(v["TLS_DOMAIN"], "");
    }

    #[test]
    fn conf_unknown_keys_warn_and_malformed_lines_fail() {
        let (v, w) = parse_conf("FOO=1\nINSTANCE_ID=x\n").unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("unknown key FOO"), "{w:?}");
        assert!(parse_conf("no equals sign\n").is_err());
        let inv = build(&[], &[], Some(("/cfg", "FOO=1\n"))).unwrap();
        assert_eq!(inv.warnings.len(), 1);
    }

    #[test]
    fn file_values_apply_and_relative_paths_resolve_against_its_dir() {
        let c = from_file(
            "INSTANCE_ID=srv\nTLS_CERT=certs/a.crt\nTLS_KEY=/abs/a.key\nBUFFER_PATH=buf.dat\nBUFFER_MAX_MB=2\nPOLL_SECONDS=9\nTLS_DOMAIN=ctl.local\n",
        )
        .unwrap();
        assert_eq!(c.instance_id, "srv");
        assert_eq!(c.tls_cert, Path::new("/cfg").join("certs/a.crt"));
        assert_eq!(c.tls_key, PathBuf::from("/abs/a.key"));
        assert_eq!(c.buffer_path, Path::new("/cfg").join("buf.dat"));
        // Unset TLS paths default to the config directory too.
        assert_eq!(c.tls_ca, Path::new("/cfg").join("ca.crt"));
        assert_eq!(c.buffer_max_bytes, 2 * 1024 * 1024);
        assert_eq!(c.poll_seconds, 9);
        assert_eq!(c.tls_domain.as_deref(), Some("ctl.local"));
    }

    #[test]
    fn precedence_is_flags_then_env_then_file() {
        let file = Some((
            "/cfg",
            "INSTANCE_ID=file\nCONTROLD_ADDR=https://file:1\nPOLL_SECONDS=7\nTLS_CERT=f.crt\n",
        ));
        let env = [
            ("SQLAUDIT_INSTANCE_ID", "env"),
            ("SQLAUDIT_CONTROLD_ADDR", "https://env:1"),
        ];
        let c = build(&["--instance-id", "flag"], &env, file)
            .unwrap()
            .config;
        assert_eq!(c.instance_id, "flag");
        assert_eq!(c.controld_addr, "https://env:1");
        assert_eq!(c.poll_seconds, 7);
        // Flag and env paths are not rebased onto the config dir.
        let c = build(&["--tls-cert", "rel.crt"], &[], file).unwrap().config;
        assert_eq!(c.tls_cert, PathBuf::from("rel.crt"));
        let c = build(&[], &[("SQLAUDIT_TLS_CERT", "env.crt")], file)
            .unwrap()
            .config;
        assert_eq!(c.tls_cert, PathBuf::from("env.crt"));
    }

    #[test]
    fn buffer_size_flag_in_bytes_beats_file_megabytes() {
        let file = Some(("/cfg", "BUFFER_MAX_MB=5\n"));
        let c = build(&["--buffer-max-bytes", "10"], &[], file)
            .unwrap()
            .config;
        assert_eq!(c.buffer_max_bytes, 10);
        let c = build(&[], &[], file).unwrap().config;
        assert_eq!(c.buffer_max_bytes, 5 * 1024 * 1024);
    }

    #[test]
    fn empty_values_fall_through_to_lower_layers_and_defaults() {
        let c = from_file("BUFFER_MAX_MB=\nPOLL_SECONDS=\nSQL_PORT=\n").unwrap();
        assert_eq!(c.buffer_max_bytes, 64 * 1024 * 1024);
        assert_eq!(c.poll_seconds, 5);
        let c = from_file(
            "SOURCE=sqlserver\nAUDIT_PATH=a\nSQL_AUTH=sql\nSQL_USER=u\nSQL_PASSWORD=p\nSQL_PORT=\n",
        )
        .unwrap();
        assert!(matches!(
            c.sql,
            Some(SqlConnection::Direct { port: 1433, .. })
        ));
        // Empty env falls through to the file value.
        let file = Some(("/cfg", "BUFFER_MAX_MB=3\nPOLL_SECONDS=8\n"));
        let env = [
            ("SQLAUDIT_BUFFER_MAX_MB", ""),
            ("SQLAUDIT_POLL_SECONDS", ""),
        ];
        let c = build(&[], &env, file).unwrap().config;
        assert_eq!(c.buffer_max_bytes, 3 * 1024 * 1024);
        assert_eq!(c.poll_seconds, 8);
        // Empty env alone means default.
        let c = parse(&[], &env).unwrap();
        assert_eq!(c.buffer_max_bytes, 64 * 1024 * 1024);
        assert_eq!(c.poll_seconds, 5);
    }

    #[test]
    fn password_hash_without_space_is_kept_and_quotes_are_stripped() {
        let (v, _) =
            parse_conf("SQL_PASSWORD=ab#cd\nSQL_USER=\"  x #y \"\nSQL_HOST=\"\"h\"\"\n").unwrap();
        assert_eq!(v["SQL_PASSWORD"], "ab#cd");
        assert_eq!(v["SQL_USER"], "  x #y ");
        assert_eq!(v["SQL_HOST"], "\"h\"");
    }

    #[test]
    fn sql_source_from_file_builds_direct_connection() {
        let c = from_file(
            "SOURCE=sqlserver\nSQL_HOST=db1\nSQL_PORT=14330\nSQL_AUTH=sql\nSQL_USER=audit\nSQL_PASSWORD=hunter2\nSQL_TRUST_CERT=true\nAUDIT_PATH=C:\\a\\*.sqlaudit\nSTART_FROM=beginning\nCATEGORIES=login, DDL,login\n",
        )
        .unwrap();
        assert_eq!(c.source, SourceKind::SqlServer);
        assert_eq!(
            c.sql,
            Some(SqlConnection::Direct {
                host: "db1".into(),
                port: 14330,
                auth: SqlAuth::Sql {
                    user: "audit".into(),
                    password: Secret::new("hunter2"),
                },
                trust_cert: true,
            })
        );
        assert_eq!(c.start_from, StartFrom::Beginning);
        assert_eq!(c.categories, vec![Category::Login, Category::Ddl]);
        assert!(!format!("{c:?}").contains("hunter2"));
    }

    #[test]
    fn named_instance_host_connects_by_its_explicit_port() {
        let conf = |host: &str, port: &str| {
            from_file(&format!(
                "SOURCE=sqlserver\nSQL_HOST={host}\nSQL_PORT={port}\nSQL_AUTH=sql\nSQL_USER=u\nSQL_PASSWORD=p\nAUDIT_PATH=C:\\a\\*.sqlaudit\n"
            ))
        };
        let c = conf("DB01\\INST1", "50123").unwrap();
        match c.sql {
            Some(SqlConnection::Direct { host, port, .. }) => {
                assert_eq!((host.as_str(), port), ("DB01", 50123));
            }
            other => panic!("{other:?}"),
        }
        // The instance name is only a label without the SQL Browser: the port is required.
        let e = from_file(
            "SOURCE=sqlserver\nSQL_HOST=DB01\\INST1\nSQL_AUTH=sql\nSQL_USER=u\nSQL_PASSWORD=p\nAUDIT_PATH=C:\\a\\*.sqlaudit\n",
        )
        .unwrap_err();
        assert!(
            e.to_string().contains("named instance") && e.to_string().contains("SQL_PORT"),
            "{e}"
        );
        for bad in ["\\INST1", "DB01\\", "DB01\\A\\B"] {
            let e = conf(bad, "50123").unwrap_err().to_string();
            assert!(e.contains("SQL_HOST"), "{bad}: {e}");
        }
        // A plain host keeps the default port and is unchanged.
        let c = from_file(
            "SOURCE=sqlserver\nSQL_HOST=db1\nSQL_AUTH=sql\nSQL_USER=u\nSQL_PASSWORD=p\nAUDIT_PATH=C:\\a\\*.sqlaudit\n",
        )
        .unwrap();
        assert!(matches!(
            c.sql,
            Some(SqlConnection::Direct { ref host, port: 1433, .. }) if host == "db1"
        ));
    }

    #[test]
    fn sql_conn_override_wins_over_direct_settings() {
        let c = build(
            &[
                "--source",
                "sqlserver",
                "--audit-path",
                "p",
                "--sql-conn",
                "Server=h;Password=hunter2",
            ],
            &[],
            Some(("/cfg", "SQL_AUTH=sql\nSQL_USER=a\nSQL_PASSWORD=b\n")),
        )
        .unwrap()
        .config;
        assert_eq!(
            c.sql,
            Some(SqlConnection::ConnectionString(Secret::new(
                "Server=h;Password=hunter2"
            )))
        );
        assert!(!format!("{c:?}").contains("hunter2"));
    }

    #[test]
    fn sql_defaults_to_windows_auth_on_localhost() {
        let r = parse(&["--source", "sqlserver", "--audit-path", "p"], &[]);
        if cfg!(windows) {
            assert_eq!(
                r.unwrap().sql,
                Some(SqlConnection::Direct {
                    host: "localhost".into(),
                    port: 1433,
                    auth: SqlAuth::Windows,
                    trust_cert: false,
                })
            );
        } else {
            let e = r.unwrap_err().to_string();
            assert!(e.contains("only supported on Windows"), "{e}");
        }
    }

    #[test]
    fn sql_settings_are_validated() {
        let base = ["--source", "sqlserver", "--audit-path", "p"];
        let with = |extra: &[&str]| {
            let mut a = base.to_vec();
            a.extend_from_slice(extra);
            parse(&a, &[])
        };
        assert!(with(&["--sql-auth", "sql"]).is_err());
        assert!(with(&["--sql-auth", "sql", "--sql-user", "u"]).is_err());
        assert!(with(&["--sql-auth", "kerberos"]).is_err());
        let sql = ["--sql-auth", "sql", "--sql-user", "u"];
        let pw = [("SQLAUDIT_SQL_PASSWORD", "p")];
        let mut a = base.to_vec();
        a.extend_from_slice(&sql);
        assert!(parse(&a, &pw).is_ok());
        a.extend_from_slice(&["--sql-port", "0"]);
        assert!(parse(&a, &pw).is_err());
        let mut a = base.to_vec();
        a.extend_from_slice(&sql);
        a.extend_from_slice(&["--sql-trust-cert", "maybe"]);
        assert!(parse(&a, &pw).is_err());
        assert!(parse(
            &["--source", "sqlserver"],
            &[("SQLAUDIT_SQL_CONN", "Server=h")]
        )
        .is_err());
        assert!(parse(&["--source", "oracle"], &[]).is_err());
        assert!(parse(&["--start-from", "yesterday"], &[]).is_err());
        assert!(parse(&["--categories", "login,bogus"], &[]).is_err());
    }

    #[test]
    fn categories_empty_means_all_and_flag_can_clear_file_value() {
        let file = Some(("/cfg", "CATEGORIES=login\n"));
        assert_eq!(
            build(&[], &[], file).unwrap().config.categories,
            vec![Category::Login]
        );
        assert!(build(&["--categories", ""], &[], file)
            .unwrap()
            .config
            .categories
            .is_empty());
    }

    #[test]
    fn mock_source_ignores_sql_settings() {
        let c = parse(&[], &[("SQLAUDIT_SQL_AUTH", "windows")]).unwrap();
        assert_eq!(c.sql, None);
    }

    #[test]
    fn flags_override_env() {
        let c = parse(
            &["--instance-id", "from-flag", "--buffer-max-bytes", "10"],
            &[
                ("SQLAUDIT_INSTANCE_ID", "from-env"),
                ("SQLAUDIT_CONTROLD_ADDR", "https://h:1"),
            ],
        )
        .unwrap();
        assert_eq!(c.instance_id, "from-flag");
        assert_eq!(c.controld_addr, "https://h:1");
        assert_eq!(c.buffer_max_bytes, 10);
    }

    #[test]
    fn plaintext_controld_address_is_rejected() {
        assert!(parse(&["--controld-addr", "http://127.0.0.1:1"], &[]).is_err());
        assert!(parse(&["--controld-addr", "127.0.0.1:1"], &[]).is_err());
        assert!(parse(&[], &[("SQLAUDIT_CONTROLD_ADDR", "http://h:1")]).is_err());
        assert!(from_file("CONTROLD_ADDR=http://h:1\n").is_err());
    }

    #[test]
    fn invalid_input_is_rejected() {
        assert!(parse(&["--nope"], &[]).is_err());
        assert!(parse(&["--instance-id"], &[]).is_err());
        assert!(parse(&["--instance-id", " "], &[]).is_err());
        assert!(parse(&["--buffer-max-bytes", "abc"], &[]).is_err());
        assert!(parse(&["--buffer-max-bytes", "0"], &[]).is_err());
        assert!(parse(&["--poll-seconds", "0"], &[]).is_err());
        assert!(parse(&["--poll-seconds", "x"], &[]).is_err());
    }

    #[test]
    fn peek_flag_needs_a_positive_number() {
        assert_eq!(build(&["--peek", "7"], &[], None).unwrap().peek, Some(7));
        assert_eq!(build(&[], &[], None).unwrap().peek, None);
        assert!(build(&["--peek", "0"], &[], None).is_err());
        assert!(build(&["--peek", "x"], &[], None).is_err());
        assert!(build(&["--peek"], &[], None).is_err());
    }

    #[test]
    fn check_flag_is_recorded() {
        assert!(build(&["--check"], &[], None).unwrap().check);
        assert!(!build(&[], &[], None).unwrap().check);
    }

    #[test]
    fn load_reads_explicit_env_and_adjacent_config_files() {
        let dir = std::env::temp_dir().join(format!("sqlaudit-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let conf = dir.join("my.conf");
        std::fs::write(&conf, "INSTANCE_ID=from-file\nTLS_CA=ca.pem\n").unwrap();
        let none = |_: &str| None;
        let args = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();

        let i = load(args(&["--config", conf.to_str().unwrap()]), none, None).unwrap();
        assert_eq!(i.config.instance_id, "from-file");
        assert_eq!(i.config.tls_ca, dir.join("ca.pem"));
        assert_eq!(i.config_file.as_deref(), Some(conf.as_path()));

        let env = |k: &str| (k == "SQLAUDIT_CONFIG").then(|| conf.to_str().unwrap().to_string());
        assert_eq!(
            load(args(&[]), env, None).unwrap().config.instance_id,
            "from-file"
        );

        // agent.conf next to the executable is picked up; none means defaults.
        assert!(load(args(&[]), none, Some(&dir))
            .unwrap()
            .config_file
            .is_none());
        std::fs::copy(&conf, dir.join(DEFAULT_CONFIG_FILE)).unwrap();
        let i = load(args(&[]), none, Some(&dir)).unwrap();
        assert_eq!(i.config.instance_id, "from-file");

        // An explicit path that does not exist is an error.
        assert!(load(
            args(&["--config", dir.join("nope").to_str().unwrap()]),
            none,
            None
        )
        .is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn sql_conf(password_line: &str) -> String {
        format!("SOURCE=sqlserver\nINSTANCE_ID=prod-1\nSQL_AUTH=sql\nSQL_USER=u\n{password_line}\nAUDIT_PATH=/a/*.sqlaudit\n")
    }

    fn password_of(c: &Config) -> String {
        match &c.sql {
            Some(SqlConnection::Direct {
                auth: SqlAuth::Sql { password, .. },
                ..
            }) => password.expose().to_string(),
            other => panic!("unexpected {other:?}"),
        }
    }

    fn enc_conf(dir: &Path, plain: &str) -> String {
        crate::secret::rewrite_conf_text(&sql_conf(&format!("SQL_PASSWORD={plain}")), dir).unwrap()
    }

    fn build_in(dir: &Path, text: &str, env: &[(&str, &str)]) -> Result<Config> {
        build(&[], env, Some((dir.to_str().unwrap(), text))).map(|i| i.config)
    }

    #[test]
    fn encrypted_password_is_decrypted_at_load_and_never_displayed() {
        let dir = tempfile::tempdir().unwrap();
        let text = enc_conf(dir.path(), "hunter2");
        assert!(!text.contains("hunter2"));
        let c = build_in(dir.path(), &text, &[]).unwrap();
        assert_eq!(password_of(&c), "hunter2");
        assert!(!format!("{c:?}").contains("hunter2"));
    }

    #[test]
    fn plain_password_still_works_and_env_overrides_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let c = build_in(dir.path(), &sql_conf("SQL_PASSWORD=plain1"), &[]).unwrap();
        assert_eq!(password_of(&c), "plain1");
        // An encrypted value that cannot be decrypted is not touched when a higher layer
        // supplies the password.
        let c = build_in(
            dir.path(),
            &sql_conf("SQL_PASSWORD_ENC=v1:AAAA"),
            &[("SQLAUDIT_SQL_PASSWORD", "fromenv")],
        )
        .unwrap();
        assert_eq!(password_of(&c), "fromenv");
    }

    #[test]
    fn encrypted_password_wins_over_a_plain_line_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let text = format!("{}SQL_PASSWORD=stale\n", enc_conf(dir.path(), "good"));
        assert_eq!(
            password_of(&build_in(dir.path(), &text, &[]).unwrap()),
            "good"
        );
    }

    #[test]
    fn missing_key_fails_at_load_without_leaking_the_value_or_key_bytes() {
        let with_key = tempfile::tempdir().unwrap();
        let text = enc_conf(with_key.path(), "hunter2");
        let enc = text
            .lines()
            .find_map(|l| l.strip_prefix("SQL_PASSWORD_ENC="))
            .unwrap()
            .to_string();
        let key = std::fs::read(with_key.path().join(agent_core::KEY_FILE_NAME)).unwrap();
        let without_key = tempfile::tempdir().unwrap();
        let e = format!(
            "{:#}",
            build_in(without_key.path(), &text, &[]).unwrap_err()
        );
        assert!(
            e.contains("SQL_PASSWORD_ENC") && e.contains("key file"),
            "{e}"
        );
        let leaks = [
            enc.clone(),
            enc.trim_start_matches("v1:").to_string(),
            "hunter2".to_string(),
            key.iter().map(|b| format!("{b:02x}")).collect::<String>(),
            format!("{key:?}"),
        ];
        assert!(leaks.iter().all(|l| !e.contains(l.as_str())), "{e}");
    }

    #[test]
    fn undecryptable_password_is_a_clear_error_without_the_secret() {
        let dir = tempfile::tempdir().unwrap();
        let text = enc_conf(dir.path(), "hunter2");
        // Wrong INSTANCE_ID.
        let moved = text.replace("INSTANCE_ID=prod-1", "INSTANCE_ID=prod-2");
        let e = format!("{:#}", build_in(dir.path(), &moved, &[]).unwrap_err());
        assert!(
            e.contains("SQL_PASSWORD_ENC") && e.contains("cannot decrypt"),
            "{e}"
        );
        assert!(!e.contains("hunter2"));
        // Missing key file.
        let empty = tempfile::tempdir().unwrap();
        let e = format!("{:#}", build_in(empty.path(), &text, &[]).unwrap_err());
        assert!(e.contains("key file"), "{e}");
    }

    #[test]
    fn validate_field_accepts_good_values_and_rejects_bad_ones() {
        for (key, value) in [
            ("CONTROLD_ADDR", "https://h:1"),
            ("BUFFER_MAX_MB", "64"),
            ("SOURCE", "sqlserver"),
            ("SQL_HOST", "db\\inst"),
            ("SQL_PORT", "1433"),
            ("SQL_AUTH", "sql"),
            ("SQL_TRUST_CERT", "TRUE"),
            ("AUDIT_PATH", "/a/*.sqlaudit;/b/*.sqlaudit"),
            ("AUDIT_PATH", "AUTO"),
            ("POLL_SECONDS", "5"),
            ("START_FROM", "beginning"),
            ("CATEGORIES", "login, ddl"),
            ("TLS_DOMAIN", ""),
            ("SQL_USER", "sa"),
        ] {
            assert!(validate_field(key, value).is_ok(), "{key}={value}");
        }
        for (key, value) in [
            ("CONTROLD_ADDR", "http://h"),
            ("BUFFER_MAX_MB", "0"),
            ("SOURCE", "x"),
            ("SQL_HOST", "\\inst"),
            ("SQL_PORT", "0"),
            ("SQL_PORT", "70000"),
            ("SQL_AUTH", "kerberos"),
            ("SQL_TRUST_CERT", "yes"),
            ("AUDIT_PATH", ""),
            ("AUDIT_PATH", "AUTO;/a"),
            ("POLL_SECONDS", "0"),
            ("START_FROM", "later"),
            ("CATEGORIES", "bogus"),
            ("INSTANCE_ID", " "),
            ("NOPE", "1"),
        ] {
            assert!(validate_field(key, value).is_err(), "{key}={value}");
        }
    }

    #[test]
    fn validate_conf_text_reports_inconsistent_files() {
        let dir = Path::new(".");
        assert!(validate_conf_text("INSTANCE_ID=a\n", dir).is_ok());
        assert!(validate_conf_text("SOURCE=sqlserver\n", dir).is_err());
    }

    #[test]
    fn language_key_is_whitelisted_validated_and_invalid_values_are_ignored_in_files() {
        let (values, warnings) = parse_conf("LANGUAGE=en\nINSTANCE_ID=x\n").unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(values["LANGUAGE"], "en");
        let inv = build(&[], &[], Some(("/cfg", "LANGUAGE=en\n"))).unwrap();
        assert!(inv.warnings.is_empty(), "{:?}", inv.warnings);
        // Existing configs without the key stay valid and produce no warning.
        let inv = build(&[], &[], Some(("/cfg", "INSTANCE_ID=x\n"))).unwrap();
        assert!(inv.warnings.is_empty(), "{:?}", inv.warnings);
        // Unknown keys are still rejected/warned as before.
        let (_, warnings) = parse_conf("LANGUAGE=en\nFOO=1\n").unwrap();
        assert!(warnings.iter().any(|w| w.contains("unknown key FOO")));
        assert!(validate_field("NOPE", "1").is_err());
        for good in ["es", "en", "EN", ""] {
            assert!(validate_field("LANGUAGE", good).is_ok(), "{good:?}");
        }
        for bad in ["fr", "english", "es-ES"] {
            assert!(validate_field("LANGUAGE", bad).is_err(), "{bad:?}");
        }
        // A manually edited invalid language never fails whole-file validation.
        let dir = Path::new(".");
        assert!(validate_conf_text("INSTANCE_ID=a\nLANGUAGE=xx\n", dir).is_ok());
    }

    #[test]
    fn language_persists_through_confedit_without_touching_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.conf");
        std::fs::write(
            &path,
            "# keep me\nINSTANCE_ID=prod-1\nSQL_USER=u\nLANGUAGE=es\n",
        )
        .unwrap();
        assert_eq!(
            crate::confedit::set_value(&path, "LANGUAGE", "en").unwrap(),
            None
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            "# keep me\nINSTANCE_ID=prod-1\nSQL_USER=u\nLANGUAGE=en\n"
        );
        let (values, warnings) = parse_conf(&text).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(values["LANGUAGE"], "en");
        // An invalid edit is rejected and leaves the file unchanged.
        assert!(crate::confedit::set_value(&path, "LANGUAGE", "fr").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }

    #[test]
    fn early_data_dir_mirrors_valid_paths_and_falls_back_without_validation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let none = |_: &str| None;
        let args = |a: &[&str]| a.iter().map(ToString::to_string).collect::<Vec<_>>();

        assert_eq!(early_data_dir(&args(&[]), none, None), Path::new("."));

        let conf = root.join("agent.conf");
        std::fs::write(&conf, "BUFFER_PATH=data/audit-buffer.dat\n").unwrap();
        let loaded = load(args(&["--config", conf.to_str().unwrap()]), none, None).unwrap();
        assert_eq!(
            early_data_dir(&args(&["--config", conf.to_str().unwrap()]), none, None),
            data_dir_of_buffer(&loaded.config.buffer_path)
        );
        assert_eq!(
            early_data_dir(&args(&["--config", conf.to_str().unwrap()]), none, None),
            root.join("data")
        );

        // A flag still selects the directory when the rest of the config is invalid,
        // and relative flag paths are not rebased onto the config directory.
        std::fs::write(
            &conf,
            "BUFFER_PATH=from-file.dat\nCONTROLD_ADDR=http://bad\n",
        )
        .unwrap();
        let flag_dir = root.join("flag");
        assert_eq!(
            early_data_dir(
                &args(&[
                    "--config",
                    conf.to_str().unwrap(),
                    "--buffer-path",
                    flag_dir.join("buf.dat").to_str().unwrap()
                ]),
                none,
                None
            ),
            flag_dir
        );
        assert_eq!(
            early_data_dir(
                &args(&[
                    "--config",
                    conf.to_str().unwrap(),
                    "--buffer-path",
                    "rel/buf.dat"
                ]),
                none,
                None
            ),
            Path::new("rel")
        );

        // Env beats the file (except an empty value, which falls through); an
        // invalid config still yields the buffer path it does configure.
        let env_buf = root.join("env").join("b.dat");
        let env = |key: &str| {
            (key == "SQLAUDIT_BUFFER_PATH").then(|| env_buf.to_string_lossy().into_owned())
        };
        assert_eq!(
            early_data_dir(&args(&["--config", conf.to_str().unwrap()]), env, None),
            root.join("env")
        );
        let env_empty = |key: &str| (key == "SQLAUDIT_BUFFER_PATH").then(String::new);
        assert_eq!(
            early_data_dir(
                &args(&["--config", conf.to_str().unwrap()]),
                env_empty,
                None
            ),
            root
        );
        std::fs::write(
            &conf,
            "not a key=value line\nBUFFER_PATH=\"quoted/buf.dat\" # c\nCONTROLD_ADDR=http://bad\n",
        )
        .unwrap();
        assert_eq!(
            early_data_dir(&args(&["--config", conf.to_str().unwrap()]), none, None),
            root.join("quoted")
        );

        // Unreadable explicit config: fall back to the default next to its path.
        let missing = root.join("missing").join("agent.conf");
        assert_eq!(
            early_data_dir(&args(&["--config", missing.to_str().unwrap()]), none, None),
            root.join("missing")
        );

        // Adjacent agent.conf is discovered next to the executable.
        let exe_dir = root.join("exe");
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::copy(&conf, exe_dir.join(DEFAULT_CONFIG_FILE)).unwrap();
        assert_eq!(
            early_data_dir(&args(&[]), none, Some(&exe_dir)),
            exe_dir.join("quoted")
        );
    }
}
