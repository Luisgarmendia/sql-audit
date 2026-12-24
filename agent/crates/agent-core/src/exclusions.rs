//! Central exclusion rules: translated to SQL so excluded rows never leave SQL Server.
//! No I/O; the source binds the produced parameters.
//!
//! A rule has one condition (`field`, `pattern`) or several (`conditions`); a row is
//! excluded only when every condition of one rule matches it. A condition on a value the
//! row does not have (NULL or blank) never matches, except in a one-condition rule on any
//! field but `host_name`, which reads it as '' (so `*` matches it). An action is never
//! absent.
//!
//! Rule fields and the columns they test (all case-insensitive; NULL never reaches a
//! comparison, so the negation is two-valued):
//! - `principal`: `server_principal_name`; `database`: `database_name`;
//!   `client_host`: `client_ip`; `application`: `application_name`; `host_name`:
//!   `host_name` (the caller drops these rules when the server lacks the column).
//! - `object`: the canonical object name (`schema.object`, as emitted) or the bare
//!   `object_name`.
//! - `action`: the raw `action_id` (e.g. `CR`) or the canonical action name (e.g.
//!   `CREATE_TABLE`, `GRANT`). A name is expanded to the (action_id, class_type) pairs the
//!   mapping table of `sqlserver_map` gives that name, so `CREATE_TABLE` never hides
//!   `CREATE_VIEW`.
//!
//! Patterns are case-insensitive globs: `*` matches any run, `?` exactly one character.
//! Literal wildcards use brackets: `[*]` is a literal `*`, `[?]` a literal `?` and `[[]` a
//! literal `[`; only these three tokens are special, any other `[` is literal. Backslash is
//! never special, so `DOMAIN\*` is the prefix `DOMAIN\` and `DOMAIN\user` an exact match.
//! Without wildcards the rule compares with `=`; otherwise `LIKE ... ESCAPE '\'`, with
//! literal `%`, `_`, `[` and `\` escaped. Patterns are always bound parameters.
//!
//! A rule with an unknown field or an empty or oversized pattern, or whose parameters do
//! not fit in [`MAX_PARAMS`], is ignored whole, never in part.
//! The agent's own polling application is always excluded, whatever the rules say.

use crate::pb::{ExclusionCondition, ExclusionRule};
use crate::sqlserver_map::{action_names, known_class_types, ClassTypes};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// Application name of the agent's own SQL connection; its rows are always excluded.
pub const SELF_APPLICATION: &str = "SQL Audit Agent";
/// Refresh interval when the server gives none (or a non-positive value).
pub const DEFAULT_REFRESH: Duration = Duration::from_secs(60);
/// Smallest refresh interval honoured.
pub const MIN_REFRESH: Duration = Duration::from_secs(10);
/// SQL parameters the rules may use, one per condition (SQL Server allows 2100 per query).
/// The control plane refuses to save more.
pub const MAX_PARAMS: usize = 2000;
const MAX_PATTERN_CHARS: usize = 512;
const CI: &str = "COLLATE Latin1_General_CI_AS";

/// Refresh interval from `AuditConfig.config_refresh_seconds`: 60 s when unset or
/// non-positive, never below 10 s.
pub fn clamp_refresh(seconds: i32) -> Duration {
    match u64::try_from(seconds) {
        Ok(s) if s > 0 => Duration::from_secs(s).max(MIN_REFRESH),
        _ => DEFAULT_REFRESH,
    }
}

/// Where the persisted rule set lives; injectable so tests need no real disk.
pub trait RuleStore: Send + Sync + std::fmt::Debug {
    /// `Ok(None)` when nothing was persisted yet; `Err` when the data is unreadable or corrupt.
    fn load(&self) -> Result<Option<Vec<ExclusionRule>>, String>;
    /// Replaces the persisted rules atomically.
    fn save(&self, rules: &[ExclusionRule]) -> Result<(), String>;
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredRule {
    id: String,
    field: String,
    pattern: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    conditions: Vec<StoredCondition>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredCondition {
    field: String,
    pattern: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredRules {
    rules: Vec<StoredRule>,
}

/// Rules persisted as JSON in one file (temporary file, then rename).
#[derive(Debug, Clone)]
pub struct FileRuleStore {
    path: std::path::PathBuf,
}

impl FileRuleStore {
    pub fn new(path: impl Into<std::path::PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

impl RuleStore for FileRuleStore {
    fn load(&self) -> Result<Option<Vec<ExclusionRule>>, String> {
        let body = match std::fs::read(&self.path) {
            Ok(body) => body,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("reading {}: {e}", self.path.display())),
        };
        let stored: StoredRules = serde_json::from_slice(&body)
            .map_err(|e| format!("corrupt {}: {e}", self.path.display()))?;
        Ok(Some(
            stored
                .rules
                .into_iter()
                .map(|r| ExclusionRule {
                    id: r.id,
                    field: r.field,
                    pattern: r.pattern,
                    conditions: r
                        .conditions
                        .into_iter()
                        .map(|c| ExclusionCondition {
                            field: c.field,
                            pattern: c.pattern,
                        })
                        .collect(),
                })
                .collect(),
        ))
    }

    fn save(&self, rules: &[ExclusionRule]) -> Result<(), String> {
        let stored = StoredRules {
            rules: rules
                .iter()
                .map(|r| StoredRule {
                    id: r.id.clone(),
                    field: r.field.clone(),
                    pattern: r.pattern.clone(),
                    conditions: r
                        .conditions
                        .iter()
                        .map(|c| StoredCondition {
                            field: c.field.clone(),
                            pattern: c.pattern.clone(),
                        })
                        .collect(),
                })
                .collect(),
        };
        let body = serde_json::to_vec(&stored).map_err(|e| format!("encoding rules: {e}"))?;
        let mut name = self.path.file_name().unwrap_or_default().to_os_string();
        name.push(".tmp");
        let tmp = self.path.with_file_name(name);
        std::fs::write(&tmp, body)
            .and_then(|()| std::fs::rename(&tmp, &self.path))
            .map_err(|e| format!("writing {}: {e}", self.path.display()))
    }
}

/// Which rules the first SQL poll runs with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleSource {
    /// A config fetch succeeded.
    Fetched,
    /// The fetch did not succeed in time; the rules persisted on disk are used.
    Persisted,
}

impl std::fmt::Display for RuleSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Fetched => "fetched",
            Self::Persisted => "persisted",
        })
    }
}

