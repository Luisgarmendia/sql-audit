//! The `sqlaudit-agent` command: `sqlaudit-agent console` from any administrator
//! terminal (Windows) or with `sudo` (Linux).
//!
//! The command is a copy of this binary under the name [`NAME`], in a folder only
//! administrators/root can write. Invoked by that name it picks an installed instance
//! from the registered services. On Windows it runs that instance's own binary by absolute
//! path, arguments unchanged (no shell, nothing re-parsed), once its folder is proven
//! writable by administrators only. On Linux the service account can write that folder, so
//! root runs nothing from it: the command does the work itself. It holds no configuration
//! and no secret.

// The Windows-only halves (PATH, shortcut) are compiled and tested everywhere.
#![allow(dead_code)]

use crate::i18n;
use crate::plan;
use crate::platform;
use crate::safefs;
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// File name (without `.exe`) under which the binary acts as the command.
pub const NAME: &str = "sqlaudit-agent";
/// Name of the Windows Start menu entry in the active language.
pub fn shortcut_file() -> &'static str {
    i18n::t("command.shortcut_file")
}

/// Value for `Path::join` that resolves the shortcut file name in the active language.
pub struct ShortcutFile;

impl AsRef<Path> for ShortcutFile {
    fn as_ref(&self) -> &Path {
        Path::new(shortcut_file())
    }
}

/// Name of the Windows Start menu entry.
pub const SHORTCUT_FILE: ShortcutFile = ShortcutFile;

fn create_failed(error: &anyhow::Error) -> String {
    i18n::t_fmt(
        "command.create_failed",
        &[("name", NAME), ("error", &format!("{error:#}"))],
    )
}

/// Where the command lives on this host.
pub struct Layout {
    pub exe: PathBuf,
    /// Folder of our own that goes on the machine PATH and is removed with the command
    /// (Windows); `None` when `exe` sits in a system folder already on PATH (Linux).
    pub own_dir: Option<PathBuf>,
    /// Start menu entry (Windows).
    pub shortcut: Option<PathBuf>,
}

/// The system changes besides the file itself (a trait so tests never touch the machine).
pub trait Host {
    fn add_to_path(&self, dir: &str) -> Result<()>;
    fn remove_from_path(&self, dir: &str) -> Result<()>;
    fn create_shortcut(&self, lnk: &Path, command: &Path) -> Result<()>;
    /// Removes a file that may be running (and then its empty folder).
    fn delete_running(&self, exe: &Path, dir: &Path) -> Result<()>;
}

/// One installed agent, as registered with the service manager.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    /// `INSTANCE_ID` of its `agent.conf`, else the service name.
    pub id: String,
    pub service: String,
    pub exe: PathBuf,
}

/// Whether a service (Windows) or unit file (Linux) name belongs to an agent.
pub fn is_agent_service(name: &str) -> bool {
    name.starts_with(plan::SERVICE_PREFIX)
        || (name.starts_with(crate::instance_suffix::UNIT_PREFIX) && name.ends_with(".service"))
        || plan::legacy_installs()
            .iter()
            .any(|l| l.naming.service == name || l.naming.unit == name)
}

/// The installed agents among `services` (name, command line); `conf` reads the
/// `agent.conf` of an install directory.
pub fn instances_from(
    services: &[(String, String)],
    conf: impl Fn(&Path) -> Option<String>,
) -> Vec<Instance> {
    let mut services: Vec<&(String, String)> = services
        .iter()
        .filter(|(name, _)| is_agent_service(name))
        .collect();
    // Per-instance names first, so an old shared service of the same id never wins.
    let shared = |name: &str| {
        plan::legacy_installs()
            .iter()
            .any(|l| l.naming.service == name || l.naming.unit == name)
    };
    services.sort_by_key(|(name, _)| (shared(name), name.clone()));
    let mut out: Vec<Instance> = Vec::new();
    for (service, command) in services {
        let Some(dir) = plan::command_dir(command) else {
            continue;
        };
        let Some(exe) = plan::command_exe(command).map(PathBuf::from) else {
            continue;
        };
        let id = conf(&dir)
            .and_then(|text| plan::conf_instance_id(&text))
            .unwrap_or_else(|| service.clone());
        if out.iter().all(|i| i.id != id) {
            out.push(Instance {
                id,
                service: service.clone(),
                exe,
            });
        }
    }
    out
}

fn listing(instances: &[Instance]) -> String {
    instances
        .iter()
        .map(|i| {
            format!(
                "{}\n",
                i18n::t_fmt(
                    "command.listing",
                    &[("id", i.id.as_str()), ("service", i.service.as_str())]
                )
            )
        })
        .collect()
}

