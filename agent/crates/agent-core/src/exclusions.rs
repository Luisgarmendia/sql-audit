//! Central exclusion rules: translated to SQL so excluded rows never leave SQL Server.
//! No I/O; the source binds the produced parameters.
//!
//! Rule fields and the columns they test (all case-insensitive, NULL treated as ''):
//! - `principal`: `server_principal_name`; `database`: `database_name`;
//!   `client_host`: `client_ip`; `application`: `application_name`.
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
//! Unknown fields, empty or oversized patterns and rules beyond [`MAX_RULES`] are ignored.
//! The agent's own polling application is always excluded, whatever the rules say.

use crate::pb::ExclusionRule;
use crate::sqlserver_map::{action_names, known_class_types, ClassTypes};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// Application name of the agent's own SQL connection; its rows are always excluded.
pub const SELF_APPLICATION: &str = "SQL Audit Agent";
/// Refresh interval when the server gives none (or a non-positive value).
pub const DEFAULT_REFRESH: Duration = Duration::from_secs(60);
/// Smallest refresh interval honoured.
pub const MIN_REFRESH: Duration = Duration::from_secs(10);
/// Rules applied at most (each uses one SQL parameter; the server limit is 2100).
pub const MAX_RULES: usize = 500;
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

/// The latest effective rules, written by the reporter and read by the SQL source.
#[derive(Debug, Clone, Default)]
pub struct SharedExclusions(Arc<RwLock<Vec<ExclusionRule>>>);

impl SharedExclusions {
    pub fn get(&self) -> Vec<ExclusionRule> {
        match self.0.read() {
            Ok(rules) => rules.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Replaces the rules; true when they differ from the previous set.
    pub fn set(&self, rules: Vec<ExclusionRule>) -> bool {
        let mut guard = match self.0.write() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let changed = *guard != rules;
        *guard = rules;
        changed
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

/// Extra terms of an `action` rule: the ids (and class types) of every canonical name the
/// glob matches. All literals come from the mapping table, never from the rule.
fn action_terms(pattern: &str) -> Vec<String> {
    let mut terms = Vec::new();
    if glob_matches(pattern, "UNKNOWN") {
        terms.push(format!("{} = ''", trimmed("action_id")));
    }
    let class = "RTRIM(ISNULL(class_type,''))";
    for a in action_names() {
        if !glob_matches(pattern, &a.name) {
            continue;
        }
        let id = format!("{} = '{}'", trimmed("action_id"), a.action_id);
        terms.push(match a.class_types {
            ClassTypes::Any => format!("({id})"),
            ClassTypes::Only(list) => {
                let list: Vec<String> = list.iter().map(|c| format!("'{c}'")).collect();
                format!("({id} AND {class} IN ({}))", list.join(", "))
            }
            ClassTypes::Other => {
                let list: Vec<String> = known_class_types()
                    .iter()
                    .map(|c| format!("'{c}'"))
                    .collect();
                format!("({id} AND {class} NOT IN ({}))", list.join(", "))
            }
        });
    }
    terms
}

/// Builds the predicates for `rules` plus the always-on self-exclusion (first), numbering
/// the parameters from `@P<first_param>`. Patterns only ever travel as bound parameters.
pub fn build_predicates(rules: &[ExclusionRule], first_param: usize) -> Predicates {
    let mut out = Predicates::default();
    let own = ExclusionRule {
        id: "self".into(),
        field: "application".into(),
        pattern: SELF_APPLICATION.into(),
    };
    for rule in std::iter::once(&own).chain(rules.iter()) {
        let pattern = rule.pattern.trim();
        let valid = !pattern.is_empty() && pattern.chars().count() <= MAX_PATTERN_CHARS;
        if !valid || out.params.len() > MAX_RULES {
            out.skipped += 1;
            continue;
        }
        let n = first_param + out.params.len();
        let (operand, is_like) = glob_operand(pattern);
        let like = |e: &str, n: usize| test(e, n, is_like);
        let tests: Vec<String> = match rule.field.trim().to_ascii_lowercase().as_str() {
            "principal" => vec![like(&trimmed("server_principal_name"), n)],
            "database" => vec![like(&trimmed("database_name"), n)],
            "client_host" => vec![like(&trimmed("client_ip"), n)],
            "application" => vec![like(&trimmed("application_name"), n)],
            "object" => vec![like(&object_expr(), n), like(&trimmed("object_name"), n)],
            "action" => {
                let mut t = vec![like(&trimmed("action_id"), n)];
                t.extend(action_terms(pattern));
                t
            }
            _ => {
                out.skipped += 1;
                continue;
            }
        };
        out.sql.push(format!("NOT ({})", tests.join(" OR ")));
        out.params.push(operand);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(field: &str, pattern: &str) -> ExclusionRule {
        ExclusionRule {
            id: "r".into(),
            field: field.into(),
            pattern: pattern.into(),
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
            sql.contains(
                "(LTRIM(RTRIM(ISNULL(action_id,''))) = 'CR' AND \
                 RTRIM(ISNULL(class_type,'')) IN ('U'))"
            ),
            "{sql}"
        );
        assert!(!sql.contains("'AL'") && !sql.contains("'V'"), "{sql}");
        // A fixed name expands to every id carrying it.
        let g = build_predicates(&[rule("action", "grant")], 3).sql[1].clone();
        assert!(g.contains("= 'G')") && g.contains("= 'GWG')"), "{g}");
        // Wildcards span names.
        let all = build_predicates(&[rule("action", "LOGIN_*")], 3).sql[1].clone();
        assert!(
            all.contains("= 'LGIS')") && all.contains("= 'LGIF')"),
            "{all}"
        );
        // Raw ids work through LIKE.
        let raw = build_predicates(&[rule("action", "SL")], 3);
        assert_eq!(raw.params[1], "SL");
        // OBJECT is "any class type not listed".
        let any = build_predicates(&[rule("action", "DROP_OBJECT")], 3).sql[1].clone();
        assert!(
            any.contains("= 'DR' AND RTRIM(ISNULL(class_type,'')) NOT IN ('U'"),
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
        let rules: Vec<_> = (0..MAX_RULES + 3).map(|_| rule("principal", "x")).collect();
        let p = build_predicates(&rules, 3);
        assert_eq!(p.params.len(), MAX_RULES + 1);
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
}
