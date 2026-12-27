//! Who besides administrators and SYSTEM can write a folder the elevated command runs
//! code from, or replace it through one of its parents.

#![allow(dead_code)]

use crate::i18n;
use std::path::Path;

const SYSTEM: &str = "S-1-5-18";
const ADMINISTRATORS: &str = "S-1-5-32-544";
const TRUSTED_INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

/// SYSTEM, Administrators, TrustedInstaller and the CREATOR OWNER placeholder.
const TRUSTED: [&str; 4] = [SYSTEM, ADMINISTRATORS, TRUSTED_INSTALLER, "S-1-3-0"];
/// Principals allowed to hold write rights on the agent data directory, besides the
/// account the agent runs as.
const DATA_DIR_TRUSTED: [&str; 3] = [SYSTEM, ADMINISTRATORS, TRUSTED_INSTALLER];

/// Rights that let someone alter a protected folder or file itself (`F`): write, append,
/// attributes, delete child, delete, change permissions or owner, generic write/all.
const WRITE_ITSELF: u32 = 0x2 | 0x4 | 0x10 | 0x40 | 0x100 | 0x000D_0000 | 0x5000_0000;
/// Rights on a parent (`P`) that let someone replace what is below it.
const REPLACE_CHILD: u32 = 0x40 | 0x000D_0000 | 0x1000_0000;
/// The same on a volume root (`R`), which cannot itself be deleted or renamed.
const REPLACE_IN_ROOT: u32 = 0x40 | 0x000C_0000 | 0x1000_0000;

/// One way someone other than administrators can change what the command would run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// `F` the folder or file itself, `P` a parent, `R` the volume root.
    pub level: char,
    pub path: String,
    pub sid: String,
    /// The finding is the ownership, not a permission entry.
    pub owner: bool,
}

/// The findings of a report of `O|level|path|owner` and `A|level|path|sid|rights` lines.
/// A line that cannot be read counts as a finding, and an owner without any access rule
/// (for example a NULL DACL) does too.
pub fn untrusted_writers(report: &str) -> Vec<Finding> {
    untrusted_writers_with(report, |sid| TRUSTED.contains(&sid))
}

/// Findings for the agent data directory: besides SYSTEM, Administrators and
/// TrustedInstaller only the account the agent runs as may own it or hold write or
/// modify rights.
pub fn untrusted_data_dir_writers(report: &str, current_user: &str) -> Vec<Finding> {
    untrusted_writers_with(report, |sid| {
        DATA_DIR_TRUSTED.contains(&sid)
            || (!current_user.is_empty() && sid.eq_ignore_ascii_case(current_user))
    })
}

fn untrusted_writers_with(report: &str, trusted: impl Fn(&str) -> bool) -> Vec<Finding> {
    let unreadable = |line: &str| Finding {
        level: '?',
        path: line.to_string(),
        sid: String::new(),
        owner: false,
    };
    let finding = |line: &str| -> Option<Finding> {
        let found = |level: &str, path: &str, sid: &str, owner| Finding {
            level: level.chars().next().unwrap_or('?'),
            path: path.to_string(),
            sid: sid.to_string(),
            owner,
        };
        match line.split('|').collect::<Vec<_>>()[..] {
            ["O", level @ ("F" | "P" | "R"), path, sid] => {
                (!trusted(sid)).then(|| found(level, path, sid, true))
            }
            ["A", level @ ("F" | "P" | "R"), path, sid, rights] => {
                let mask = match level {
                    "F" => WRITE_ITSELF,
                    "P" => REPLACE_CHILD,
                    _ => REPLACE_IN_ROOT,
                };
                match rights.parse::<u32>() {
                    Ok(rights) => (!trusted(sid) && rights & mask != 0)
                        .then(|| found(level, path, sid, false)),
                    Err(_) => Some(unreadable(line)),
                }
            }
            _ => Some(unreadable(line)),
        }
    };
    let lines: Vec<&str> = report
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return vec![unreadable(i18n::t("winacl.unreadable"))];
    }
    let acl_entries: Vec<(char, &str)> = lines
        .iter()
        .filter_map(|line| match line.split('|').collect::<Vec<_>>()[..] {
            ["A", level @ ("F" | "P" | "R"), path, _sid, _rights] => {
                Some((level.chars().next().unwrap_or('?'), path))
            }
            _ => None,
        })
        .collect();
    let has_acl = |level: &str, path: &str| {
        let level = level.chars().next().unwrap_or('?');
        acl_entries.iter().any(|(l, p)| *l == level && *p == path)
    };
    let mut findings = Vec::new();
    for line in lines {
        let parsed = line.split('|').collect::<Vec<_>>();
        let owner_only = match parsed[..] {
            ["O", level @ ("F" | "P" | "R"), path, sid] => trusted(sid) && !has_acl(level, path),
            _ => false,
        };
        if owner_only {
            findings.push(unreadable(parsed[2]));
        } else if let Some(finding) = finding(line) {
            findings.push(finding);
        }
    }
    findings
}