/// The instance to act on; the error is the message for the user.
pub fn pick<'a>(
    instances: &'a [Instance],
    wanted: Option<&str>,
) -> std::result::Result<&'a Instance, String> {
    if instances.is_empty() {
        return Err(i18n::t("command.no_agents").to_string());
    }
    match wanted {
        Some(id) => instances.iter().find(|i| i.id == id).ok_or_else(|| {
            i18n::t_fmt(
                "command.unknown_instance",
                &[("id", id), ("listing", &listing(instances))],
            )
        }),
        None if instances.len() == 1 => Ok(&instances[0]),
        None => Err(i18n::t_fmt(
            "command.several_instances",
            &[("listing", &listing(instances))],
        )),
    }
}

/// Splits a leading `--instance <id>` (the command's own option) from the arguments
/// handed to the agent. A later `--instance` (status, uninstall) also selects the
/// instance and is passed through.
pub fn launcher_args(args: &[String]) -> Result<(Option<String>, Vec<String>)> {
    if args.first().map(String::as_str) == Some("--instance") {
        let id = args
            .get(1)
            .filter(|v| !v.trim().is_empty())
            .context(i18n::t("command.missing_instance_id"))?;
        return Ok((Some(id.clone()), args[2..].to_vec()));
    }
    let wanted = args
        .windows(2)
        .find(|w| w[0] == "--instance")
        .map(|w| w[1].clone());
    Ok((wanted, args.to_vec()))
}

/// Whether this process was started as the command.
pub fn is_launcher(exe: &Path) -> bool {
    exe.file_stem()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case(NAME))
}

/// PowerShell that writes the Start menu entry: a command prompt that runs the console
/// and stays open (so the list of instances can be read). It contains no `"` so it
/// survives the process command line.
pub fn shortcut_script(lnk: &Path, cmd_exe: &str, command: &Path) -> String {
    let quote = |s: &str| s.replace('\'', "''");
    format!(
        "$ErrorActionPreference='Stop'; $q=[char]34; \
         $s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}'); \
         $s.TargetPath='{}'; $s.Arguments='/K '+$q+$q+'{}'+$q+' console'+$q; $s.Save()",
        quote(&lnk.to_string_lossy()),
        quote(cmd_exe),
        quote(&command.to_string_lossy()),
    )
}

/// Marks a `.lnk` as "run as administrator" (`SLDF_RUNAS_USER`, byte 0x15 bit 0x20).
pub fn mark_run_as_admin(lnk: &Path) -> Result<()> {
    let mut bytes = fs::read(lnk).with_context(|| format!("reading {}", lnk.display()))?;
    let flags = bytes
        .get_mut(0x15)
        .with_context(|| format!("{} is not a shortcut", lnk.display()))?;
    *flags |= 0x20;
    fs::write(lnk, bytes).with_context(|| format!("writing {}", lnk.display()))
}

/// Puts a copy of `source` at `exe`, replacing an older one.
fn copy_command(source: &Path, exe: &Path) -> Result<()> {
    let bytes = fs::read(source).with_context(|| format!("reading {}", source.display()))?;
    if fs::read(exe).is_ok_and(|current| current == bytes) {
        return Ok(());
    }
    let dir = exe.parent().context("the command path has no folder")?;
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let staged = dir.join(format!(".{NAME}-{}.new", std::process::id()));
    let placed = (|| -> std::io::Result<()> {
        fs::write(&staged, &bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))?;
        }
        fs::rename(&staged, exe)
    })();
    if placed.is_err() {
        let _ = fs::remove_file(&staged);
    }
    placed.with_context(|| format!("writing {}", exe.display()))
}

/// Creates or refreshes the command, its PATH entry and its shortcut. Returns what
/// failed: nothing here ever fails an installation.
pub fn install(layout: &Layout, source: &Path, host: &dyn Host) -> Vec<String> {
    let mut warnings = Vec::new();
    if let Err(e) = copy_command(source, &layout.exe) {
        warnings.push(create_failed(&e));
    }
    if !layout.exe.is_file() {
        return warnings;
    }
    if let Some(dir) = &layout.own_dir {
        if let Err(e) = host.add_to_path(&dir.to_string_lossy()) {
            let dir = dir.display().to_string();
            let error = format!("{e:#}");
            warnings.push(i18n::t_fmt(
                "command.add_to_path_failed",
                &[("dir", &dir), ("error", &error)],
            ));
        }
    }
    if let Some(lnk) = &layout.shortcut {
        if let Err(e) = host.create_shortcut(lnk, &layout.exe) {
            let error = format!("{e:#}");
            warnings.push(i18n::t_fmt(
                "command.create_shortcut_failed",
                &[("error", &error)],
            ));
        }
    }
    warnings
}

