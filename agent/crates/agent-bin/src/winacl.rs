//! Who besides administrators and SYSTEM can write a folder the elevated command runs
//! code from, or replace it through one of its parents.

#![allow(dead_code)]

use std::path::Path;

/// SYSTEM, Administrators, TrustedInstaller and the CREATOR OWNER placeholder.
const TRUSTED: [&str; 4] = [
    "S-1-5-18",
    "S-1-5-32-544",
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
    "S-1-3-0",
];

/// Rights that let someone alter a protected folder or file itself (`F`): write, append,
/// attributes, delete child, delete, change permissions or owner, generic write/all.
const WRITE_ITSELF: u32 = 0x2 | 0x4 | 0x10 | 0x40 | 0x100 | 0x000D_0000 | 0x5000_0000;
/// Rights on a parent (`P`) that let someone replace what is below it.
const REPLACE_CHILD: u32 = 0x40 | 0x000D_0000 | 0x1000_0000;
/// The same on a volume root (`R`), which cannot itself be deleted or renamed.
const REPLACE_IN_ROOT: u32 = 0x40 | 0x000C_0000 | 0x1000_0000;

/// The findings of a report of `O|level|path|owner` and `A|level|path|sid|rights` lines.
/// A line that cannot be read counts as a finding.
pub fn untrusted_writers(report: &str) -> Vec<String> {
    let finding = |line: &str| -> Option<String> {
        let trusted = |sid: &str| TRUSTED.contains(&sid);
        match line.split('|').collect::<Vec<_>>()[..] {
            ["O", "F" | "P" | "R", path, sid] => {
                (!trusted(sid)).then(|| format!("{sid} es propietario de {path}"))
            }
            ["A", level @ ("F" | "P" | "R"), path, sid, rights] => {
                let mask = match level {
                    "F" => WRITE_ITSELF,
                    "P" => REPLACE_CHILD,
                    _ => REPLACE_IN_ROOT,
                };
                match rights.parse::<u32>() {
                    Ok(rights) => (!trusted(sid) && rights & mask != 0)
                        .then(|| format!("{sid} puede modificar {path}")),
                    Err(_) => Some(format!("permisos ilegibles: {line}")),
                }
            }
            _ => Some(format!("permisos ilegibles: {line}")),
        }
    };
    let lines: Vec<&str> = report
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return vec!["no se obtuvieron permisos".to_string()];
    }
    lines.into_iter().filter_map(finding).collect()
}

/// PowerShell (no `"`, no module to load) printing the owner and the effective allow
/// entries of each `(level, path)`.
fn acl_script(items: &[(char, &Path)]) -> String {
    let list: Vec<String> = items
        .iter()
        .map(|(level, path)| {
            let path = path.to_string_lossy().replace('\'', "''");
            format!("@('{level}','{path}')")
        })
        .collect();
    format!(
        "$ErrorActionPreference='Stop'; $t=[Security.Principal.SecurityIdentifier]; \
         foreach($i in @({})){{ $a=(Get-Item -LiteralPath $i[1] -Force).GetAccessControl('Access,Owner'); \
         'O|'+$i[0]+'|'+$i[1]+'|'+$a.GetOwner($t).Value; \
         foreach($r in $a.GetAccessRules($true,$true,$t)){{ \
         if($r.AccessControlType -eq 'Allow' -and -not ($r.PropagationFlags -band 2)){{ \
         'A|'+$i[0]+'|'+$i[1]+'|'+$r.IdentityReference.Value+'|'+\
         [BitConverter]::ToUInt32([BitConverter]::GetBytes([int]$r.FileSystemRights),0) }} }} }}",
        list.join(",")
    )
}

/// Fails unless only administrators and SYSTEM can write `dir` (and `file` in it) and
/// nobody else can replace it through a parent folder. Read-only.
#[cfg(windows)]
pub fn require_admin_only(dir: &Path, file: Option<&Path>) -> anyhow::Result<()> {
    use anyhow::{bail, Context};
    let mut items: Vec<(char, &Path)> = file.map(|f| ('F', f)).into_iter().collect();
    items.push(('F', dir));
    let mut parents = dir.ancestors().skip(1).peekable();
    while let Some(parent) = parents.next() {
        let level = if parents.peek().is_some() { 'P' } else { 'R' };
        items.push((level, parent));
    }
    let system = std::env::var_os("SystemRoot").context("SystemRoot is not set")?;
    let exe = Path::new(&system).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let args = [
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        &acl_script(&items),
    ]
    .map(String::from);
    let report = crate::install::run_checked(&exe.to_string_lossy(), &args)
        .context("no se pudieron comprobar los permisos")?;
    let findings = untrusted_writers(&report);
    if !findings.is_empty() {
        bail!(
            "{} no está protegida (solo administradores y SYSTEM deben poder escribir en ella \
             y en sus carpetas superiores):\n  {}",
            dir.display(),
            findings.join("\n  ")
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYSTEM: &str = "S-1-5-18";
    const ADMINS: &str = "S-1-5-32-544";
    const INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";
    const USERS: &str = "S-1-5-11";
    const MODIFY: u32 = 0x0013_01BF;
    const READ: u32 = 0x0012_00A9;
    const APPEND: u32 = 0x4;

    /// Read-only look at real ACLs: a folder of the current user is refused, system
    /// folders are accepted.
    #[cfg(windows)]
    #[test]
    fn real_folders_are_judged_by_their_acl() {
        let user = tempfile::tempdir().unwrap();
        let error = require_admin_only(user.path(), None).unwrap_err();
        assert!(error.to_string().contains("puede modificar"), "{error:#}");
        for name in ["ProgramFiles", "SystemRoot"] {
            let dir = std::path::PathBuf::from(std::env::var_os(name).unwrap());
            require_admin_only(&dir, None).unwrap();
        }
    }

    #[test]
    fn administrators_system_and_read_only_entries_are_trusted() {
        let report = format!(
            "O|F|d|{ADMINS}\nA|F|d|{SYSTEM}|{}\nA|F|d|{ADMINS}|{}\nA|F|d|{USERS}|{READ}\n\
             O|P|p|{INSTALLER}\nA|P|p|{USERS}|{APPEND}\nO|R|c|{INSTALLER}\nA|R|c|{USERS}|{APPEND}\n",
            0x001F_01FF_u32, 0x1000_0000_u32
        );
        assert_eq!(untrusted_writers(&report), Vec::<String>::new());
    }

    #[test]
    fn a_user_who_can_write_the_folder_or_replace_it_is_reported() {
        for line in [
            // the agent folder itself: any write
            format!("A|F|d|{USERS}|{APPEND}"),
            format!("A|F|d|{USERS}|{MODIFY}"),
            format!("A|F|d|{USERS}|{}", 0x4000_0000_u32),
            "O|F|d|S-1-5-21-1-2-3-1001".to_string(),
            // a parent: rename, delete a child, take over
            format!("A|P|p|{USERS}|{MODIFY}"),
            format!("A|P|p|{USERS}|{}", 0x40_u32),
            "O|P|p|S-1-5-21-1-2-3-1001".to_string(),
            format!("A|R|c|{USERS}|{}", 0x40_u32),
        ] {
            assert_eq!(untrusted_writers(&line).len(), 1, "{line}");
        }
        assert!(
            untrusted_writers("garbage").len() == 1,
            "unreadable is not trusted"
        );
    }
}