/// What is unsafe and the exact commands that fix it, in plain text.
pub fn explain(findings: &[Finding]) -> String {
    let mut problems = String::new();
    let mut fixes: Vec<String> = Vec::new();
    for f in findings {
        let (path, sid) = (&f.path, &f.sid);
        let commands = if f.level == '?' {
            problems.push_str(&i18n::t_fmt(
                "winacl.problem_unreadable",
                &[("path", path.as_str())],
            ));
            Vec::new()
        } else if f.owner {
            problems.push_str(&i18n::t_fmt(
                "winacl.problem_owner",
                &[("sid", sid.as_str()), ("path", path.as_str())],
            ));
            vec![format!("icacls \"{path}\" /setowner *S-1-5-32-544")]
        } else {
            problems.push_str(&i18n::t_fmt(
                "winacl.problem_writer",
                &[("sid", sid.as_str()), ("path", path.as_str())],
            ));
            let read = if path.to_ascii_lowercase().ends_with(".exe") {
                "RX"
            } else {
                "(OI)(CI)RX"
            };
            vec![
                format!("icacls \"{path}\" /inheritance:d"),
                format!("icacls \"{path}\" /remove:g *{sid}"),
                format!("icacls \"{path}\" /grant \"*{sid}:{read}\""),
            ]
        };
        for command in commands {
            if !fixes.contains(&command) {
                fixes.push(command);
            }
        }
    }
    let fixes = fixes.join("\n  ");
    i18n::t_fmt(
        "winacl.explain_footer",
        &[("problems", &problems), ("fixes", &fixes)],
    )
}

/// Whether an install goes on: an `existing` agent is always updated, with a warning, so
/// nobody is left unable to update; a new one is refused with the explanation.
pub fn verdict(existing: bool, findings: &[Finding]) -> Result<Option<String>, String> {
    if findings.is_empty() {
        Ok(None)
    } else if existing {
        let explanation = explain(findings);
        Ok(Some(i18n::t_fmt(
            "winacl.update_warning",
            &[("explanation", &explanation)],
        )))
    } else {
        Err(explain(findings))
    }
}

/// Rejects a config folder whose findings are not empty, always failing closed and
/// naming the folder.
pub fn require_config_dir(dir: &Path, findings: &[Finding]) -> Result<(), String> {
    verdict(false, findings)
        .map(|_| ())
        .map_err(|why| format!("{}: {why}", dir.display()))
}

/// Rejects a data directory whose findings are not empty, always failing closed and
/// naming the directory and the offending account.
pub fn require_data_dir(dir: &Path, findings: &[Finding]) -> Result<(), String> {
    verdict(false, findings).map(|_| ()).map_err(|why| {
        format!(
            "agent data directory {} is writable by another principal: {why}",
            dir.display()
        )
    })
}