struct Inner {
    rules: RwLock<Vec<ExclusionRule>>,
    /// True once a config fetch succeeded in this run.
    fetched: tokio::sync::watch::Sender<bool>,
    store: Option<Arc<dyn RuleStore>>,
    /// Rules were loaded from the store at startup.
    seeded: bool,
    /// The store holds the current rules.
    on_disk: AtomicBool,
}

impl Default for Inner {
    fn default() -> Self {
        Self {
            rules: RwLock::default(),
            fetched: tokio::sync::watch::channel(false).0,
            store: None,
            seeded: false,
            on_disk: AtomicBool::new(false),
        }
    }
}

/// The latest effective rules, written by the reporter and read by the SQL source.
#[derive(Clone, Default)]
pub struct SharedExclusions(Arc<Inner>);

impl std::fmt::Debug for SharedExclusions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedExclusions")
            .field("rules", &self.get().len())
            .finish_non_exhaustive()
    }
}

impl SharedExclusions {
    /// Rules persisted in `store` seed the set (a missing or corrupt file counts as none
    /// and is logged); every later change is saved back.
    pub fn with_store(store: Arc<dyn RuleStore>) -> Self {
        let loaded = match store.load() {
            Ok(Some(rules)) => {
                tracing::info!(rules = rules.len(), "loaded persisted exclusion rules");
                Some(rules)
            }
            Ok(None) => {
                tracing::info!("no persisted exclusion rules");
                None
            }
            Err(error) => {
                tracing::warn!(%error, "ignoring unreadable persisted exclusion rules");
                None
            }
        };
        let seeded = loaded.is_some();
        Self(Arc::new(Inner {
            rules: RwLock::new(loaded.unwrap_or_default()),
            fetched: tokio::sync::watch::channel(false).0,
            store: Some(store),
            seeded,
            on_disk: AtomicBool::new(seeded),
        }))
    }

    pub fn get(&self) -> Vec<ExclusionRule> {
        match self.0.rules.read() {
            Ok(rules) => rules.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Records the rules received from the control plane; true when they differ from the
    /// previous set. A changed set (or one the store does not hold yet) is persisted.
    pub fn set(&self, rules: Vec<ExclusionRule>) -> bool {
        let mut guard = match self.0.rules.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let changed = *guard != rules;
        *guard = rules;
        if let Some(store) = &self.0.store {
            if changed || !self.0.on_disk.load(Ordering::Relaxed) {
                match store.save(&guard) {
                    Ok(()) => self.0.on_disk.store(true, Ordering::Relaxed),
                    Err(error) => {
                        self.0.on_disk.store(false, Ordering::Relaxed);
                        tracing::warn!(%error, "persisting exclusion rules failed");
                    }
                }
            }
        }
        drop(guard);
        self.0.fetched.send_replace(true);
        changed
    }

    /// The rules of the first SQL poll, without waiting: after a successful
    /// fetch, or the persisted ones once the caller `waited` its bound.
    pub(crate) fn first_known(&self, waited: bool) -> Option<RuleSource> {
        if *self.0.fetched.borrow() {
            Some(RuleSource::Fetched)
        } else {
            (waited && self.0.seeded).then_some(RuleSource::Persisted)
        }
    }

    /// Waits until the rules of the first SQL poll are known: a successful fetch, or after
    /// `bound` the persisted rules; with neither it keeps waiting for a fetch.
    pub async fn wait_first(&self, bound: Duration) -> RuleSource {
        let mut fetched = self.0.fetched.subscribe();
        if tokio::time::timeout(bound, fetched.wait_for(|f| *f))
            .await
            .is_ok()
        {
            return RuleSource::Fetched;
        }
        if self.0.seeded {
            return RuleSource::Persisted;
        }
        tracing::warn!(
            rule_source = "waiting",
            "no exclusion rules fetched or persisted; the SQL poll waits for the first fetch"
        );
        // The sender lives in `self`, so this only returns once a fetch succeeded.
        let _ = fetched.wait_for(|f| *f).await;
        RuleSource::Fetched
    }
}

/// One element of a parsed glob.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tok {
    Lit(char),
    /// `*`: any run of characters.
    Star,
    /// `?`: exactly one character.
    Any,
}

/// Parses a glob. `*` and `?` are wildcards. A literal `*`, `?` or `[` is written `[*]`,
/// `[?]` or `[[]`; these are the only special bracket tokens, any other `[` is literal.
/// Backslash is never special (`DOMAIN\*` is the prefix `DOMAIN\`).
fn parse_glob(glob: &str) -> Vec<Tok> {
    let chars: Vec<char> = glob.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => out.push(Tok::Star),
            '?' => out.push(Tok::Any),
            '[' => {
                if let (Some(&lit @ ('*' | '?' | '[')), Some(']')) =
                    (chars.get(i + 1), chars.get(i + 2))
                {
                    out.push(Tok::Lit(lit));
                    i += 2;
                } else {
                    out.push(Tok::Lit('['));
                }
            }
            c => out.push(Tok::Lit(c)),
        }
        i += 1;
    }
    out
}

