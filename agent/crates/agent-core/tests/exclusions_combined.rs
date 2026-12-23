//! Combined exclusion rules: every condition of one rule must match.

use agent_core::pb::{ExclusionCondition, ExclusionRule};
use agent_core::{build_predicates, FileRuleStore, RuleStore};

fn cond(field: &str, pattern: &str) -> ExclusionCondition {
    ExclusionCondition {
        field: field.into(),
        pattern: pattern.into(),
    }
}

fn combined(conditions: &[(&str, &str)]) -> ExclusionRule {
    ExclusionRule {
        id: "c".into(),
        conditions: conditions.iter().map(|(f, p)| cond(f, p)).collect(),
        ..Default::default()
    }
}

fn single(field: &str, pattern: &str) -> ExclusionRule {
    ExclusionRule {
        id: "s".into(),
        field: field.into(),
        pattern: pattern.into(),
        ..Default::default()
    }
}

fn column(name: &str) -> String {
    format!("LTRIM(RTRIM(ISNULL({name},''))) COLLATE Latin1_General_CI_AS")
}

fn present(name: &str) -> String {
    format!("LTRIM(RTRIM(ISNULL({name},''))) <> ''")
}

#[test]
fn a_combined_rule_is_one_negated_conjunction_that_needs_every_value_present() {
    let p = build_predicates(
        &[combined(&[("principal", "svc"), ("host_name", "WS*")])],
        7,
    );
    assert_eq!(p.skipped, 0);
    assert_eq!(p.params[1..], ["svc", "WS%"]);
    assert_eq!(
        p.sql[1],
        format!(
            "NOT (({} AND ({} = @P8)) AND ({} AND ({} LIKE @P9 ESCAPE '\\')))",
            present("server_principal_name"),
            column("server_principal_name"),
            present("host_name"),
            column("host_name"),
        )
    );
}

#[test]
fn twenty_conditions_bind_twenty_parameters_in_one_predicate() {
    let fields = [
        "principal",
        "database",
        "action",
        "object",
        "client_host",
        "application",
        "host_name",
    ];
    let patterns: Vec<String> = (0..20).map(|i| format!("*v{i}*")).collect();
    let conditions: Vec<(&str, &str)> = patterns
        .iter()
        .enumerate()
        .map(|(i, p)| (fields[i % fields.len()], p.as_str()))
        .collect();
    let p = build_predicates(&[combined(&conditions)], 3);
    assert_eq!((p.sql.len(), p.params.len(), p.skipped), (2, 21, 0));
    let sql = &p.sql[1];
    assert!(sql.starts_with("NOT (("), "{sql}");
    for i in 0..20 {
        assert_eq!(p.params[i + 1], format!("%v{i}%"));
        assert!(sql.contains(&format!("@P{} ESCAPE", i + 4)), "{i}: {sql}");
    }
    assert!(!sql.contains("@P24"), "{sql}");
}

#[test]
fn a_rule_with_one_bad_condition_is_ignored_whole() {
    for bad in [("nope", "x"), ("database", "  ")] {
        let p = build_predicates(&[combined(&[("principal", "a"), bad])], 3);
        assert_eq!(
            (p.sql.len(), p.params.len(), p.skipped),
            (1, 1, 1),
            "{bad:?}"
        );
    }
}

#[test]
fn a_one_condition_host_name_rule_never_matches_an_absent_name() {
    let p = build_predicates(&[single("host_name", "*")], 3);
    assert_eq!(
        p.sql[1],
        format!(
            "NOT (({} AND ({} LIKE @P4 ESCAPE '\\')))",
            present("host_name"),
            column("host_name")
        )
    );
    // The fields that already existed keep treating NULL as empty text.
    let old = build_predicates(&[single("database", "*")], 3);
    assert!(!old.sql[1].contains("<> ''"), "{}", old.sql[1]);
}

#[test]
fn the_budget_counts_parameters_and_never_splits_a_rule() {
    let many: Vec<(&str, &str)> = (0..1999).map(|_| ("principal", "x")).collect();
    let p = build_predicates(
        &[
            combined(&many),
            combined(&[("principal", "a"), ("database", "b")]),
            single("principal", "last"),
        ],
        7,
    );
    // Self exclusion plus 2000 condition parameters; the pair does not fit, whole.
    assert_eq!((p.params.len(), p.skipped), (2001, 1));
    assert_eq!(p.params.last().map(String::as_str), Some("last"));
}

#[test]
fn combined_rules_survive_the_persisted_file_and_old_files_still_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("exclusions.json");
    let store = FileRuleStore::new(&path);
    let rules = vec![
        single("principal", "a"),
        combined(&[("principal", "a"), ("database", "b")]),
    ];
    store.save(&rules).unwrap();
    assert_eq!(store.load().unwrap(), Some(rules));
    std::fs::write(
        &path,
        br#"{"rules":[{"id":"s","field":"principal","pattern":"a"}]}"#,
    )
    .unwrap();
    assert_eq!(store.load().unwrap(), Some(vec![single("principal", "a")]));
}
