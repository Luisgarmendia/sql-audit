//! `agent.conf` editing: `KEY=VALUE` lines, `#` comments, optional double quotes.
//! Mirrors the agent's parser (agent-bin config.rs): last occurrence of a key wins,
//! quotes are stripped without escapes, ` #` starts a trailing comment.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conf {
    lines: Vec<String>,
    eol: &'static str,
}

fn parse_value(raw: &str) -> String {
    let v = raw.trim();
    if let Some(rest) = v.strip_prefix('"') {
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

fn format_value(value: &str) -> String {
    if value != value.trim()
        || value.contains(" #")
        || value.contains("\t#")
        || value.starts_with('"')
    {
        format!("\"{value}\"")
    } else {
        value.to_string()
    }
}

/// Returns the key of an active (non-comment) `KEY=VALUE` line.
fn line_key(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let (key, value) = trimmed.split_once('=')?;
    Some((key.trim(), value))
}

impl Conf {
    pub fn parse(text: &str) -> Conf {
        Conf {
            lines: text.lines().map(str::to_string).collect(),
            eol: if text.contains("\r\n") { "\r\n" } else { "\n" },
        }
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.lines
            .iter()
            .rev()
            .find_map(|l| line_key(l).filter(|(k, _)| *k == key))
            .map(|(_, v)| parse_value(v))
    }

    /// Active keys in order of first appearance.
    pub fn keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = Vec::new();
        for line in &self.lines {
            if let Some((key, _)) = line_key(line) {
                if !keys.iter().any(|k| k == key) {
                    keys.push(key.to_string());
                }
            }
        }
        keys
    }

    /// Replaces the effective (last) occurrence of `key`, or appends it.
    /// Line breaks in `value` are dropped so a value can never inject new lines.
    pub fn set(&mut self, key: &str, value: &str) {
        let clean: String = value.chars().filter(|c| *c != '\r' && *c != '\n').collect();
        let line = format!("{key}={}", format_value(&clean));
        match self
            .lines
            .iter()
            .rposition(|l| line_key(l).is_some_and(|(k, _)| k == key))
        {
            Some(i) => self.lines[i] = line,
            None => self.lines.push(line),
        }
    }

    /// Removes every active occurrence of `key` (comments are kept).
    pub fn remove(&mut self, key: &str) {
        self.lines
            .retain(|l| !line_key(l).is_some_and(|(k, _)| k == key));
    }

    pub fn to_text(&self) -> String {
        let mut out = self.lines.join(self.eol);
        out.push_str(self.eol);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# header comment\nINSTANCE_ID=srv1\nSQL_HOST=db1 # trailing\nFUTURE_KEY=keep me\n\n# SQL_USER=commented\nSQL_PASSWORD=\"  pad # x \"\n";

    #[test]
    fn reads_values_quotes_and_trailing_comments() {
        let c = Conf::parse(SAMPLE);
        assert_eq!(c.get("SQL_HOST").as_deref(), Some("db1"));
        assert_eq!(c.get("SQL_PASSWORD").as_deref(), Some("  pad # x "));
        assert_eq!(c.get("SQL_USER"), None);
    }

    #[test]
    fn round_trip_preserves_everything_when_unchanged() {
        assert_eq!(Conf::parse(SAMPLE).to_text(), SAMPLE);
    }

    #[test]
    fn set_edits_in_place_and_keeps_comments_and_unknown_keys() {
        let mut c = Conf::parse(SAMPLE);
        c.set("SQL_HOST", "db2");
        c.set("SQL_USER", "audit");
        let text = c.to_text();
        assert!(text.starts_with("# header comment\nINSTANCE_ID=srv1\nSQL_HOST=db2\n"));
        assert!(text.contains("FUTURE_KEY=keep me\n"));
        assert!(text.contains("# SQL_USER=commented\n"));
        assert!(text.ends_with("SQL_PASSWORD=\"  pad # x \"\nSQL_USER=audit\n"));
    }

    #[test]
    fn set_quotes_only_when_needed_and_reads_back() {
        let mut c = Conf::parse("");
        for (v, quoted) in [
            ("plain", false),
            ("pa#ss", false),
            ("a #b", true),
            (" edge", true),
            ("edge ", true),
            ("\"q\"", true),
        ] {
            c.set("K", v);
            assert_eq!(c.to_text().contains("K=\""), quoted, "{v}");
            assert_eq!(c.get("K").as_deref(), Some(v), "{v}");
        }
    }

    #[test]
    fn last_duplicate_wins_and_is_the_one_edited() {
        let mut c = Conf::parse("A=1\nA=2\n");
        assert_eq!(c.get("A").as_deref(), Some("2"));
        c.set("A", "3");
        assert_eq!(c.to_text(), "A=1\nA=3\n");
    }

    #[test]
    fn preserves_crlf_and_strips_injected_newlines() {
        let mut c = Conf::parse("A=1\r\n# c\r\n");
        c.set("B", "x\r\nINJECT=1");
        assert_eq!(c.to_text(), "A=1\r\n# c\r\nB=xINJECT=1\r\n");
    }
}