/// The warning for an installed agent, given the result of looking at its folder.
pub fn location_warning(looked: anyhow::Result<Vec<Finding>>) -> Option<String> {
    match looked {
        Ok(findings) => verdict(true, &findings).ok().flatten(),
        Err(e) => Some(i18n::t_fmt(
            "common.permissions_check_failed",
            &[("error", &format!("{e:#}"))],
        )),
    }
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

/// Runs a PowerShell snippet without profile or interactive input.
#[cfg(windows)]
fn run_powershell(script: &str) -> anyhow::Result<String> {
    use anyhow::Context;
    let system = std::env::var_os("SystemRoot").context("SystemRoot is not set")?;
    let exe = Path::new(&system).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let args = ["-NoProfile", "-NonInteractive", "-Command", script].map(String::from);
    crate::install::run_checked(&exe.to_string_lossy(), &args)
        .context(i18n::t("common.permissions_check_failed_bare"))
}

/// PowerShell report of the owner and effective allow entries of `dir` (and `file`
/// in it) and its ancestors.
#[cfg(windows)]
fn acl_report(dir: &Path, file: Option<&Path>) -> anyhow::Result<String> {
    let mut items: Vec<(char, &Path)> = file.map(|f| ('F', f)).into_iter().collect();
    items.push(('F', dir));
    let mut parents = dir.ancestors().skip(1).peekable();
    while let Some(parent) = parents.next() {
        let level = if parents.peek().is_some() { 'P' } else { 'R' };
        items.push((level, parent));
    }
    run_powershell(&acl_script(&items))
}

/// SID of the account the agent process runs as.
#[cfg(windows)]
fn current_user_sid() -> anyhow::Result<String> {
    let out = run_powershell("[Security.Principal.WindowsIdentity]::GetCurrent().User.Value")?;
    let sid = out.trim();
    if !sid.starts_with("S-1-") || sid.chars().any(char::is_whitespace) {
        anyhow::bail!("could not determine the current user SID: {sid:?}");
    }
    Ok(sid.to_string())
}

/// Who else can write `dir` (and `file` in it) or replace it through a parent folder.
/// Read-only.
#[cfg(windows)]
pub fn findings(dir: &Path, file: Option<&Path>) -> anyhow::Result<Vec<Finding>> {
    Ok(untrusted_writers(&acl_report(dir, file)?))
}

/// Findings for the data directory, allowing only SYSTEM, Administrators,
/// TrustedInstaller and the current user to write or modify it.
#[cfg(windows)]
pub fn data_dir_findings(dir: &Path) -> anyhow::Result<Vec<Finding>> {
    use anyhow::Context;
    let report = acl_report(dir, None)?;
    let user = current_user_sid().context("identifying the agent account")?;
    Ok(untrusted_data_dir_writers(&report, &user))
}

/// Fails, explaining, unless only administrators and SYSTEM can change what is there.
#[cfg(windows)]
pub fn require_admin_only(dir: &Path, file: Option<&Path>) -> anyhow::Result<()> {
    let found = findings(dir, file)?;
    if !found.is_empty() {
        anyhow::bail!("{}", explain(&found));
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
        let _lang = crate::i18n::use_lang(crate::i18n::Lang::Es);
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
        assert_eq!(untrusted_writers(&report), Vec::new());
    }

    #[test]
    fn untrusted_writers_refuses_a_missing_access_rule_list() {
        let report = format!("O|F|C:\\config|{ADMINS}");
        assert!(!untrusted_writers(&report).is_empty(), "{report}");
        let mixed = format!(
            "O|F|d|{ADMINS}\nA|F|d|{ADMINS}|{}\nO|P|p|{INSTALLER}",
            0x001F_01FF_u32
        );
        assert!(!untrusted_writers(&mixed).is_empty(), "{mixed}");
    }

    const PERSON: &str = "S-1-5-21-1-2-3-1001";
    const OTHER_USER: &str = "S-1-5-21-1-2-3-2002";
    const EVERYONE: &str = "S-1-1-0";
    const FULL: u32 = 0x001F_01FF;

    #[test]
    fn data_dir_allows_the_current_user_owner_and_trusted_writers() {
        let _lang = crate::i18n::use_lang(crate::i18n::Lang::En);
        let dir = Path::new(r"C:\ProgramData\SQLAudit\data");
        let owner_only = format!(
            "O|F|{}|{PERSON}\nA|F|{}|{PERSON}|{MODIFY}",
            dir.display(),
            dir.display()
        );
        let findings = untrusted_data_dir_writers(&owner_only, PERSON);
        assert_eq!(findings, Vec::new());
        assert_eq!(require_data_dir(dir, &findings), Ok(()));

        let with_trusted = format!(
            "O|F|{}|{SYSTEM}\nA|F|{}|{SYSTEM}|{FULL}\nA|F|{}|{ADMINS}|{FULL}\n\
             A|F|{}|{INSTALLER}|{FULL}\nA|F|{}|{PERSON}|{MODIFY}",
            dir.display(),
            dir.display(),
            dir.display(),
            dir.display(),
            dir.display()
        );
        assert_eq!(
            untrusted_data_dir_writers(&with_trusted, PERSON),
            Vec::new()
        );
    }

    #[test]
    fn data_dir_rejects_a_non_broad_user_sid_with_write() {
        let _lang = crate::i18n::use_lang(crate::i18n::Lang::En);
        let dir = Path::new(r"C:\ProgramData\SQLAudit\data");
        let report = format!(
            "O|F|{}|{PERSON}\nA|F|{}|{PERSON}|{MODIFY}\nA|F|{}|{OTHER_USER}|{MODIFY}",
            dir.display(),
            dir.display(),
            dir.display()
        );
        let findings = untrusted_data_dir_writers(&report, PERSON);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].sid, OTHER_USER);
        assert!(!findings[0].owner);
        let error = require_data_dir(dir, &findings).unwrap_err();
        assert!(error.contains(&dir.display().to_string()), "{error}");
        assert!(error.contains(OTHER_USER), "{error}");
    }

    #[test]
    fn data_dir_rejects_everyone_with_full_control() {
        let _lang = crate::i18n::use_lang(crate::i18n::Lang::En);
        let dir = Path::new(r"C:\ProgramData\SQLAudit\data");
        let report = format!(
            "O|F|{}|{PERSON}\nA|F|{}|{PERSON}|{MODIFY}\nA|F|{}|{EVERYONE}|{FULL}",
            dir.display(),
            dir.display(),
            dir.display()
        );
        let findings = untrusted_data_dir_writers(&report, PERSON);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].sid, EVERYONE);
        let error = require_data_dir(dir, &findings).unwrap_err();
        assert!(error.contains(&dir.display().to_string()), "{error}");
        assert!(error.contains(EVERYONE), "{error}");
    }

    #[test]
    fn data_dir_rejects_a_null_dacl_even_when_the_owner_is_allowed() {
        let _lang = crate::i18n::use_lang(crate::i18n::Lang::En);
        let dir = Path::new(r"C:\ProgramData\SQLAudit\data");
        let report = format!("O|F|{}|{PERSON}", dir.display());
        let findings = untrusted_data_dir_writers(&report, PERSON);
        assert_eq!(findings.len(), 1, "{findings:?}");
        let error = require_data_dir(dir, &findings).unwrap_err();
        assert!(error.contains(&dir.display().to_string()), "{error}");
        assert!(error.contains("writable"), "{error}");
    }

    /// A file owned by one member of Administrators: the elevated command refuses it and
    /// says how to fix it; an upgrade goes on with that warning; a new install does not.
    #[test]
    fn a_config_folder_is_never_trusted_when_findings_exist() {
        let _lang = crate::i18n::use_lang(crate::i18n::Lang::En);
        let dir = Path::new(r"C:\ProgramData\agent config");
        assert_eq!(require_config_dir(dir, &[]), Ok(()));
        let found = untrusted_writers(&format!("A|F|{}|{USERS}|{MODIFY}", dir.display()));
        let text = require_config_dir(dir, &found).unwrap_err();
        assert!(text.contains("agent config"), "{text}");
        assert!(text.contains("can modify"), "{text}");
    }

    #[test]
    fn a_file_owned_by_an_individual_administrator_never_blocks_an_upgrade() {
        let _lang = crate::i18n::use_lang(crate::i18n::Lang::Es);
        let found = untrusted_writers(&format!("O|F|C:\\a b\\agent-bin.exe|{PERSON}"));
        assert_eq!(found.len(), 1);
        let text = explain(&found);
        assert!(
            text.contains("icacls \"C:\\a b\\agent-bin.exe\" /setowner *S-1-5-32-544"),
            "{text}"
        );
        let warning = verdict(true, &found).unwrap().unwrap();
        assert!(
            warning.contains("/setowner") && warning.contains("sqlaudit-agent"),
            "{warning}"
        );
        assert!(verdict(false, &found).unwrap_err().contains("/setowner"));
        for existing in [true, false] {
            assert_eq!(verdict(existing, &[]), Ok(None));
        }
    }

    #[test]
    fn a_parent_users_can_modify_is_explained_with_the_exact_commands() {
        let _lang = crate::i18n::use_lang(crate::i18n::Lang::Es);
        let found = untrusted_writers(&format!("A|P|D:\\Agents|{USERS}|{MODIFY}"));
        assert!(verdict(true, &found).unwrap().is_some());
        let text = verdict(false, &found).unwrap_err();
        for part in [
            "mueva",
            "icacls \"D:\\Agents\" /inheritance:d",
            "icacls \"D:\\Agents\" /remove:g *S-1-5-11",
            "icacls \"D:\\Agents\" /grant \"*S-1-5-11:(OI)(CI)RX\"",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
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

    #[test]
    fn acl_explanations_switch_to_english_without_spanish_leftovers() {
        let _lang = crate::i18n::use_lang(crate::i18n::Lang::En);
        let found = untrusted_writers(&format!("A|P|D:\\Agents|{USERS}|{MODIFY}"));
        let text = verdict(false, &found).unwrap_err();
        assert!(text.contains("The agent location is not secure"), "{text}");
        assert!(text.contains("can modify D:\\Agents"), "{text}");
        assert!(
            !text.contains("mueva") && !text.contains("permisos"),
            "{text}"
        );
        let warning = verdict(true, &found).unwrap().unwrap();
        assert!(warning.contains("The update continues"), "{warning}");
        let err = location_warning(Err(anyhow::anyhow!("boom"))).unwrap();
        assert!(err.contains("could not check permissions"), "{err}");
        assert_eq!(untrusted_writers("")[0].path, "no readable permissions");
    }
}
