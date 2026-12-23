//! Per-instance suffix of the agent service name and install directory.
//!
//! Std only, so the desktop setup includes this very file (`#[path]`) and both
//! derive the same suffix. The Go control plane implements the same rule in
//! `control-plane/internal/factory/service_name.go`; both are checked against
//! `control-plane/internal/factory/testdata/service_suffix_cases.tsv`.
#![allow(dead_code)]

/// Prefix of the Windows service of one instance: `SqlAuditAgent$<suffix>`.
pub const SERVICE_PREFIX: &str = "SqlAuditAgent$";
/// Prefix of the systemd unit of one instance: `sqlaudit-agent-<suffix>.service`.
pub const UNIT_PREFIX: &str = "sqlaudit-agent-";

/// Windows service name of `instance_id`.
pub fn windows_service_name(instance_id: &str) -> Option<String> {
    Some(format!("{SERVICE_PREFIX}{}", service_suffix(instance_id)?))
}

/// Longest suffix ever produced.
pub const MAX_SUFFIX_LEN: usize = 32;

/// "-" plus the 8 hex digits appended when an id cannot be used verbatim.
const HASH_LEN: usize = 9;

fn is_safe(c: char) -> bool {
    matches!(c, 'a'..='z' | '0'..='9' | '_' | '-')
}

/// FNV-1a, 32 bit.
fn fnv1a32(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(*b)).wrapping_mul(0x0100_0193)
    })
}

/// Suffix for `instance_id`, or `None` when the id is empty. Only `[a-z0-9_-]`, at
/// most [`MAX_SUFFIX_LEN`] long, deterministic.
///
/// A lowercase-safe id of at most 32 bytes is used as is. Anything else is lowercased,
/// stripped to the safe charset (other characters become `_`), truncated, and followed
/// by `-` and the FNV-1a 32-bit hash of the ORIGINAL id: Windows service names and paths
/// are case-insensitive, so distinct ids must never share a suffix.
pub fn service_suffix(instance_id: &str) -> Option<String> {
    if instance_id.is_empty() {
        return None;
    }
    if instance_id.len() <= MAX_SUFFIX_LEN && instance_id.chars().all(is_safe) {
        return Some(instance_id.to_string());
    }
    let base: String = instance_id
        .chars()
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if is_safe(c) {
                c
            } else {
                '_'
            }
        })
        .take(MAX_SUFFIX_LEN - HASH_LEN)
        .collect();
    Some(format!("{base}-{:08x}", fnv1a32(instance_id.as_bytes())))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CASES: &str = include_str!(
        "../../../../control-plane/internal/factory/testdata/service_suffix_cases.tsv"
    );

    #[test]
    fn matches_the_table_shared_with_the_control_plane() {
        let mut rows = 0;
        for line in CASES
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let (id, want) = line.split_once('\t').expect("tab separated row");
            assert_eq!(service_suffix(id).as_deref(), Some(want), "id {id:?}");
            rows += 1;
        }
        assert!(rows >= 8, "only {rows} shared rows");
    }

    #[test]
    fn suffix_is_safe_bounded_deterministic_and_collision_free() {
        let ids = [
            "sql-01",
            "SQL-01",
            "Sql-01",
            "sql.01",
            "sql_01",
            "a.b",
            "a_b",
            "a b",
            &"x".repeat(31),
            &"x".repeat(32),
            &"x".repeat(33),
            &format!("{}1", "x".repeat(64)),
            &format!("{}2", "x".repeat(64)),
            "ñandú-1",
            "ñandú_1",
        ];
        let mut seen = std::collections::HashMap::new();
        for id in ids {
            let s = service_suffix(id).unwrap();
            assert!(
                !s.is_empty()
                    && s.len() <= MAX_SUFFIX_LEN
                    && s.bytes()
                        .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-')),
                "{id:?} -> {s:?}"
            );
            assert_eq!(service_suffix(id).unwrap(), s);
            assert_eq!(seen.insert(s.clone(), id), None, "{id:?} collides on {s:?}");
        }
    }

    #[test]
    fn service_name_is_prefix_plus_suffix() {
        assert_eq!(
            windows_service_name("sql-01").as_deref(),
            Some("SqlAuditAgent$sql-01")
        );
        assert_eq!(windows_service_name(""), None);
    }

    #[test]
    fn plain_ids_stay_readable_and_empty_is_rejected() {
        assert_eq!(service_suffix("sql-01").as_deref(), Some("sql-01"));
        assert_eq!(service_suffix(""), None);
    }
}
