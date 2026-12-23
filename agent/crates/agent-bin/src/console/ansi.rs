//! Removes terminal escape sequences from child-process output before it is stored in the
//! console's output panes.

/// Removes CSI (colors, cursor movement), OSC (window titles) and stray ESC sequences, and
/// keeps only the last segment of a line rewritten with carriage returns (progress output).
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.peek() {
                // CSI: ESC [ parameters/intermediates final byte (0x40..=0x7e).
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&c) {
                            break;
                        }
                    }
                }
                // OSC: ESC ] ... BEL or ST (ESC \).
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\u{7}' {
                            break;
                        }
                        if c == '\u{1b}' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                // Stray ESC: drop it and keep the following text.
                _ => {}
            },
            // A carriage return rewrites the line: keep only the last segment.
            '\r' => out.clear(),
            _ => out.push(c),
        }
    }
    out
}

/// Text safe to print: what a service wrote cannot drive the terminal. Colour sequences
/// are removed; every other control character but the line break is shown escaped.
pub fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, line) in text.replace("\r\n", "\n").split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        // `strip_ansi` drops what a carriage return would overwrite; a log hides nothing.
        for (j, part) in line.split('\r').enumerate() {
            if j > 0 {
                out.push_str("\\r");
            }
            for c in strip_ansi(part).chars() {
                match c {
                    '\t' => out.push(' '),
                    c if c.is_control() => out.extend(c.escape_default()),
                    c => out.push(c),
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod printable_tests {
    use super::printable;

    #[test]
    fn control_characters_never_reach_the_terminal() {
        let hostile = "a\x1b]0;owned\x07b\x1b[2Jc\rd\u{9b}31me\x08f\x7f\ng\th";
        let shown = printable(hostile);
        assert!(
            shown.chars().all(|c| c == '\n' || !c.is_control()),
            "{shown:?}"
        );
        assert_eq!(shown.lines().count(), 2);
        for kept in ["a", "b", "c", "d", "f", "g h"] {
            assert!(shown.contains(kept), "{kept} in {shown:?}");
        }
        assert_eq!(printable("ordinary línea ✓"), "ordinary línea ✓");
    }
}

#[cfg(test)]
mod tests {
    use super::strip_ansi;

    fn cases() -> Vec<(&'static str, &'static str)> {
        vec![
            (
                // The exact line from the report: dim timestamp, green INFO, dim target.
                "\u{1b}[2m2026-12-23T14:12:48Z\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m \u{1b}[2mtiberius::client::connection\u{1b}[0m:\u{1b}[0m Performing a TLS handshake",
                "2026-12-23T14:12:48Z  INFO tiberius::client::connection: Performing a TLS handshake",
            ),
            (
                "\u{1b}[33m WARN\u{1b}[0m rustls::client: bad certificate",
                " WARN rustls::client: bad certificate",
            ),
            ("\u{1b}]0;agent check\u{7}[OK]   done", "[OK]   done"),
            ("\u{1b}]2;title\u{1b}\\hello", "hello"),
            ("Progress 10%\rProgress 50%\rProgress 100%", "Progress 100%"),
            ("[OK]   SQL Server db: connected", "[OK]   SQL Server db: connected"),
            ("[INFO] instance id: prod-1", "[INFO] instance id: prod-1"),
            ("stray \u{1b}escape", "stray escape"),
            ("truncated \u{1b}[31", "truncated "),
            ("", ""),
        ]
    }

    #[test]
    fn removes_escape_sequences_and_keeps_the_last_progress_segment() {
        for (input, expected) in cases() {
            assert_eq!(strip_ansi(input), expected, "input: {input:?}");
        }
    }
}