/// Translates a glob (see [`parse_glob`] for the `[*]` / `[?]` / `[[]` literals) to a `LIKE` pattern
/// for `ESCAPE '\'`: `*` -> `%`, `?` -> `_`; literal `%`, `_`, `[` and `\` are escaped
/// (`]` is literal outside `[`, so it needs no escape).
pub fn glob_to_like(glob: &str) -> String {
    let mut out = String::with_capacity(glob.len());
    for t in parse_glob(glob) {
        match t {
            Tok::Star => out.push('%'),
            Tok::Any => out.push('_'),
            Tok::Lit(c @ ('%' | '_' | '[' | '\\')) => {
                out.push('\\');
                out.push(c);
            }
            Tok::Lit(c) => out.push(c),
        }
    }
    out
}

/// The SQL operand for a glob: `(pattern, true)` is a `LIKE` pattern; `(text, false)` has
/// no wildcard and is the exact text to compare with `=`.
pub fn glob_operand(glob: &str) -> (String, bool) {
    let toks = parse_glob(glob);
    if toks.iter().all(|t| matches!(t, Tok::Lit(_))) {
        let text = toks
            .iter()
            .filter_map(|t| match t {
                Tok::Lit(c) => Some(*c),
                _ => None,
            })
            .collect();
        (text, false)
    } else {
        (glob_to_like(glob), true)
    }
}

/// Case-insensitive glob match (same syntax as [`glob_to_like`]).
pub fn glob_matches(glob: &str, text: &str) -> bool {
    let g = parse_glob(&glob.to_lowercase());
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut gi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if gi < g.len() && g[gi] == Tok::Star {
            star = Some((gi, ti));
            gi += 1;
        } else if gi < g.len() && (g[gi] == Tok::Any || g[gi] == Tok::Lit(t[ti])) {
            gi += 1;
            ti += 1;
        } else if let Some((sg, st)) = star {
            gi = sg + 1;
            ti = st + 1;
            star = Some((sg, st + 1));
        } else {
            return false;
        }
    }
    g[gi..].iter().all(|c| *c == Tok::Star)
}

/// SQL predicates (each one `NOT (...)`, ANDed by the caller) and their parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Predicates {
    pub sql: Vec<String>,
    /// Values for `@P<first_param>`, `@P<first_param + 1>`, ... in order.
    pub params: Vec<String>,
    /// Rules ignored (unknown field, empty/oversized pattern, over [`MAX_RULES`]).
    pub skipped: usize,
}

fn trimmed(col: &str) -> String {
    format!("LTRIM(RTRIM(ISNULL({col},'')))")
}

fn object_expr() -> String {
    let (s, o) = (trimmed("schema_name"), trimmed("object_name"));
    format!("(CASE WHEN {s} = '' THEN {o} WHEN {o} = '' THEN {s} ELSE {s} + '.' + {o} END)")
}

/// `LIKE` for a wildcard pattern, plain `=` for an exact value.
fn test(expr: &str, n: usize, is_like: bool) -> String {
    if is_like {
        format!("{expr} {CI} LIKE @P{n} ESCAPE '\\'")
    } else {
        format!("{expr} {CI} = @P{n}")
    }
}

/// The part of the mapping table an action glob matches, as `|`-delimited lists:
/// ids under every name, `id:class_type` pairs, and ids under the `OBJECT` kind.
#[derive(Debug, Default)]
struct ActionSets {
    whole: String,
    pairs: String,
    other: String,
}

fn action_sets(pattern: &str) -> ActionSets {
    let names: Vec<_> = action_names()
        .into_iter()
        .map(|a| (glob_matches(pattern, &a.name), a))
        .collect();
    let mut sets = ActionSets::default();
    let add = |list: &mut String, item: &str| {
        if list.is_empty() {
            list.push('|');
        }
        if !list.contains(&format!("|{item}|")) {
            list.push_str(item);
            list.push('|');
        }
    };
    for (_, a) in names.iter().filter(|(matched, _)| *matched) {
        let every = names
            .iter()
            .all(|(matched, o)| *matched || o.action_id != a.action_id);
        match a.class_types {
            _ if every => add(&mut sets.whole, a.action_id),
            ClassTypes::Any => add(&mut sets.whole, a.action_id),
            ClassTypes::Only(codes) => {
                for code in codes {
                    add(&mut sets.pairs, &format!("{}:{code}", a.action_id));
                }
            }
            ClassTypes::Other => add(&mut sets.other, a.action_id),
        }
    }
    sets
}