fn remove_if_present(path: &Path) -> std::io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Removes the command, its PATH entry and its shortcut. Returns what failed.
pub fn remove(layout: &Layout, host: &dyn Host) -> Vec<String> {
    let mut warnings = Vec::new();
    if let Some(lnk) = &layout.shortcut {
        if let Err(e) = remove_if_present(lnk) {
            let path = lnk.display().to_string();
            let error = format!("{e}");
            warnings.push(i18n::t_fmt(
                "command.delete_failed",
                &[("path", &path), ("error", &error)],
            ));
        }
    }
    // The platform installer puts sqlaudit-tui in the same folder.
    let shared = layout.own_dir.as_ref().is_some_and(|dir| {
        fs::read_dir(dir).is_ok_and(|entries| {
            entries.flatten().any(|e| {
                let name = e.file_name();
                Some(name.as_os_str()) != layout.exe.file_name()
                    && !name.to_string_lossy().starts_with('.')
            })
        })
    });
    if let Some(dir) = layout.own_dir.as_ref().filter(|_| !shared) {
        if let Err(e) = host.remove_from_path(&dir.to_string_lossy()) {
            let dir = dir.display().to_string();
            let error = format!("{e:#}");
            warnings.push(i18n::t_fmt(
                "command.remove_from_path_failed",
                &[("dir", &dir), ("error", &error)],
            ));
        }
    }
    match (remove_if_present(&layout.exe), &layout.own_dir) {
        (Ok(()), Some(dir)) => {
            let _ = fs::remove_dir(dir); // only when empty
        }
        (Ok(()), None) => {}
        // Windows: the command is the running process (console or uninstall through it).
        (Err(_), Some(dir)) => {
            if let Err(e) = host.delete_running(&layout.exe, dir) {
                let path = layout.exe.display().to_string();
                let error = format!("{e:#}");
                warnings.push(i18n::t_fmt(
                    "command.delete_failed",
                    &[("path", &path), ("error", &error)],
                ));
            }
        }
        (Err(e), None) => {
            let path = layout.exe.display().to_string();
            let error = format!("{e}");
            warnings.push(i18n::t_fmt(
                "command.delete_failed",
                &[("path", &path), ("error", &error)],
            ));
        }
    }
    warnings
}

/// Creates the command for the agent just installed from `source`.
pub fn install_system(source: &Path) -> Vec<String> {
    if cfg!(unix) {
        match installed_instances() {
            Ok(all) if !from_instance_dir(source, &all) => {}
            Ok(_) => {
                return vec![i18n::t_fmt(
                    "command.install_from_instance_dir",
                    &[("name", NAME)],
                )]
            }
            Err(e) => return vec![create_failed(&e)],
        }
    }
    match platform::command_layout() {
        Ok(layout) => install(&layout, source, &platform::CommandHost),
        Err(e) => vec![create_failed(&e)],
    }
}

/// Removes the command when no agent is registered any more. When that cannot be told,
/// it is kept.
pub fn cleanup_system() -> Vec<String> {
    let none_left = platform::agent_services()
        .map(|s| instances_from(&s, |_| None).is_empty())
        .map_err(|e| {
            i18n::t_fmt(
                "command.cleanup_check_failed",
                &[("error", &format!("{e:#}"))],
            )
        });
    match (none_left, platform::command_layout()) {
        (Ok(true), Ok(layout)) => remove(&layout, &platform::CommandHost),
        (Ok(_), _) => Vec::new(),
        (Err(e), _) => vec![e],
    }
}

