//! Help text of the instance form: named instances and the per-instance agent
//! service name. Pure (no GPUI), unit tested.

use std::fmt;
use std::ops::Deref;

use crate::i18n;

/// A localized text that keeps the constant's `&str`-like API for callers
/// outside this module (`format!` and `str` methods).
pub struct LocalizedText(&'static str);

impl fmt::Display for LocalizedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(i18n::t(self.0))
    }
}

impl Deref for LocalizedText {
    type Target = str;

    fn deref(&self) -> &str {
        i18n::t(self.0)
    }
}

/// Help of the Host field: a named instance needs an explicit port.
pub const NAMED_INSTANCE_HELP: LocalizedText = LocalizedText("instance_help.named_instance_help");

const MAX_SUFFIX_LEN: usize = 32;
const HASH_LEN: usize = 9;

fn suffix_unsafe(c: char) -> bool {
    !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

fn fnv1a32(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

/// Per-instance suffix of the agent service name, the same rule as
/// `factory.ServiceSuffix` in the control plane: the id itself when it is
/// lowercase-safe and short, otherwise a sanitised prefix plus the FNV-1a hash
/// of the original id. `None` for an empty id.
pub fn service_suffix(instance_id: &str) -> Option<String> {
    if instance_id.is_empty() {
        return None;
    }
    if instance_id.len() <= MAX_SUFFIX_LEN && !instance_id.chars().any(suffix_unsafe) {
        return Some(instance_id.to_string());
    }
    let mut prefix = String::new();
    for c in instance_id.chars() {
        if prefix.len() == MAX_SUFFIX_LEN - HASH_LEN {
            break;
        }
        if c.is_ascii_uppercase() {
            prefix.push(c.to_ascii_lowercase());
        } else if suffix_unsafe(c) {
            prefix.push('_');
        } else {
            prefix.push(c);
        }
    }
    Some(format!("{prefix}-{:08x}", fnv1a32(instance_id.as_bytes())))
}

/// Line of the instance form with the Windows service of this instance's agent.
pub fn service_name_line(instance_id: &str) -> String {
    match service_suffix(instance_id.trim()) {
        Some(suffix) => i18n::t_fmt("instance_help.service_name_line", &[("suffix", &suffix)]),
        None => i18n::t("instance_help.service_name_line_none").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_suffix_matches_the_control_plane_rule() {
        // Rows of control-plane/internal/factory/testdata/service_suffix_cases.tsv.
        for (id, want) in [
            ("sql-01", "sql-01"),
            ("SQL-01", "sql-01-aca38e79"),
            ("a.b", "a_b-108bf50c"),
            ("srv.corp.local", "srv_corp_local-e1af09ad"),
            ("SQLPROD01_INST2", "sqlprod01_inst2-4b11bb78"),
            (
                "123456789012345678901234567890ab",
                "123456789012345678901234567890ab",
            ),
            (
                "123456789012345678901234567890abc",
                "12345678901234567890123-42505ab4",
            ),
            (
                "this-is-a-very-long-instance-identifier-0001",
                "this-is-a-very-long-ins-6a819ce2",
            ),
            ("ñandú-1", "_and_-1-0091b119"),
        ] {
            assert_eq!(service_suffix(id).as_deref(), Some(want), "{id}");
        }
        assert_eq!(service_suffix(""), None);
    }

    #[test]
    fn service_name_line_names_the_service_or_asks_for_an_id() {
        assert_eq!(
            service_name_line("SQL-01"),
            "Servicio del agente en Windows: SqlAuditAgent$sql-01-aca38e79"
        );
        assert_eq!(
            service_name_line("  "),
            "Servicio del agente en Windows: SqlAuditAgent$<sufijo del ID> (se muestra al indicar el ID)"
        );
    }

    #[test]
    fn named_instance_help_requires_an_explicit_port() {
        assert!(NAMED_INSTANCE_HELP.contains("HOST\\INSTANCIA"));
        assert!(NAMED_INSTANCE_HELP.contains("puerto"));
    }
}