/// Extra terms of an `action` rule: whether the row's id (and class type) is one the
/// glob matches by name. A few string searches whatever the glob matches: a term per id
/// exhausts SQL Server's expression services. All literals come from the mapping table,
/// never from the rule.
fn action_terms(pattern: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let id = trimmed("action_id");
    if glob_matches(pattern, "UNKNOWN") {
        terms.push(format!("{id} = ''"));
    }
    let class = "RTRIM(ISNULL(class_type,''))";
    let within = |value: &str, list: &str| format!("CHARINDEX('|' + {value} + '|', '{list}') > 0");
    let sets = action_sets(pattern);
    if !sets.whole.is_empty() {
        terms.push(within(&id, &sets.whole));
    }
    if !sets.pairs.is_empty() {
        terms.push(within(&format!("{id} + ':' + {class}"), &sets.pairs));
    }
    if !sets.other.is_empty() {
        let known = known_class_types().join("|");
        terms.push(format!(
            "({} AND CHARINDEX('|' + {class} + '|', '|{known}|') = 0)",
            within(&id, &sets.other)
        ));
    }
    terms
}

/// True when a condition of `rule` tests the machine name.
pub(crate) fn uses_host_name(rule: &ExclusionRule) -> bool {
    conditions(rule)
        .iter()
        .any(|(field, _)| field.trim().eq_ignore_ascii_case("host_name"))
}

/// The `(field, pattern)` conditions of a rule, in either form.
fn conditions(rule: &ExclusionRule) -> Vec<(&str, &str)> {
    if rule.conditions.is_empty() {
        vec![(&rule.field, &rule.pattern)]
    } else {
        rule.conditions
            .iter()
            .map(|c| (c.field.as_str(), c.pattern.as_str()))
            .collect()
    }
}

/// One condition as SQL bound to `@P<n>`: the test, its parameter and whether the test
/// also requires the value to be present. `None` when the condition is invalid.
fn condition_sql(
    field: &str,
    pattern: &str,
    n: usize,
    combined: bool,
) -> Option<(String, String, bool)> {
    let pattern = pattern.trim();
    if pattern.is_empty() || pattern.chars().count() > MAX_PATTERN_CHARS {
        return None;
    }
    let (operand, is_like) = glob_operand(pattern);
    let like = |e: &str| test(e, n, is_like);
    let field = field.trim().to_ascii_lowercase();
    let column = match field.as_str() {
        "principal" => "server_principal_name",
        "database" => "database_name",
        "client_host" => "client_ip",
        "application" => "application_name",
        "host_name" => "host_name",
        "object" => "object_name",
        "action" => {
            let mut t = vec![like(&trimmed("action_id"))];
            t.extend(action_terms(pattern));
            return Some((t.join(" OR "), operand, false));
        }
        _ => return None,
    };
    let (value, tests) = if field == "object" {
        let full = object_expr();
        let tests = format!("{} OR {}", like(&full), like(&trimmed(column)));
        (full, tests)
    } else {
        let value = trimmed(column);
        let tests = like(&value);
        (value, tests)
    };
    Some(if combined || field == "host_name" {
        (format!("{value} <> '' AND ({tests})"), operand, true)
    } else {
        (tests, operand, false)
    })
}

