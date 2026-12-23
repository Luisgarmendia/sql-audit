//! Appending and removing one folder in the raw data of the machine `Path` registry value.
//!
//! Std only, so the platform installer includes this very file (`#[path]`).
#![allow(dead_code)] // only Windows edits a registry value

pub fn utf16(bytes: &[u8]) -> Vec<u16> {
    let mut units: Vec<u16> = bytes
        // Not `chunks_exact`/`as_chunks`: the two workspaces that build this file have
        // different minimum compiler versions.
        .chunks(2)
        .filter(|c| c.len() == 2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    while units.last() == Some(&0) {
        units.pop();
    }
    units
}

pub fn registry_bytes(units: &[u16]) -> Vec<u8> {
    units
        .iter()
        .chain([&0])
        .flat_map(|u| u.to_le_bytes())
        .collect()
}

fn is_entry(segment: &[u16], dir: &str) -> bool {
    String::from_utf16_lossy(segment)
        .trim_matches('"')
        .trim_end_matches('\\')
        .eq_ignore_ascii_case(dir.trim_end_matches('\\'))
}

const SEMICOLON: u16 = b';' as u16;

/// Raw registry data of `Path` with `dir` appended; `None` when it is already there.
/// Every other byte is kept.
pub fn path_with(data: &[u8], dir: &str) -> Option<Vec<u8>> {
    let mut units = utf16(data);
    if units.split(|u| *u == SEMICOLON).any(|s| is_entry(s, dir)) {
        return None;
    }
    // A value ending in `;` keeps doing so, so removing `dir` restores it exactly.
    let trailing = units.last() == Some(&SEMICOLON);
    if !trailing && !units.is_empty() {
        units.push(SEMICOLON);
    }
    units.extend(dir.encode_utf16());
    if trailing {
        units.push(SEMICOLON);
    }
    Some(registry_bytes(&units))
}

/// Raw registry data of `Path` without the entries naming `dir`; `None` when absent.
pub fn path_without(data: &[u8], dir: &str) -> Option<Vec<u8>> {
    let units = utf16(data);
    let all: Vec<&[u16]> = units.split(|u| *u == SEMICOLON).collect();
    let kept: Vec<&[u16]> = all.iter().copied().filter(|s| !is_entry(s, dir)).collect();
    (kept.len() != all.len()).then(|| registry_bytes(&kept.join(&SEMICOLON)))
}