/// Prints warnings; success when there are none.
pub fn report(warnings: &[String]) -> ExitCode {
    for w in warnings {
        eprintln!("warning: {w}");
    }
    if warnings.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `agent-bin command install|cleanup`.
pub fn run(args: &[String]) -> Result<ExitCode> {
    let action = match args {
        [a] if a == "install" || a == "cleanup" => a.as_str(),
        _ => bail!("use: command install | command cleanup"),
    };
    platform::require_privileges()?;
    let warnings = if action == "install" {
        let exe = std::env::current_exe().context("locating the running executable")?;
        install_system(&exe)
    } else {
        cleanup_system()
    };
    Ok(report(&warnings))
}

/// Folder of an instance (its command line may use either separator).
fn instance_dir(instance: &Instance) -> PathBuf {
    plan::command_dir(&format!("\"{}\"", instance.exe.display())).unwrap_or_default()
}

/// The arguments the command runs itself on Linux, pointed at the selected instance; the
/// error is the message for the user.
pub fn own_args(
    rest: &[String],
    wanted: Option<&str>,
    instances: &[Instance],
) -> std::result::Result<Vec<String>, String> {
    let refused = || Err(i18n::t_fmt("command.own_refused", &[("name", NAME)]));
    let has = |flag: &str| rest.iter().any(|a| a == flag);
    let mut args = rest.to_vec();
    let Some(first) = args.first().cloned() else {
        return refused();
    };
    match first.as_str() {
        "--version" | "--help" | "-h" | "install" | "command" => return Ok(args),
        "status" | "uninstall" => {
            if !has("--instance") {
                let instance = pick(instances, wanted)?;
                args.extend(["--instance".to_string(), instance.id.clone()]);
            }
            return Ok(args);
        }
        "console" | "config" => {}
        "check" | "--check" | "discover" | "--discover-audits" => {
            if has("--peek") {
                return refused();
            }
            args[0] = match first.as_str() {
                "check" | "--check" => "check",
                _ => "discover",
            }
            .to_string();
        }
        _ => return refused(),
    }
    if !has("--config") {
        let conf = instance_dir(pick(instances, wanted)?).join(plan::CONF_NAME);
        args.extend(["--config".to_string(), conf.to_string_lossy().into_owned()]);
    }
    Ok(args)
}

/// Whether `source` lives in an installed agent's folder.
pub fn from_instance_dir(source: &Path, instances: &[Instance]) -> bool {
    let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let source = real(source);
    instances
        .iter()
        .any(|i| source.starts_with(real(&instance_dir(i))))
}

const VERSION_MARK: &str = "sqlaudit-agent-version=";
const TAG_LEN: usize = VERSION_MARK.len() + agent_core::VERSION.len() + 1;

const fn version_tag() -> [u8; TAG_LEN] {
    let (mark, version) = (VERSION_MARK.as_bytes(), agent_core::VERSION.as_bytes());
    let mut tag = [b';'; TAG_LEN];
    let mut i = 0;
    while i < mark.len() + version.len() {
        tag[i] = if i < mark.len() {
            mark[i]
        } else {
            version[i - mark.len()]
        };
        i += 1;
    }
    tag
}

/// Lets an installed binary's version be read without running it.
#[used]
pub static VERSION_TAG: [u8; TAG_LEN] = version_tag();

/// Major, minor, patch and whether it is a release (above its prereleases).
fn version_key(version: &str) -> Option<(u64, u64, u64, bool)> {
    let version = version.trim().trim_start_matches('v');
    let version = version.split('+').next()?;
    let (numbers, release) = match version.split_once('-') {
        Some((numbers, _)) => (numbers, false),
        None => (version, true),
    };
    let mut parts = numbers.split('.').map(|p| p.parse().ok());
    let key = (parts.next()??, parts.next()??, parts.next()??, release);
    parts.next().is_none().then_some(key)
}

/// Version embedded in an agent binary; agents older than the command carry none.
pub fn embedded_version(binary: &[u8]) -> Option<String> {
    let mark = VERSION_MARK.as_bytes();
    binary
        .windows(mark.len())
        .enumerate()
        .filter(|(_, w)| *w == mark)
        .find_map(|(at, _)| {
            let rest = &binary[at + mark.len()..];
            let end = rest.iter().take(64).position(|b| *b == b';')?;
            let version = std::str::from_utf8(&rest[..end]).ok()?;
            version_key(version).map(|_| version.to_string())
        })
}

/// Version of the installed binary at `exe`, read as data.
pub fn installed_version(exe: &Path) -> Option<String> {
    embedded_version(&safefs::read_plain(exe).ok()?)
}

/// Refuses to replace a newer installed agent with version `this`.
pub fn refuse_downgrade(installed: &Path, this: &str) -> Result<()> {
    if fs::symlink_metadata(installed).is_err() {
        return Ok(());
    }
    let Some(found) = embedded_version(&safefs::read_plain(installed)?) else {
        return Ok(());
    };
    if version_key(&found) > version_key(this) && version_key(this).is_some() {
        bail!(
            "{}",
            i18n::t_fmt(
                "command.downgrade_refused",
                &[("found", found.as_str()), ("this", this)],
            )
        );
    }
    Ok(())
}

/// What to tell when the command and the instance's agent are different versions.
pub fn version_notice(id: &str, installed: Option<&str>) -> Option<String> {
    let mine = agent_core::VERSION;
    if installed == Some(mine) {
        return None;
    }
    let installed = installed.unwrap_or(i18n::t("command.installed_unknown"));
    Some(i18n::t_fmt(
        "command.version_notice",
        &[
            ("name", NAME),
            ("mine", mine),
            ("id", id),
            ("installed", installed),
        ],
    ))
}

/// Entry point when started as `sqlaudit-agent`.
pub fn launch(args: &[String]) -> Result<ExitCode> {
    if platform::require_privileges().is_err() {
        let key = if cfg!(windows) {
            "command.needs_privileges_windows"
        } else {
            "command.needs_privileges_unix"
        };
        eprintln!("{}", i18n::t(key));
        return Ok(ExitCode::FAILURE);
    }
    let (wanted, rest) = launcher_args(args)?;
    if rest.first().map(String::as_str) == Some("command") {
        return run(&rest[1..]);
    }
    let instances = installed_instances()?;
    let refused = |message: String| {
        eprintln!("{message}");
        Ok(ExitCode::FAILURE)
    };
    if cfg!(unix) {
        // The instance's binary sits in a folder its service account can write, so root
        // never runs it: everything happens in this process.
        return match own_args(&rest, wanted.as_deref(), &instances) {
            Ok(args) => {
                if let Ok(instance) = pick(&instances, wanted.as_deref()) {
                    let installed = installed_version(&instance.exe);
                    if let Some(notice) = version_notice(&instance.id, installed.as_deref()) {
                        eprintln!("{notice}");
                    }
                }
                run_own(args)
            }
            Err(message) => refused(message),
        };
    }
    match pick(&instances, wanted.as_deref()) {
        Ok(instance) => delegate(&instance.exe, &rest),
        Err(message) => refused(message),
    }
}

fn installed_instances() -> Result<Vec<Instance>> {
    let services = platform::agent_services().context("listing the installed agents")?;
    Ok(instances_from(&services, |dir| {
        safefs::read_plain_text(&dir.join(plan::CONF_NAME)).ok()
    }))
}

/// Runs the arguments [`own_args`] produced, in this process.
fn run_own(mut args: Vec<String>) -> Result<ExitCode> {
    let sub = args.first().cloned().unwrap_or_default();
    match sub.as_str() {
        "--version" => {
            println!("{}", agent_core::VERSION);
            Ok(ExitCode::SUCCESS)
        }
        "--help" | "-h" => {
            print!("{}", crate::HELP);
            Ok(ExitCode::SUCCESS)
        }
        "console" => crate::console::run(&args[1..]),
        "config" => crate::confedit::run(&args[1..]),
        "status" => crate::install::status(&args[1..]),
        "install" => crate::install::install(&args[1..]),
        "uninstall" => crate::install::uninstall(&args[1..]),
        "check" | "discover" => {
            let at = args
                .iter()
                .position(|a| a == "--config")
                .map(|i| i + 1)
                .filter(|i| *i < args.len())
                .context("missing value for --config")?;
            eprintln!(
                "{}",
                i18n::t_fmt("command.verified_copy", &[("path", args[at].as_str())])
            );
            let snapshot = safefs::Snapshot::take(Path::new(&args[at]))?;
            args[at] = snapshot.conf.to_string_lossy().into_owned();
            crate::run_foreground(crate::flag_form(&sub, &args[1..]))
        }
        other => bail!("unknown argument: {other}"),
    }
}

/// Windows: runs the instance's agent in this console and returns its exit code. Its
/// folder must be one only administrators and SYSTEM can write.
fn delegate(exe: &Path, args: &[String]) -> Result<ExitCode> {
    #[cfg(windows)]
    crate::winacl::require_admin_only(exe.parent().unwrap_or(exe), Some(exe))?;
    // Ctrl+C reaches both processes: the agent shuts down, the command waits for it.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .context("starting the async runtime")?;
    runtime.spawn(async { while tokio::signal::ctrl_c().await.is_ok() {} });
    let status = Command::new(exe)
        .args(args)
        .status()
        .with_context(|| format!("running {}", exe.display()))?;
    // An uninstall run through the command cannot delete the command while it runs.
    let _ = report(&cleanup_system());
    let code = status.code().and_then(|c| u8::try_from(c).ok());
    Ok(code.map_or(ExitCode::FAILURE, ExitCode::from))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{use_lang, Lang, TestLang};
    use crate::path_entry::{path_with, path_without, registry_bytes, utf16};
    use std::cell::RefCell;

    fn es() -> TestLang {
        use_lang(Lang::Es)
    }

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(ToString::to_string).collect()
    }

    fn services(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    fn two() -> Vec<Instance> {
        instances_from(
            &services(&[
                ("SqlAuditAgent$a", r#""C:\x y\a\agent-bin.exe" service"#),
                ("SqlAuditAgent$b", r#""C:\x y\b\agent-bin.exe" service"#),
            ]),
            |d| {
                let leaf = d.to_string_lossy().chars().last().unwrap();
                Some(format!("INSTANCE_ID=sql-{leaf}\n"))
            },
        )
    }

    #[test]
    fn instances_come_from_agent_services_only_including_legacy_ones() {
        let found = instances_from(
            &services(&[
                ("SqlAuditAgent", r#""C:\old\agent-bin.exe" --config x"#),
                ("SqlAuditAgent$a", r#""C:\new\agent-bin.exe" service"#),
                ("sqlaudit-agent-b.service", "/opt/b/agent-bin service"),
                ("SqlAuditPlatformAgent", r#""C:\p\agent-bin.exe" service"#),
                ("SqlAuditPlatformControl", r#""C:\c\controld.exe""#),
                ("sqlaudit-agent-b.service.d", "/opt/x/agent-bin"),
            ]),
            |d| {
                let d = d.to_string_lossy().into_owned();
                if d.ends_with("old") || d.ends_with("new") {
                    Some("INSTANCE_ID=sql-a\n".into())
                } else {
                    None
                }
            },
        );
        let got: Vec<(&str, &str)> = found
            .iter()
            .map(|i| (i.id.as_str(), i.exe.to_str().unwrap()))
            .collect();
        assert_eq!(
            got,
            [
                ("sql-a", r"C:\new\agent-bin.exe"),
                ("sqlaudit-agent-b.service", "/opt/b/agent-bin"),
                ("SqlAuditPlatformAgent", r"C:\p\agent-bin.exe"),
            ]
        );
    }

    #[test]
    fn several_instances_are_listed_never_guessed() {
        let _lang = es();
        let all = two();
        let message = pick(&all, None).unwrap_err();
        assert!(message.contains("--instance <id>"), "{message}");
        assert!(message.contains("sql-a") && message.contains("sql-b"));
        assert_eq!(pick(&all, Some("sql-b")).unwrap().id, "sql-b");
        let unknown = pick(&all, Some("sql-c")).unwrap_err();
        assert!(unknown.contains("«sql-c»") && unknown.contains("sql-a"));
        assert_eq!(pick(&all[..1], None).unwrap().id, "sql-a");
        assert!(pick(&[], None).unwrap_err().contains("No hay"));
    }

    #[test]
    fn only_the_leading_instance_option_is_taken_from_the_arguments() {
        assert_eq!(
            launcher_args(&s(&["--instance", "a", "config", "set", "K=a & b"])).unwrap(),
            (Some("a".into()), s(&["config", "set", "K=a & b"]))
        );
        assert_eq!(
            launcher_args(&s(&["status", "--instance", "a"])).unwrap(),
            (Some("a".into()), s(&["status", "--instance", "a"]))
        );
        assert_eq!(
            launcher_args(&s(&["console"])).unwrap(),
            (None, s(&["console"]))
        );
        assert!(launcher_args(&s(&["--instance"])).is_err());
    }

    #[test]
    fn only_the_command_name_acts_as_the_command() {
        assert!(is_launcher(Path::new("/usr/bin/sqlaudit-agent")));
        assert!(is_launcher(Path::new("x/SQLAudit-Agent.exe")));
        for other in ["agent-bin.exe", "sqlaudit-agent-setup.exe", "sqlaudit-tui"] {
            assert!(!is_launcher(Path::new(other)), "{other}");
        }
    }

    const DIR: &str = r"C:\Program Files\SQL Audit Platform\bin";

    fn raw(text: &str) -> Vec<u8> {
        registry_bytes(&text.encode_utf16().collect::<Vec<_>>())
    }

    #[test]
    fn path_edits_keep_every_other_entry_and_never_duplicate() {
        let long = format!(r"%SystemRoot%\system32;;C:\a b\;{}", "x;".repeat(9000));
        for before in [
            long.as_str(),
            r"%SystemRoot%;C:\tools",
            r"C:\tools;",
            r"C:\tools;;",
        ] {
            let added = path_with(&raw(before), DIR).unwrap();
            let text = String::from_utf16(&utf16(&added)).unwrap();
            assert!(text.starts_with(before), "appended only: {text}");
            assert_eq!(text.matches(DIR).count(), 1);
            assert_eq!(path_with(&added, DIR), None, "no duplicate");
            assert_eq!(path_without(&added, DIR).unwrap(), raw(before));
        }
        // Another spelling of our folder counts as present; absent means no write.
        let spelled = raw(r#"a;"c:\PROGRAM FILES\sql audit platform\BIN\";b"#);
        assert_eq!(path_with(&spelled, DIR), None);
        assert_eq!(path_without(&spelled, DIR).unwrap(), raw("a;b"));
        assert_eq!(path_without(&raw("a;b"), DIR), None);
        assert_eq!(path_with(&raw(""), DIR).unwrap(), raw(DIR));
    }

    #[test]
    fn shortcut_runs_the_quoted_command_without_quotes_on_the_command_line() {
        let script = shortcut_script(
            Path::new(r"C:\it's\x.lnk"),
            r"C:\Windows\System32\cmd.exe",
            Path::new(r"C:\Program Files\b\sqlaudit-agent.exe"),
        );
        assert!(!script.contains('"'), "{script}");
        assert!(script.contains(r"CreateShortcut('C:\it''s\x.lnk')"));
        assert!(script
            .contains(r"'/K '+$q+$q+'C:\Program Files\b\sqlaudit-agent.exe'+$q+' console'+$q"));
    }

    #[test]
    fn marking_a_shortcut_sets_only_the_run_as_admin_bit() {
        let dir = tempfile::tempdir().unwrap();
        let lnk = dir.path().join("a.lnk");
        fs::write(&lnk, [1u8; 0x4c]).unwrap();
        mark_run_as_admin(&lnk).unwrap();
        let bytes = fs::read(&lnk).unwrap();
        assert_eq!(bytes[0x15], 0x21);
        assert_eq!(bytes.iter().filter(|b| **b != 1).count(), 1);
        fs::write(&lnk, [0u8; 4]).unwrap();
        assert!(mark_run_as_admin(&lnk).is_err());
    }

    #[derive(Default)]
    struct FakeHost {
        calls: RefCell<Vec<String>>,
        fail: bool,
    }

    impl FakeHost {
        fn record(&self, call: String) -> Result<()> {
            self.calls.borrow_mut().push(call);
            if self.fail {
                bail!("denied");
            }
            Ok(())
        }
    }

    impl Host for FakeHost {
        fn add_to_path(&self, dir: &str) -> Result<()> {
            self.record(format!("add {dir}"))
        }
        fn remove_from_path(&self, dir: &str) -> Result<()> {
            self.record(format!("remove {dir}"))
        }
        fn create_shortcut(&self, lnk: &Path, command: &Path) -> Result<()> {
            self.record(format!("lnk {} {}", lnk.display(), command.display()))
        }
        fn delete_running(&self, exe: &Path, _dir: &Path) -> Result<()> {
            self.record(format!("delete {}", exe.display()))
        }
    }

    fn layout(root: &Path) -> Layout {
        Layout {
            exe: root.join("bin").join(NAME),
            own_dir: Some(root.join("bin")),
            shortcut: Some(root.join("menu.lnk")),
        }
    }

    #[test]
    fn install_copies_the_binary_registers_it_and_remove_undoes_it() {
        let dir = tempfile::tempdir().unwrap();
        let layout = layout(dir.path());
        let source = dir.path().join("agent-bin");
        let host = FakeHost::default();
        for body in ["v1", "v2"] {
            fs::write(&source, body).unwrap();
            assert!(install(&layout, &source, &host).is_empty());
            assert_eq!(fs::read_to_string(&layout.exe).unwrap(), body);
        }
        assert_eq!(fs::read_dir(dir.path().join("bin")).unwrap().count(), 1);
        fs::write(layout.shortcut.as_ref().unwrap(), "lnk").unwrap();
        assert!(remove(&layout, &host).is_empty());
        assert!(!dir.path().join("bin").exists());
        assert!(!layout.shortcut.as_ref().unwrap().exists());
        let bin = dir.path().join("bin");
        assert_eq!(host.calls.borrow()[0], format!("add {}", bin.display()));
        assert_eq!(
            host.calls.borrow().last().unwrap(),
            &format!("remove {}", bin.display())
        );
    }

    #[test]
    fn a_system_folder_is_never_put_on_path_or_removed() {
        let dir = tempfile::tempdir().unwrap();
        let layout = Layout {
            exe: dir.path().join(NAME),
            own_dir: None,
            shortcut: None,
        };
        let source = dir.path().join("agent-bin");
        fs::write(&source, "v1").unwrap();
        let host = FakeHost::default();
        assert!(install(&layout, &source, &host).is_empty());
        assert!(remove(&layout, &host).is_empty());
        assert!(!layout.exe.exists() && dir.path().is_dir());
        assert!(host.calls.borrow().is_empty());
    }

    #[test]
    fn linux_runs_everything_itself_against_the_instance_files() {
        let _lang = es();
        let all = two();
        let conf = |d: &str| {
            Path::new(d)
                .join("agent.conf")
                .to_string_lossy()
                .into_owned()
        };
        let a = conf(r"C:\x y\a");
        let run = |args: &[&str]| own_args(&s(args), Some("sql-a"), &all);
        for (args, want) in [
            (vec!["console"], s(&["console", "--config", &a])),
            (vec!["check"], s(&["check", "--config", &a])),
            (vec!["--check"], s(&["check", "--config", &a])),
            (vec!["discover"], s(&["discover", "--config", &a])),
            (
                vec!["config", "show"],
                s(&["config", "show", "--config", &a]),
            ),
            (vec!["status"], s(&["status", "--instance", "sql-a"])),
            (
                vec!["uninstall", "--keep-data"],
                s(&["uninstall", "--keep-data", "--instance", "sql-a"]),
            ),
            (
                vec!["install", "--config", "n.conf"],
                s(&["install", "--config", "n.conf"]),
            ),
            (vec!["--version"], s(&["--version"])),
        ] {
            assert_eq!(run(&args).unwrap(), want, "{args:?}");
        }
        // Spawned by the console with an explicit file: no instance has to be picked.
        for args in [["check", "--config", "f"], ["console", "--config", "f"]] {
            assert_eq!(own_args(&s(&args), None, &all).unwrap(), s(&args));
        }
        assert!(own_args(&s(&["console"]), None, &all)
            .unwrap_err()
            .contains("sql-b"));
        for refused in [
            vec![],
            vec!["service"],
            vec!["--peek", "1"],
            vec!["check", "--peek", "1"],
            vec!["--source", "mock"],
        ] {
            let message = run(&refused).unwrap_err();
            assert!(message.contains("servicio"), "{refused:?}: {message}");
        }
    }

    fn binary_with(version: &str) -> Vec<u8> {
        let mut bytes = b"\x7fELF".to_vec();
        bytes.extend_from_slice(VERSION_MARK.as_bytes());
        bytes.push(0);
        bytes.extend_from_slice(VERSION_MARK.as_bytes());
        bytes.extend_from_slice(version.as_bytes());
        bytes.extend_from_slice(b";tail");
        bytes
    }

    #[test]
    fn this_binary_carries_its_own_version() {
        // `main` does this in the shipped binary; the test harness has its own entry point.
        std::hint::black_box(&VERSION_TAG);
        let me = fs::read(std::env::current_exe().unwrap()).unwrap();
        assert_eq!(embedded_version(&me).as_deref(), Some(agent_core::VERSION));
    }

    #[test]
    fn a_newer_installed_agent_is_never_downgraded() {
        let _lang = es();
        let dir = tempfile::tempdir().unwrap();
        let installed = dir.path().join("agent-bin");
        assert!(refuse_downgrade(&installed, "0.2.0").is_ok(), "new install");
        for (version, refused) in [
            ("0.2.1", true),
            ("0.10.0", true),
            ("v1.0.0", true),
            ("0.2.0", false),
            ("0.2.0-rc.1", false),
            ("0.1.9", false),
        ] {
            fs::write(&installed, binary_with(version)).unwrap();
            let got = refuse_downgrade(&installed, "0.2.0");
            assert_eq!(got.is_err(), refused, "{version}");
            if let Err(e) = got {
                let text = e.to_string();
                assert!(text.contains(version) && text.contains("0.2.0"), "{text}");
            }
        }
        // Older agents carry no mark.
        fs::write(&installed, "old agent").unwrap();
        assert!(refuse_downgrade(&installed, "0.2.0").is_ok());
    }

    #[test]
    fn a_binary_in_an_instance_folder_never_becomes_the_command() {
        let dir = tempfile::tempdir().unwrap();
        let instance = dir.path().join("a");
        fs::create_dir_all(instance.join("agent-update")).unwrap();
        fs::create_dir_all(dir.path().join("bundle")).unwrap();
        let all = [Instance {
            id: "a".into(),
            service: "s".into(),
            exe: instance.join("agent-bin"),
        }];
        for (path, inside) in [
            (instance.join("agent-bin"), true),
            (instance.join("agent-update").join("agent-bin.staged"), true),
            (dir.path().join("bundle").join("agent-bin"), false),
        ] {
            fs::write(&path, "x").unwrap();
            assert_eq!(from_instance_dir(&path, &all), inside, "{path:?}");
        }
    }

    #[test]
    fn the_shared_folder_stays_on_path_while_another_command_is_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let layout = layout(dir.path());
        fs::create_dir_all(dir.path().join("bin")).unwrap();
        fs::write(&layout.exe, "agent").unwrap();
        let tui = dir.path().join("bin").join("sqlaudit-tui.exe");
        fs::write(&tui, "tui").unwrap();
        let host = FakeHost::default();
        assert!(remove(&layout, &host).is_empty());
        assert!(!layout.exe.exists() && tui.is_file());
        assert!(host.calls.borrow().is_empty(), "{:?}", host.calls);
    }

    #[test]
    fn a_version_difference_names_both_and_how_to_refresh() {
        let _lang = es();
        assert_eq!(version_notice("a", Some(agent_core::VERSION)), None);
        let notice = version_notice("a", Some("999.0.0")).unwrap();
        assert!(
            notice.contains("999.0.0")
                && notice.contains(agent_core::VERSION)
                && notice.contains("command install"),
            "{notice}"
        );
        assert!(version_notice("a", None).is_some());
    }

    #[test]
    fn failures_are_warnings_and_a_missing_command_registers_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let layout = layout(dir.path());
        let host = FakeHost {
            fail: true,
            ..FakeHost::default()
        };
        let warnings = install(&layout, &dir.path().join("missing"), &host);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(host.calls.borrow().is_empty());
        let source = dir.path().join("agent-bin");
        fs::write(&source, "v1").unwrap();
        assert_eq!(install(&layout, &source, &host).len(), 2);
    }

    #[test]
    fn operator_messages_switch_to_english_without_spanish_leftovers() {
        let _lang = use_lang(Lang::En);
        let all = two();
        let message = pick(&all, None).unwrap_err();
        assert!(message.contains("Several instances"), "{message}");
        assert!(!message.contains("instancias"), "{message}");
        let unknown = pick(&all, Some("missing")).unwrap_err();
        assert!(unknown.contains("does not exist"), "{unknown}");
        assert!(pick(&[], None).unwrap_err().contains("no agent installed"));
        let listed = listing(&all);
        assert!(listed.contains("(service SqlAuditAgent$"), "{listed}");
        assert!(!listed.contains("servicio"), "{listed}");
        let shortcut = Path::new("menu").join(SHORTCUT_FILE);
        assert_eq!(
            shortcut.file_name().unwrap().to_string_lossy(),
            "SQL Audit - Agent Console.lnk"
        );
        assert!(own_args(&s(&["bogus"]), None, &all)
            .unwrap_err()
            .contains("On Linux"));
        let notice = version_notice("a", None).unwrap();
        assert!(
            notice.contains("Notice:") && notice.contains("older (no version marker)"),
            "{notice}"
        );
    }
}