/// Builds the predicates for `rules` plus the always-on self-exclusion (first), numbering
/// the parameters from `@P<first_param>`. Patterns only ever travel as bound parameters.
pub fn build_predicates(rules: &[ExclusionRule], first_param: usize) -> Predicates {
    let mut out = Predicates::default();
    let own = ExclusionRule {
        id: "self".into(),
        field: "application".into(),
        pattern: SELF_APPLICATION.into(),
        conditions: Vec::new(),
    };
    for rule in std::iter::once(&own).chain(rules.iter()) {
        let conditions = conditions(rule);
        // The self-exclusion's parameter is on top of the rules' budget.
        if out.params.len() + conditions.len() > MAX_PARAMS + 1 {
            out.skipped += 1;
            continue;
        }
        let combined = conditions.len() > 1;
        let first = first_param + out.params.len();
        let built: Option<Vec<_>> = conditions
            .iter()
            .enumerate()
            .map(|(i, (field, pattern))| condition_sql(field, pattern, first + i, combined))
            .collect();
        let Some(built) = built else {
            out.skipped += 1;
            continue;
        };
        out.sql.push(match built.as_slice() {
            [(tests, _, false)] => format!("NOT ({tests})"),
            _ => {
                let all: Vec<String> = built.iter().map(|(t, _, _)| format!("({t})")).collect();
                format!("NOT ({})", all.join(" AND "))
            }
        });
        out.params
            .extend(built.into_iter().map(|(_, operand, _)| operand));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlserver_map::classify;

    fn rule(field: &str, pattern: &str) -> ExclusionRule {
        ExclusionRule {
            id: "r".into(),
            field: field.into(),
            pattern: pattern.into(),
            conditions: Vec::new(),
        }
    }

    #[test]
    fn glob_translates_wildcards_and_escapes_like_metacharacters() {
        assert_eq!(glob_to_like("NT SERVICE\\*"), "NT SERVICE\\\\%");
        assert_eq!(glob_to_like("a?c*"), "a_c%");
        assert_eq!(glob_to_like("100%_[x]"), "100\\%\\_\\[x]");
        assert_eq!(glob_to_like("plain"), "plain");
        assert_eq!(glob_to_like(""), "");
    }

    #[test]
    fn operand_is_exact_text_without_wildcards_and_like_pattern_with() {
        let cases = [
            ("svc_app", "svc_app", false),
            ("svc_*", "svc\\_%", true),
            ("a[b]%", "a[b]%", false),
            ("a[b]*", "a\\[b]%", true),
            ("100%", "100%", false),
            ("a[*]b", "a*b", false),
            ("what[?]", "what?", false),
            ("what[?]*", "what?%", true),
            ("[[]x", "[x", false),
            ("[[]x_*", "\\[x\\_%", true),
            ("[x", "[x", false),
            ("[*", "\\[%", true),
            ("x\\\\y", "x\\\\y", false),
            ("x\\*", "x\\\\%", true),
            ("CONTOSO\\*", "CONTOSO\\\\%", true),
            ("CONTOSO\\jdoe", "CONTOSO\\jdoe", false),
            ("it's", "it's", false),
            ("ñandú_*", "ñandú\\_%", true),
            ("日本語", "日本語", false),
        ];
        for (glob, operand, like) in cases {
            assert_eq!(glob_operand(glob), (operand.to_string(), like), "{glob}");
        }
    }

    #[test]
    fn exact_rule_uses_equality_and_wildcard_rule_uses_like() {
        let p = build_predicates(
            &[rule("principal", "svc_app"), rule("principal", "svc_*")],
            3,
        );
        assert_eq!(p.params[1..], ["svc_app", "svc\\_%"]);
        assert!(
            p.sql[1].ends_with("= @P4)") && !p.sql[1].contains("LIKE"),
            "{}",
            p.sql[1]
        );
        assert!(p.sql[2].contains("LIKE @P5 ESCAPE '\\'"), "{}", p.sql[2]);
        // Hostile text stays a parameter, quotes included.
        let q = build_predicates(&[rule("principal", "it's")], 3);
        assert_eq!(q.params[1], "it's");
        assert!(!q.sql[1].contains("it's"));
    }

    #[test]
    fn glob_match_honours_bracket_literals_and_plain_backslashes() {
        assert!(glob_matches("a[*]b", "A*B"));
        assert!(!glob_matches("a[*]b", "axb"));
        assert!(glob_matches("what[?]*", "what?abc"));
        assert!(!glob_matches("what[?]", "whatz"));
        assert!(glob_matches("[[]x", "[X"));
        assert!(!glob_matches("[[]x", "x"));
        assert!(glob_matches("CONTOSO\\*", "CONTOSO\\jdoe"));
        assert!(!glob_matches("CONTOSO\\*", "CONTOSOX"));
        assert!(glob_matches("x\\\\y", "x\\\\y"));
        assert!(!glob_matches("x\\\\y", "x\\y"));
    }

    /// The pre-bracket-form semantics, kept as the reference for patterns that never used
    /// `[*]`, `[?]` or `[[]` (backslash was always literal).
    fn legacy_like(glob: &str) -> String {
        let mut out = String::new();
        for c in glob.chars() {
            match c {
                '*' => out.push('%'),
                '?' => out.push('_'),
                '%' | '_' | '[' | '\\' => {
                    out.push('\\');
                    out.push(c);
                }
                _ => out.push(c),
            }
        }
        out
    }

    fn legacy_matches(glob: &str, text: &str) -> bool {
        fn go(g: &[char], t: &[char]) -> bool {
            match g.split_first() {
                None => t.is_empty(),
                Some(('*', rest)) => (0..=t.len()).any(|i| go(rest, &t[i..])),
                Some((c, rest)) => !t.is_empty() && (*c == '?' || *c == t[0]) && go(rest, &t[1..]),
            }
        }
        let g: Vec<char> = glob.to_lowercase().chars().collect();
        let t: Vec<char> = text.to_lowercase().chars().collect();
        go(&g, &t)
    }

    #[test]
    fn pre_existing_pattern_shapes_keep_their_semantics() {
        let patterns = [
            "plain",
            "svc_app",
            "svc_*",
            "a?c*",
            "*",
            "100%",
            "100%_[x]",
            "a[b]%",
            "a[b]*",
            "it's",
            "NT SERVICE\\*",
            "CONTOSO\\*",
            "CONTOSO\\jdoe",
            "x\\\\y",
            "x\\*y",
            "x\\?",
            "C:\\dir\\*\\f?.txt",
            "ñandú_*",
            "日本*",
        ];
        let texts = [
            "plain",
            "svc_app",
            "svcXapp",
            "svc_",
            "abc",
            "abcd",
            "",
            "100%",
            "100%_[x]",
            "100x",
            "a[b]%",
            "a[b]zz",
            "ab",
            "it's",
            "NT SERVICE\\SQLSERVERAGENT",
            "CONTOSO\\jdoe",
            "CONTOSOX",
            "x\\y",
            "x\\\\y",
            "x\\*y",
            "x*y",
            "x\\?",
            "x\\z",
            "C:\\dir\\a\\f1.txt",
            "ñandú_x",
            "ÑANDÚ_X",
            "日本語",
        ];
        for p in patterns {
            for t in texts {
                assert_eq!(glob_matches(p, t), legacy_matches(p, t), "{p:?} vs {t:?}");
            }
            let (operand, like) = glob_operand(p);
            if like {
                assert_eq!(operand, legacy_like(p), "{p:?}");
            } else {
                // Equality on the verbatim text matches the same rows as the old LIKE.
                assert_eq!(operand, p, "{p:?}");
                assert!(!p.contains(['*', '?']), "{p:?}");
            }
            assert_eq!(glob_to_like(p), legacy_like(p), "{p:?}");
        }
    }

    #[test]
    fn domain_prefix_exact_and_svc_cases_match_as_users_expect() {
        assert!(glob_matches("CONTOSO\\*", "CONTOSO\\jdoe"));
        assert!(!glob_matches("CONTOSO\\*", "CONTOSOX"));
        assert!(glob_matches("CONTOSO\\jdoe", "contoso\\JDoe"));
        assert!(!glob_matches("svc_app", "svcXapp"));
        assert_eq!(glob_operand("CONTOSO\\*"), ("CONTOSO\\\\%".into(), true));
    }

    #[test]
    fn glob_match_is_case_insensitive_with_star_and_question() {
        assert!(glob_matches("create_*", "CREATE_TABLE"));
        assert!(glob_matches("*", ""));
        assert!(glob_matches("g?ant", "GRANT"));
        assert!(glob_matches("*_TAB?E", "create_table"));
        assert!(!glob_matches("create", "CREATE_TABLE"));
        assert!(!glob_matches("g?ant", "GRRANT"));
    }

    #[test]
    fn refresh_interval_defaults_and_clamps() {
        assert_eq!(clamp_refresh(0), Duration::from_secs(60));
        assert_eq!(clamp_refresh(-5), Duration::from_secs(60));
        assert_eq!(clamp_refresh(1), Duration::from_secs(10));
        assert_eq!(clamp_refresh(9), Duration::from_secs(10));
        assert_eq!(clamp_refresh(10), Duration::from_secs(10));
        assert_eq!(clamp_refresh(300), Duration::from_secs(300));
    }

    #[test]
    fn self_exclusion_is_always_first_and_bound_as_parameter() {
        let p = build_predicates(&[], 3);
        assert_eq!(p.params, vec![SELF_APPLICATION.to_string()]);
        assert_eq!(
            p.sql,
            vec![
                "NOT (LTRIM(RTRIM(ISNULL(application_name,''))) COLLATE Latin1_General_CI_AS \
                 = @P3)"
                    .to_string()
            ]
        );
    }

    #[test]
    fn simple_fields_map_to_their_column_with_null_handling() {
        let cases = [
            ("principal", "server_principal_name"),
            ("database", "database_name"),
            ("client_host", "client_ip"),
            ("application", "application_name"),
        ];
        for (field, col) in cases {
            let p = build_predicates(&[rule(field, "Ab*")], 7);
            assert_eq!(p.params, vec![SELF_APPLICATION.to_string(), "Ab%".into()]);
            assert_eq!(
                p.sql[1],
                format!(
                    "NOT (LTRIM(RTRIM(ISNULL({col},''))) COLLATE Latin1_General_CI_AS \
                     LIKE @P8 ESCAPE '\\')"
                )
            );
            assert_eq!(p.skipped, 0);
        }
        // Field names are case-insensitive.
        assert_eq!(build_predicates(&[rule("PRINCIPAL", "x")], 3).sql.len(), 2);
    }

    #[test]
    fn object_rule_tests_qualified_and_bare_name_with_one_parameter() {
        let p = build_predicates(&[rule("object", "dbo.t_*")], 3);
        assert_eq!(
            p.params,
            vec![SELF_APPLICATION.to_string(), "dbo.t\\_%".into()]
        );
        let sql = &p.sql[1];
        assert!(sql.starts_with("NOT ((CASE WHEN "), "{sql}");
        assert_eq!(sql.matches("LIKE @P4 ESCAPE").count(), 2, "{sql}");
        assert!(sql.contains("ISNULL(schema_name,'')") && sql.contains("ISNULL(object_name,'')"));
        assert!(!sql.contains("@P5"));
    }

    #[test]
    fn action_rule_matches_raw_id_and_expands_names_to_ids() {
        let p = build_predicates(&[rule("action", "CREATE_TABLE")], 3);
        let sql = &p.sql[1];
        assert!(sql.contains("= @P4") && !sql.contains("LIKE"), "{sql}");
        assert!(
            sql.contains("RTRIM(ISNULL(class_type,'')) + '|', '|CR:U|') > 0"),
            "{sql}"
        );
        assert!(!sql.contains("AL") && !sql.contains("|CR|"), "{sql}");
        // A fixed name expands to every id carrying it.
        assert_eq!(action_sets("grant").whole, "|G|GWG|");
        // Wildcards span names.
        let all = action_sets("LOGIN_*").whole;
        assert!(all.contains("|LGIS|") && all.contains("|LGIF|"), "{all}");
        // Raw ids work through LIKE.
        let raw = build_predicates(&[rule("action", "SL")], 3);
        assert_eq!(raw.params[1], "SL");
        // OBJECT is "any class type not listed".
        let any = build_predicates(&[rule("action", "DROP_OBJECT")], 3).sql[1].clone();
        assert!(
            any.contains("'|DR|') > 0 AND CHARINDEX(") && any.contains("'|U|V|"),
            "{any}"
        );
        // UNKNOWN covers rows without an action id.
        let unk = build_predicates(&[rule("action", "UNKNOWN")], 3).sql[1].clone();
        assert!(
            unk.contains("LTRIM(RTRIM(ISNULL(action_id,''))) = ''"),
            "{unk}"
        );
    }

    #[test]
    fn the_action_lists_match_exactly_the_names_the_events_get() {
        let mut classes = known_class_types();
        classes.extend(["", "ZZ"]);
        let names = action_names();
        let mut patterns: Vec<String> = names.iter().map(|a| a.name.clone()).collect();
        patterns.extend(
            [
                "*", "*_TABLE", "*_OBJECT", "CREATE_*", "*E*", "??OP_*", "GRANT",
            ]
            .map(String::from),
        );
        let has = |list: &str, item: &str| list.contains(&format!("|{item}|"));
        for pattern in &patterns {
            let sets = action_sets(pattern);
            for a in &names {
                for class in &classes {
                    let (_, name) = classify(Some(a.action_id), Some(class));
                    let listed = has(&sets.whole, a.action_id)
                        || has(&sets.pairs, &format!("{}:{class}", a.action_id))
                        || (has(&sets.other, a.action_id) && !known_class_types().contains(class));
                    assert_eq!(
                        listed,
                        glob_matches(pattern, &name),
                        "{pattern}: {} {class}",
                        a.action_id
                    );
                }
            }
        }
    }

    #[test]
    fn the_sql_stays_small_for_the_most_conditions_of_any_kind() {
        let fields = [
            ("principal", "*a?"),
            ("database", "*a?"),
            ("client_host", "*a?"),
            ("application", "*a?"),
            ("host_name", "*a?"),
            ("object", "*a?"),
            ("action", "*"),
            ("action", "*_TABLE"),
            ("action", "*_OBJECT"),
        ];
        let single = |i: usize| {
            let (field, pattern) = fields[i % fields.len()];
            rule(field, pattern)
        };
        let mut sets: Vec<(String, Vec<ExclusionRule>)> = (0..fields.len())
            .map(|i| (format!("{:?}", fields[i]), vec![single(i); MAX_PARAMS]))
            .collect();
        sets.push(("mixed".into(), (0..MAX_PARAMS).map(single).collect()));
        let combined = ExclusionRule {
            conditions: (0..MAX_PARAMS)
                .map(|i| ExclusionCondition {
                    field: fields[i % fields.len()].0.into(),
                    pattern: fields[i % fields.len()].1.into(),
                })
                .collect(),
            ..rule("", "")
        };
        sets.push(("one rule".into(), vec![combined]));
        for (what, rules) in sets {
            let p = build_predicates(&rules, 3);
            let sql = p.sql.join(" AND ");
            assert_eq!(p.params.len(), MAX_PARAMS + 1, "{what}");
            let comparisons: usize = [" = ", " > ", " <> ", " LIKE ", " IN ("]
                .iter()
                .map(|op| sql.matches(op).count())
                .sum();
            // CASE of the object name included.
            assert!(comparisons <= 9 * MAX_PARAMS, "{what}: {comparisons}");
            // An IN list is one comparison per value for SQL Server.
            assert!(!sql.contains(" IN ("), "{what}");
            assert!(sql.len() <= 2_000 * MAX_PARAMS, "{what}: {}", sql.len());
        }
    }

    #[test]
    fn invalid_rules_are_skipped_and_never_inlined() {
        let rules = [
            rule("nope", "x"),
            rule("principal", "   "),
            rule("principal", &"a".repeat(MAX_PATTERN_CHARS + 1)),
            rule("principal", "o'brien; DROP TABLE x"),
        ];
        let p = build_predicates(&rules, 3);
        assert_eq!(p.skipped, 3);
        assert_eq!(p.sql.len(), 2);
        assert_eq!(p.params[1], "o'brien; DROP TABLE x");
        assert!(!p.sql.join(" ").contains("DROP"));
    }

    #[test]
    fn rules_over_the_cap_are_skipped() {
        let rules: Vec<_> = (0..MAX_PARAMS + 3)
            .map(|_| rule("principal", "x"))
            .collect();
        let p = build_predicates(&rules, 3);
        assert_eq!(p.params.len(), MAX_PARAMS + 1);
        assert_eq!(p.skipped, 3);
    }

    #[test]
    fn shared_set_reports_changes() {
        let s = SharedExclusions::default();
        assert!(!s.set(vec![]));
        assert!(s.set(vec![rule("principal", "x")]));
        assert!(!s.set(vec![rule("principal", "x")]));
        assert_eq!(s.get().len(), 1);
        assert!(s.clone().set(vec![]));
        assert!(s.get().is_empty());
    }

    #[derive(Debug, Default)]
    struct FakeStore {
        rules: std::sync::Mutex<Option<Vec<ExclusionRule>>>,
        saves: std::sync::atomic::AtomicUsize,
    }

    impl FakeStore {
        fn holding(rules: Vec<ExclusionRule>) -> Arc<Self> {
            Arc::new(Self {
                rules: std::sync::Mutex::new(Some(rules)),
                ..Self::default()
            })
        }
        fn saves(&self) -> usize {
            self.saves.load(Ordering::SeqCst)
        }
    }

    impl RuleStore for FakeStore {
        fn load(&self) -> Result<Option<Vec<ExclusionRule>>, String> {
            Ok(self.rules.lock().unwrap().clone())
        }
        fn save(&self, rules: &[ExclusionRule]) -> Result<(), String> {
            *self.rules.lock().unwrap() = Some(rules.to_vec());
            self.saves.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    /// True when `rules` exclude an event of `principal` (the SQL does the same in the poll).
    fn excluded(rules: &[ExclusionRule], principal: &str) -> bool {
        rules
            .iter()
            .any(|r| r.field == "principal" && glob_matches(&r.pattern, principal))
    }

    const SHORT: Duration = Duration::from_millis(30);
    const LONG: Duration = Duration::from_secs(5);

    #[tokio::test]
    async fn first_poll_applies_rules_that_arrive_after_the_start() {
        let shared = SharedExclusions::with_store(Arc::new(FakeStore::default()));
        let fetch = shared.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            fetch.set(vec![rule("principal", "ZAMORANO\\pservicios*")]);
        });
        let source = shared.wait_first(LONG).await;
        assert_eq!(source, RuleSource::Fetched);
        assert!(excluded(&shared.get(), "ZAMORANO\\pserviciosevolution"));
        assert!(!excluded(&shared.get(), "ZAMORANO\\other"));
    }

    #[tokio::test]
    async fn failed_fetch_uses_persisted_rules_after_the_bound() {
        let persisted = vec![rule("principal", "svc_*")];
        let shared = SharedExclusions::with_store(FakeStore::holding(persisted.clone()));
        assert_eq!(shared.wait_first(SHORT).await, RuleSource::Persisted);
        assert_eq!(shared.get(), persisted);
    }

    #[tokio::test]
    async fn no_rules_known_keeps_waiting_until_a_fetch_succeeds() {
        let shared = SharedExclusions::with_store(Arc::new(FakeStore::default()));
        let waiting = shared.clone();
        let wait = tokio::spawn(async move { waiting.wait_first(SHORT).await });
        tokio::time::sleep(SHORT * 4).await;
        assert!(!wait.is_finished(), "polled with no known rules");
        shared.set(vec![]);
        let source = tokio::time::timeout(LONG, wait).await.unwrap().unwrap();
        assert_eq!(source, RuleSource::Fetched);
    }

    #[tokio::test]
    async fn fetch_within_the_bound_beats_persisted_rules() {
        let shared = SharedExclusions::with_store(FakeStore::holding(vec![rule("principal", "a")]));
        shared.set(vec![rule("principal", "b")]);
        assert_eq!(shared.wait_first(LONG).await, RuleSource::Fetched);
        assert_eq!(shared.get(), vec![rule("principal", "b")]);
    }

    #[test]
    fn changed_rules_are_persisted_and_unchanged_ones_are_not_rewritten() {
        let store = Arc::new(FakeStore::default());
        let shared = SharedExclusions::with_store(store.clone());
        let a = vec![rule("principal", "a")];
        assert!(shared.set(a.clone()));
        assert_eq!(store.saves(), 1);
        assert!(!shared.set(a.clone()));
        assert_eq!(store.saves(), 1);
        let b = vec![rule("database", "b")];
        assert!(shared.set(b.clone()));
        assert_eq!(store.saves(), 2);
        assert_eq!(store.load().unwrap(), Some(b));
    }

    #[test]
    fn empty_first_fetch_is_persisted_when_nothing_is_on_disk() {
        let store = Arc::new(FakeStore::default());
        let shared = SharedExclusions::with_store(store.clone());
        assert!(!shared.set(vec![]));
        assert_eq!(store.load().unwrap(), Some(vec![]));
    }

    #[test]
    fn file_store_round_trips_atomically_and_replaces_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("exclusions.json");
        let store = FileRuleStore::new(&path);
        assert_eq!(store.load().unwrap(), None);
        store.save(&[rule("principal", "a")]).unwrap();
        let b = vec![rule("database", "b*"), rule("object", "dbo.[*]x")];
        store.save(&b).unwrap();
        assert_eq!(store.load().unwrap(), Some(b));
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("exclusions.json")]);
    }

    #[tokio::test]
    async fn corrupt_file_counts_as_no_persisted_rules() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("exclusions.json");
        std::fs::write(&path, b"{not json").unwrap();
        let store = FileRuleStore::new(&path);
        assert!(store.load().unwrap_err().contains("corrupt"));
        let shared = SharedExclusions::with_store(Arc::new(store));
        assert!(shared.get().is_empty());
        let waiting = shared.clone();
        let wait = tokio::spawn(async move { waiting.wait_first(SHORT).await });
        tokio::time::sleep(SHORT * 4).await;
        assert!(!wait.is_finished(), "a corrupt file was used as rules");
        // The next fetch replaces the corrupt file.
        shared.set(vec![rule("principal", "a")]);
        assert_eq!(wait.await.unwrap(), RuleSource::Fetched);
        assert_eq!(
            FileRuleStore::new(&path).load().unwrap(),
            Some(vec![rule("principal", "a")])
        );
    }
}
