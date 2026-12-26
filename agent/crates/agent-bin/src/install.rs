//! `install`, `uninstall` and `status` subcommands. Platform specifics live in
//! `platform_*`; the layout decisions in `plan`.

use crate::check;
use crate::command;
use crate::config;
use crate::console::ansi::printable;
use crate::plan::{self, LegacyInstall, Naming, Sources};
use crate::platform;
use crate::safefs;
use crate::secret;
use crate::winacl;
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Duration;

/// Runs `program args`, failing with its output unless it exits 0.
pub fn run_checked(program: &str, args: &[String]) -> Result<String> {
    let out = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("running {program}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if !out.status.success() {
        bail!("{program} failed ({}): {}", out.status, text.trim());
    }
    Ok(text)
}

/// Options of `install`.
#[derive(Debug, PartialEq, Eq)]
struct InstallArgs {
    config: PathBuf,
    install_dir: Option<PathBuf>,
    skip_check: bool,
}

fn parse_install_args(args: &[String]) -> Result<InstallArgs> {
    let (mut config, mut install_dir, mut skip_check) = (None, None, false);
    let (mut by_config, mut answers) = (false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--skip-check" => skip_check = true,
            "--config" | "--answers" | "--install-dir" => {
                let v = it
                    .next()
                    .with_context(|| format!("missing value for {a}"))?;
                if a == "--install-dir" {
                    install_dir = Some(PathBuf::from(v));
                } else if (a == "--config" && answers) || (a == "--answers" && by_config) {
                    bail!("use only one of --config and --answers");
                } else {
                    by_config |= a == "--config";
                    answers |= a == "--answers";
                    // An answers file is an agent.conf-style file (a plain SQL_PASSWORD in
                    // it is stored encrypted by the install, S5).
                    config = Some(PathBuf::from(v));
                }
            }
            other => bail!("unknown argument: {other}"),
        }
    }
    Ok(InstallArgs {
        config: config.context("install needs --config <path>")?,
        install_dir,
        skip_check,
    })
}

/// Options of `uninstall`.
#[derive(Debug, PartialEq, Eq)]
struct UninstallArgs {
    quiet: bool,
    keep_data: bool,
    /// Instance to remove; default: the one whose install directory holds this executable.
    instance: Option<String>,
}

fn parse_uninstall_args(args: &[String]) -> Result<UninstallArgs> {
    let mut out = UninstallArgs {
        quiet: false,
        keep_data: false,
        instance: None,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--quiet" => out.quiet = true,
            "--keep-data" => out.keep_data = true,
            "--instance" => out.instance = Some(instance_value(it.next())?),
            other => bail!("unknown argument: {other}"),
        }
    }
    Ok(out)
}

fn instance_value(v: Option<&String>) -> Result<String> {
    let v = v.context("missing value for --instance")?;
    if v.trim().is_empty() {
        bail!("--instance needs an instance id");
    }
    Ok(v.clone())
}

/// Options of `status`.
#[derive(Debug, PartialEq, Eq)]
struct StatusArgs {
    instance: Option<String>,
}

fn parse_status_args(args: &[String]) -> Result<StatusArgs> {
    let mut out = StatusArgs { instance: None };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--instance" => out.instance = Some(instance_value(it.next())?),
            other => bail!("unknown argument: {other}"),
        }
    }
    Ok(out)
}

fn absolute(p: &Path) -> Result<PathBuf> {
    if p.is_absolute() {
        Ok(p.to_path_buf())
    } else {
        Ok(std::env::current_dir()
            .context("reading the current directory")?
            .join(p))
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("starting the async runtime")
}

/// How long an installed service must stay running after start before the
/// installer accepts it (S4). A failure during it triggers the existing rollback.
pub(crate) const STABLE_HOLD: Duration = Duration::from_secs(4);

/// Timing of the installer's service start check: how long to wait for the
/// first running observation, how often to poll, and how long it must keep
/// running afterwards.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StartTiming {
    pub timeout: Duration,
    pub poll: Duration,
    pub hold: Duration,
}

/// Why [`wait_until_stable`] did not accept the service.
#[derive(Debug)]
pub(crate) enum StabilityFailure {
    /// The service never reported running within the timeout.
    Timeout,
    /// It reported running and then stopped during the hold window.
    Stopped,
    /// Reading its state failed.
    Probe(anyhow::Error),
}

/// Waits for the service to report running within `timeout`, then requires it to
/// keep reporting running for `hold`, polling every `poll`. `now` and `sleep` are
/// injected so the sustained check is deterministic in unit tests.
pub(crate) fn wait_until_stable(
    timing: StartTiming,
    mut running: impl FnMut() -> Result<bool>,
    mut now: impl FnMut() -> Duration,
    mut sleep: impl FnMut(Duration),
) -> std::result::Result<(), StabilityFailure> {
    let start = now();
    loop {
        match running() {
            Ok(true) => break,
            Ok(false) => {}
            Err(error) => return Err(StabilityFailure::Probe(error)),
        }
        if now().saturating_sub(start) >= timing.timeout {
            return Err(StabilityFailure::Timeout);
        }
        sleep(timing.poll);
    }
    if timing.hold.is_zero() {
        return Ok(());
    }
    let running_since = now();
    loop {
        sleep(timing.poll);
        match running() {
            Ok(true) => {}
            Ok(false) => return Err(StabilityFailure::Stopped),
            Err(error) => return Err(StabilityFailure::Probe(error)),
        }
        if now().saturating_sub(running_since) >= timing.hold {
            return Ok(());
        }
    }
}

/// Directories the service of one instance may live in: the requested one, the
/// instance default and the one recorded by a previous install of this instance.
fn owned_dirs(naming: &Naming, instance_id: &str, requested: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![requested.to_path_buf()];
    dirs.extend(plan::instance_install_dir(instance_id));
    dirs.extend(platform::registered_install_dir(naming));
    dirs
}

/// Whether the service name is taken by a service of ours (`Ok(true)`), free
/// (`Ok(false)`), or held by another product, which is an error: it is never touched.
fn ensure_owned(naming: &Naming, dirs: &[PathBuf]) -> Result<bool> {
    match platform::existing_binary_path(naming)? {
        None => Ok(false),
        Some(command) if plan::owns_command(&command, dirs) => Ok(true),
        Some(command) => bail!(
            "service {} already exists but does not belong to this agent (its binary is \
             `{command}`); refusing to modify it. Nothing was changed",
            naming.service
        ),
    }
}

/// An old shared install proven to belong to the instance being installed or removed
/// (its `agent.conf` declares the instance id).
struct LegacyMatch {
    install: LegacyInstall,
    /// The directory holding its `agent.conf`.
    dir: PathBuf,
    /// Whether the legacy service is registered and runs from `dir`. False for a leftover
    /// directory of an interrupted migration: nothing to stop, only files to finish.
    service: bool,
}

/// Old installs (see [`plan::legacy_installs`]) whose `agent.conf` declares `instance_id`
/// (case-sensitive), found by that file whatever the binary is called and whether or not
/// the old service still exists. A service whose directory has no `INSTANCE_ID`, or
/// another one, is never touched; the first case prints a warning.
fn find_legacy(instance_id: &str) -> Result<Vec<LegacyMatch>> {
    let mut found = Vec::new();
    for install in plan::legacy_installs() {
        let command = platform::existing_binary_path(&install.naming)?;
        let service_dir = command.as_deref().and_then(plan::command_dir);
        let mut dirs = install.dirs.clone();
        dirs.extend(platform::registered_install_dir(&install.naming));
        for dir in dirs {
            let Ok(text) = safefs::read_plain_text(&dir.join(plan::CONF_NAME)) else {
                continue;
            };
            let runs_here = service_dir
                .as_deref()
                .is_some_and(|d| plan::same_dir(d, &dir));
            match plan::conf_instance_id(&text) {
                Some(id) if id == instance_id => {
                    found.push(LegacyMatch {
                        install: install.clone(),
                        dir,
                        service: runs_here,
                    });
                    break;
                }
                Some(_) => {}
                None if runs_here => eprintln!(
                    "warning: the {} service runs from {} but its agent.conf has no \
                     INSTANCE_ID; it is left untouched",
                    install.naming.service,
                    dir.display()
                ),
                None => {}
            }
        }
    }
    Ok(found)
}

/// Name of the buffer file `dir/agent.conf` configures (`BUFFER_PATH`), else the default.
fn buffer_file_name(dir: &Path) -> String {
    safefs::read_plain_text(&dir.join(plan::CONF_NAME))
        .ok()
        .and_then(|text| config::parse_conf(&text).ok())
        .and_then(|(values, _)| {
            Path::new(values.get("BUFFER_PATH")?)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "audit-buffer.dat".to_string())
}

/// Whether `path` itself (not a link to one) is a directory.
fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Whether `path` is the install directory of another instance (it holds an `agent.conf`).
fn is_instance_dir(path: &Path) -> bool {
    is_real_dir(path) && path.join(plan::CONF_NAME).is_file()
}

/// Copies `from` to `to`, creating only what is missing: an existing file is never
/// overwritten and directories are merged, not nested. Returns whether an existing
/// file was kept instead.
fn copy_missing(from: &Path, to: &Path) -> Result<bool> {
    let ctx = || format!("copying {} to {}", from.display(), to.display());
    // Both directories belong to a service account, and this runs as root: links are
    // neither read nor written through, and whatever is skipped stays where it was.
    let source = fs::symlink_metadata(from).with_context(ctx)?;
    if source.is_dir() {
        if fs::symlink_metadata(to).is_ok_and(|m| !m.is_dir()) {
            return Ok(true);
        }
        fs::create_dir_all(to).with_context(ctx)?;
        let mut kept = false;
        for entry in fs::read_dir(from).with_context(ctx)? {
            let entry = entry.with_context(ctx)?;
            kept |= copy_missing(&entry.path(), &to.join(entry.file_name()))?;
        }
        Ok(kept)
    } else if !source.is_file() || fs::symlink_metadata(to).is_ok() {
        Ok(true)
    } else {
        let mut input = safefs::open_plain(from)?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(to)
            .with_context(ctx)?;
        std::io::copy(&mut input, &mut output).with_context(ctx)?;
        output
            .set_permissions(input.metadata().with_context(ctx)?.permissions())
            .with_context(ctx)?;
        Ok(false)
    }
}

/// Copies the state an old shared install keeps (buffer, cursor, rules, logs) from `from`
/// into `to` (never overwriting, never moving). Directories of other instances inside
/// `from` are skipped. Returns whether some existing file of `to` was kept.
fn copy_legacy_state(from: &Path, to: &Path, buffer_file: &str) -> Result<bool> {
    let mut kept = false;
    for entry in fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let entry = entry.with_context(|| format!("reading {}", from.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !plan::is_state_entry(&name, buffer_file) || is_instance_dir(&entry.path()) {
            continue;
        }
        kept |= copy_missing(&entry.path(), &to.join(&name))?;
    }
    Ok(kept)
}

/// Deletes what the new install made redundant: the files it replaces and, unless
/// `kept_state` (some legacy file was not copied because the new instance already had
/// one), the copied state; then the old directory when nothing else is left in it.
fn clean_legacy_files(from: &Path, kept_state: bool, buffer_file: &str) {
    // Best effort: a running executable cannot be removed on Windows.
    for name in [
        plan::exe_name(),
        plan::CONF_NAME,
        plan::CERT_NAME,
        plan::KEY_NAME,
        plan::CA_NAME,
    ] {
        let _ = fs::remove_file(from.join(name));
    }
    if !kept_state {
        if let Ok(entries) = fs::read_dir(from) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let path = entry.path();
                if plan::is_state_entry(&name, buffer_file) && !is_instance_dir(&path) {
                    let _ = if path.is_dir() {
                        fs::remove_dir_all(&path)
                    } else {
                        fs::remove_file(&path)
                    };
                }
            }
        }
    }
    let _ = fs::remove_dir(from); // only succeeds when empty
}

/// The service operations a migration needs (a trait so the ordering is testable).
trait Host {
    fn stop(&self, naming: &Naming) -> Result<()>;
    fn start(&self, naming: &Naming) -> Result<()>;
    fn remove_service(&self, naming: &Naming) -> Result<bool>;
    fn unregister(&self, naming: &Naming) -> Result<()>;
    fn restrict_dir(&self, dir: &Path) -> Result<()>;
}

struct SystemHost;

impl Host for SystemHost {
    fn stop(&self, naming: &Naming) -> Result<()> {
        platform::stop_service(naming).map(|_| ())
    }
    fn start(&self, naming: &Naming) -> Result<()> {
        platform::start_service(naming)
    }
    fn remove_service(&self, naming: &Naming) -> Result<bool> {
        platform::remove_existing_service(naming)
    }
    fn unregister(&self, naming: &Naming) -> Result<()> {
        platform::unregister(naming)
    }
    fn restrict_dir(&self, dir: &Path) -> Result<()> {
        platform::restrict_dir(dir)
    }
}

/// Installs into `dir` (the `install` step creates, registers and starts the new service)
/// while upgrading older shared installs of the same instance, in a failure-safe order:
/// stop each legacy service (not deleted) -> copy its state -> `install` -> only then
/// delete the legacy services and their old files. Any failure before that point removes
/// the partial new service and directory, restarts the legacy services and returns the
/// error, so a re-run starts from the same situation.
fn migrate_and_install(
    host: &dyn Host,
    naming: &Naming,
    dir: &Path,
    legacy: &[LegacyMatch],
    install: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let created_dir = !dir.exists();
    let buffers: Vec<String> = legacy.iter().map(|o| buffer_file_name(&o.dir)).collect();
    let mut stopped: Vec<&LegacyMatch> = Vec::new();
    let mut kept = vec![false; legacy.len()];
    let work = (|| -> Result<()> {
        for old in legacy.iter().filter(|o| o.service) {
            host.stop(&old.install.naming)?;
            stopped.push(old);
            println!(
                "Stopped the legacy {} service of the same instance",
                old.install.naming.service
            );
        }
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        host.restrict_dir(dir)?;
        for (i, old) in legacy.iter().enumerate() {
            if !same_file(&old.dir, dir) {
                kept[i] = copy_legacy_state(&old.dir, dir, &buffers[i])?;
            }
        }
        install()
    })();
    if let Err(e) = work {
        let _ = host.remove_service(naming);
        let _ = host.unregister(naming);
        if created_dir {
            let _ = fs::remove_dir_all(dir);
        }
        for old in stopped {
            if let Err(restart) = host.start(&old.install.naming) {
                eprintln!(
                    "warning: could not restart the legacy {} service: {restart:#}",
                    old.install.naming.service
                );
            }
        }
        return Err(e);
    }
    for (i, old) in legacy.iter().enumerate() {
        if old.service {
            host.remove_service(&old.install.naming)?;
            host.unregister(&old.install.naming)?;
            println!(
                "Replaced the legacy {} service by {}",
                old.install.naming.service, naming.service
            );
        }
        if !same_file(&old.dir, dir) {
            clean_legacy_files(&old.dir, kept[i], &buffers[i]);
        }
    }
    Ok(())
}

/// Sibling directory the new files are prepared in before they replace the old ones.
fn staging_dir(dir: &Path) -> PathBuf {
    let mut name = dir.as_os_str().to_os_string();
    name.push(".staging");
    PathBuf::from(name)
}

/// Staged text of `agent.conf`: TLS paths point at the install layout and a plain
/// `SQL_PASSWORD` becomes `SQL_PASSWORD_ENC` (S5), the host key being created in `staging`
/// so it moves with the install. The password is never printed.
fn stage_conf_text(text: &str, staging: &Path) -> Result<String> {
    secret::rewrite_conf_text(&plan::rewrite_tls_paths(text), staging)
}

/// Puts the first existing host key found in `from_dirs` into `staging`, so a conf that
/// already holds `SQL_PASSWORD_ENC` (an upgrade) keeps decrypting.
fn seed_key(staging: &Path, from_dirs: &[PathBuf]) -> Result<()> {
    let Some(key) = from_dirs
        .iter()
        .map(|d| d.join(agent_core::KEY_FILE_NAME))
        .find(|k| fs::symlink_metadata(k).is_ok())
    else {
        return Ok(());
    };
    let to = staging.join(agent_core::KEY_FILE_NAME);
    safefs::create_private(&to, &safefs::read_plain(&key)?)
        .with_context(|| format!("copying the key file to {}", to.display()))
}

/// Moves the staged host key (when staging made or received one) into the install dir.
fn move_staged_key(staging: &Path, dir: &Path) -> Result<()> {
    let from = staging.join(agent_core::KEY_FILE_NAME);
    if !from.is_file() {
        return Ok(());
    }
    let to = dir.join(agent_core::KEY_FILE_NAME);
    fs::rename(&from, &to).with_context(|| format!("moving the key file to {}", to.display()))
}

/// Copies the plan's files into its (restricted) directory and runs the check against
/// the staged config unless `skip_check`. `key_dirs` may hold a host key to reuse.
fn stage_and_check(
    staged: &plan::InstallPlan,
    skip_check: bool,
    key_dirs: &[PathBuf],
) -> Result<()> {
    let dir = &staged.install_dir;
    if dir.exists() {
        fs::remove_dir_all(dir)
            .with_context(|| format!("clearing leftover staging directory {}", dir.display()))?;
    }
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    platform::restrict_dir(dir)?;
    seed_key(dir, key_dirs)?;
    for item in &staged.copies {
        if item.to == staged.installed_conf {
            let text = fs::read_to_string(&item.from)
                .with_context(|| format!("reading {}", item.from.display()))?;
            stage_conf_text(&text, dir)
                .and_then(|text| fs::write(&item.to, text).map_err(anyhow::Error::from))
        } else {
            fs::copy(&item.from, &item.to)
                .map(|_| ())
                .map_err(anyhow::Error::from)
        }
        .with_context(|| format!("copying {} to {}", item.from.display(), item.to.display()))?;
        platform::harden_file(
            &item.to,
            item.to.file_name() == Some(plan::exe_name().as_ref()),
        )?;
    }
    // The host key may have been created by the config rewrite above.
    let host_key = dir.join(agent_core::KEY_FILE_NAME);
    if host_key.is_file() {
        platform::harden_file(&host_key, false)?;
    }
    if skip_check {
        return Ok(());
    }
    let inv = config::load(
        [
            "--config".to_string(),
            staged.installed_conf.to_string_lossy().into_owned(),
        ],
        |_| None,
        None,
    )
    .context("invalid configuration")?;
    let ok = runtime()?.block_on(check::run(
        &inv.config,
        inv.config_file.as_deref(),
        &inv.warnings,
    ));
    if !ok {
        bail!(
            "the configuration failed the check; nothing was installed or changed \
             (fix agent.conf or pass --skip-check)"
        );
    }
    Ok(())
}

/// Fails before reading a config unless the folder that holds it is trusted. Windows
/// folders are judged by `winacl`; Unix folders are always snapshotted before reading.
fn check_config_dir(dir: &Path) -> Result<()> {
    #[cfg(windows)]
    let found = winacl::findings(dir, None)?;
    #[cfg(not(windows))]
    let found: Vec<winacl::Finding> = Vec::new();
    config_dir_decision(dir, &found)
}

/// Whether a checked config folder may be read: any untrusted finding fails closed and
/// the message names the folder.
fn config_dir_decision(dir: &Path, findings: &[winacl::Finding]) -> Result<()> {
    winacl::require_config_dir(dir, findings).map_err(anyhow::Error::msg)
}

/// Fails before reading the config unless the config file's own ACL is trusted too.
fn check_config_file(dir: &Path, file: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        let found = winacl::findings(dir, Some(file))?;
        config_dir_decision(file, &found)
    }
    #[cfg(not(windows))]
    {
        let _ = (dir, file);
        Ok(())
    }
}

pub fn install(args: &[String]) -> Result<ExitCode> {
    let args = parse_install_args(args)?;
    platform::require_privileges()?;

    // Validate everything that can be validated before touching the system.
    let given = absolute(&args.config)?;
    let config_dir = given
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    check_config_dir(config_dir)?;
    if !given.is_file() {
        bail!("config file {} not found", given.display());
    }
    check_config_file(config_dir, &given)?;
    // The config and the TLS files it names are read once into a verified private copy:
    // TLS paths must stay inside the config folder and are never re-read from it.
    let snapshot = safefs::Snapshot::take(&given)?;
    let conf_path = snapshot.conf.clone();
    let source_cfg = config::load(
        [
            "--config".to_string(),
            conf_path.to_string_lossy().into_owned(),
        ],
        |_| None,
        None,
    )
    .context("invalid configuration")?
    .config;
    for (what, path) in [
        ("client certificate", &source_cfg.tls_cert),
        ("client key", &source_cfg.tls_key),
        ("CA certificate", &source_cfg.tls_ca),
    ] {
        if !path.is_file() {
            bail!("{what} {} not found", path.display());
        }
    }
    let exe = std::env::current_exe().context("locating the running executable")?;
    let instance_id = source_cfg.instance_id.clone();
    let naming = Naming::for_instance(&instance_id).context("INSTANCE_ID must not be empty")?;
    let default_dir = plan::instance_install_dir(&instance_id)
        .context("cannot derive the install directory: INSTANCE_ID must not be empty")?;
    let dir = absolute(&args.install_dir.unwrap_or(default_dir))?;
    let sources = Sources {
        exe: &exe,
        conf: &conf_path,
        tls_cert: &source_cfg.tls_cert,
        tls_key: &source_cfg.tls_key,
        tls_ca: &source_cfg.tls_ca,
    };
    let install_plan = plan::plan_install(&dir, &sources);
    command::refuse_downgrade(&dir.join(plan::exe_name()), agent_core::VERSION)?;

    // Stage and verify the new files first: a failure here leaves any existing
    // installation untouched.
    let replacing = ensure_owned(&naming, &owned_dirs(&naming, &instance_id, &dir))?;
    let legacy = find_legacy(&instance_id)?;
    let staging = staging_dir(&dir);
    let staged_plan = plan::plan_install(&staging, &sources);
    let key_dirs: Vec<PathBuf> = conf_path
        .parent()
        .map(Path::to_path_buf)
        .into_iter()
        .chain([dir.clone()])
        .collect();
    // An installed agent is always updated; only a brand-new one is refused for where it
    // would live (the staging directory shares every parent with it).
    let existing = replacing || !legacy.is_empty() || dir.join(plan::CONF_NAME).is_file();
    let verified = stage_and_check(&staged_plan, args.skip_check, &key_dirs).and_then(|()| {
        if existing {
            return Ok(());
        }
        match platform::location_findings(&staging, None) {
            Ok(found) => match winacl::verdict(false, &found) {
                Err(why) => bail!(
                    "{}",
                    crate::i18n::t_fmt("install.nothing_installed", &[("why", &why)])
                ),
                Ok(_) => Ok(()),
            },
            // Not knowing blocks nobody; the elevated command checks again.
            Err(e) => {
                eprintln!(
                    "warning: {}",
                    crate::i18n::t_fmt(
                        "common.permissions_check_failed",
                        &[("error", &format!("{e:#}"))]
                    )
                );
                Ok(())
            }
        }
    });
    if let Err(e) = verified {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }

    // Swap: stop the owned service, then upgrade any older shared install of this instance
    // and move the staged files in, register and start - see [`migrate_and_install`].
    if replacing {
        platform::remove_existing_service(&naming)?;
        println!("Stopped the existing {} service", naming.service);
    }
    let installed = migrate_and_install(&SystemHost, &naming, &dir, &legacy, || {
        for (staged, target) in staged_plan.copies.iter().zip(&install_plan.copies) {
            // Installing from inside the install dir: that file is already in place (and
            // the running exe cannot be replaced).
            if same_file(&target.from, &target.to) {
                continue;
            }
            fs::rename(&staged.to, &target.to).with_context(|| {
                format!("moving {} to {}", staged.to.display(), target.to.display())
            })?;
        }
        move_staged_key(&staging, &dir)?;
        platform::register_and_start(&naming, &dir)
    });
    let _ = fs::remove_dir_all(&staging);
    installed?;
    println!("SQL Audit Agent installed");
    println!(
        "  service:   {} (running, starts automatically)",
        naming.service
    );
    println!("  instance:  {instance_id}");
    println!("  directory: {}", dir.display());
    println!("  config:    {}", install_plan.installed_conf.display());
    println!("  version:   {}", agent_core::VERSION);
    if cfg!(unix) {
        println!(
            "  uninstall: sudo {} --instance {instance_id} uninstall",
            command::NAME
        );
    } else {
        println!(
            "  uninstall: {} uninstall",
            dir.join(plan::exe_name()).display()
        );
    }
    let installed_exe = dir.join(plan::exe_name());
    let looked = platform::location_findings(&dir, Some(&installed_exe));
    if let Some(warning) = winacl::location_warning(looked) {
        eprintln!("warning: {warning}");
    }
    // Never fails the install; copied from the running binary, not the service's folder.
    let warnings = command::install_system(&exe);
    if warnings.is_empty() {
        println!("  console:   {} console", command::NAME);
    }
    let _ = command::report(&warnings);
    Ok(ExitCode::SUCCESS)
}

/// What `uninstall` and `status` act on: the install of one instance.
struct Target {
    instance_id: String,
    naming: Naming,
    /// Directory known to hold the install (the one this executable runs from).
    dir_hint: Option<PathBuf>,
}

/// Instance named by `--instance`, else the one declared by the `agent.conf` next to
/// this executable (an installed copy runs from its own directory).
fn resolve_target(explicit: Option<&str>) -> Result<Target> {
    let (instance_id, dir_hint) = match explicit {
        Some(id) => (id.to_string(), None),
        None => {
            let exe = std::env::current_exe().context("locating the running executable")?;
            let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
            let id = safefs::read_plain_text(&dir.join(plan::CONF_NAME))
                .ok()
                .and_then(|text| plan::conf_instance_id(&text))
                .context(
                    "cannot tell which instance to use: run this command from the install \
                     directory (the folder with agent.conf) or pass --instance <id>",
                )?;
            (id, Some(dir))
        }
    };
    let naming = Naming::for_instance(&instance_id).context("the instance id must not be empty")?;
    Ok(Target {
        instance_id,
        naming,
        dir_hint,
    })
}

pub fn uninstall(args: &[String]) -> Result<ExitCode> {
    let args = parse_uninstall_args(args)?;
    platform::require_privileges()?;
    let say = |msg: String| {
        if !args.quiet {
            println!("{msg}");
        }
    };
    let target = resolve_target(args.instance.as_deref())?;
    let naming = &target.naming;
    let default_dir = plan::instance_install_dir(&target.instance_id).unwrap_or_default();
    let mut dir = target
        .dir_hint
        .clone()
        .or_else(|| platform::registered_install_dir(naming))
        .unwrap_or(default_dir);
    let owned = ensure_owned(naming, &owned_dirs(naming, &target.instance_id, &dir))?;
    // Only an old shared install proven to be this very instance is removed with it.
    let legacy = find_legacy(&target.instance_id)?;
    if !dir.join(plan::CONF_NAME).is_file() {
        if let Some(old) = legacy.first() {
            dir.clone_from(&old.dir);
        }
    }
    let exe = std::env::current_exe().context("locating the running executable")?;

    // Resolve what to keep before anything is removed.
    let buffer_file = buffer_file_name(&dir);

    let mut removed = false;
    if owned && platform::remove_existing_service(naming)? {
        say(format!(
            "Stopped and removed the {} service",
            naming.service
        ));
        removed = true;
    }
    for old in legacy.iter().filter(|o| o.service) {
        if platform::remove_existing_service(&old.install.naming)? {
            say(format!(
                "Stopped and removed the legacy {} service",
                old.install.naming.service
            ));
            removed = true;
        }
        platform::unregister(&old.install.naming)?;
    }
    if !removed {
        say(format!("The {} service was not installed", naming.service));
    }
    platform::unregister(naming)?;

    if !dir.join(plan::CONF_NAME).is_file() {
        say(format!(
            "No installation found in {}; nothing else to remove",
            dir.display()
        ));
        let _ = command::report(&command::cleanup_system());
        return Ok(ExitCode::SUCCESS);
    }
    let running_inside = exe.parent().is_some_and(|p| same_file(p, &dir));
    let defer_exe = cfg!(windows) && running_inside;
    let left_other_instances = remove_install_files(
        &dir,
        args.keep_data,
        &buffer_file,
        defer_exe.then_some(exe.as_path()),
    )?;
    if defer_exe {
        platform::delete_running_exe(&exe, &dir)?;
        say("The agent executable is removed a few seconds after this command exits".to_string());
    } else if left_other_instances {
        let _ = fs::remove_dir(&dir);
    } else if !args.keep_data {
        fs::remove_dir(&dir).with_context(|| format!("removing {}", dir.display()))?;
    }
    if args.keep_data {
        say(format!("Kept buffer and cursor files in {}", dir.display()));
    }
    let _ = command::report(&command::cleanup_system());
    say("SQL Audit Agent uninstalled".to_string());
    Ok(ExitCode::SUCCESS)
}

/// Deletes what an install directory holds, keeping the buffer files with `keep_data`,
/// `keep_exe` and other instances' directories. Returns whether such a directory is left.
fn remove_install_files(
    dir: &Path,
    keep_data: bool,
    buffer_file: &str,
    keep_exe: Option<&Path>,
) -> Result<bool> {
    if !is_real_dir(dir) {
        bail!("{} is not a directory; nothing was removed", dir.display());
    }
    let mut left_other_instances = false;
    for entry in fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry.with_context(|| format!("reading {}", dir.display()))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if is_instance_dir(&path) {
            // An old shared directory is the parent of the per-instance ones.
            left_other_instances = true;
            continue;
        }
        if (keep_data && plan::is_data_file(&name, buffer_file))
            || keep_exe.is_some_and(|exe| same_file(&path, exe))
        {
            continue;
        }
        // A link is removed itself, never what it points to (remove_dir_all does not
        // follow links either).
        if is_real_dir(&path) {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path).or_else(|_| fs::remove_dir(&path))
        }
        .with_context(|| format!("removing {}", path.display()))?;
    }
    Ok(left_other_instances)
}

/// The last heartbeat line of the service's log, as `status` shows it.
fn heartbeat_line(log: &str) -> Option<String> {
    plan::last_heartbeat(log).map(printable)
}

/// What `status` reports (also shown by the console).
pub struct StatusReport {
    pub service: String,
    pub installed: bool,
    pub running: bool,
    pub text: String,
    /// Last heartbeat log line; `None` when not installed or none recorded yet.
    pub heartbeat: Option<String>,
    /// Directory holding the install, when known.
    pub dir: Option<PathBuf>,
}

/// Service state and last heartbeat of the instance (`explicit`, else the one next to this
/// executable). Read-only.
pub fn status_report(explicit: Option<&str>) -> Result<StatusReport> {
    let target = resolve_target(explicit)?;
    let mut naming = target.naming.clone();
    let mut info = platform::service_state(&naming)?;
    if !info.installed {
        // Not yet migrated: report the old shared service of this same instance.
        if let Some(old) = find_legacy(&target.instance_id)?.into_iter().next() {
            naming = old.install.naming;
            info = platform::service_state(&naming)?;
        }
    }
    let mut dir = None;
    let mut heartbeat = None;
    if info.installed {
        let d = target
            .dir_hint
            .or_else(|| platform::registered_install_dir(&naming))
            .unwrap_or_default();
        heartbeat = platform::recent_log(&naming, &d).and_then(|log| heartbeat_line(&log));
        dir = Some(d);
    }
    Ok(StatusReport {
        service: naming.service,
        installed: info.installed,
        running: info.running,
        text: info.text,
        heartbeat,
        dir,
    })
}

pub fn status(args: &[String]) -> Result<ExitCode> {
    let args = parse_status_args(args)?;
    let report = status_report(args.instance.as_deref())?;
    println!("Service {}: {}", report.service, report.text);
    if report.installed {
        match &report.heartbeat {
            Some(line) => println!("Last heartbeat: {line}"),
            None => println!("Last heartbeat: none recorded yet"),
        }
    }
    Ok(if report.running {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(args: &[&str]) -> Vec<String> {
        args.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn untrusted_config_folder_decision_fails_closed_naming_the_folder() {
        let _lang = crate::i18n::use_lang(crate::i18n::Lang::En);
        let dir = Path::new("agent-config");
        assert!(config_dir_decision(dir, &[]).is_ok());
        let found = winacl::untrusted_writers(&format!(
            "A|F|{}|S-1-5-11|{}",
            dir.display(),
            0x0013_01BF_u32
        ));
        let error = config_dir_decision(dir, &found).unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains("agent-config"), "{text}");
    }

    #[cfg(windows)]
    #[test]
    fn install_refuses_a_config_folder_non_admins_can_write() {
        let _lang = crate::i18n::use_lang(crate::i18n::Lang::En);
        let root = tempfile::tempdir().unwrap();
        let conf = root.path().join(plan::CONF_NAME);
        fs::write(&conf, "INSTANCE_ID=sql-01\n").unwrap();
        let error = check_config_dir(root.path()).unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains(&root.path().display().to_string()), "{text}");
    }

    #[cfg(windows)]
    #[test]
    fn config_file_acl_is_checked_too() {
        let _lang = crate::i18n::use_lang(crate::i18n::Lang::En);
        let root = tempfile::tempdir().unwrap();
        let conf = root.path().join(plan::CONF_NAME);
        fs::write(&conf, "INSTANCE_ID=sql-01\n").unwrap();
        let error = check_config_file(root.path(), &conf).unwrap_err();
        let text = format!("{error:#}");
        assert!(text.contains(&conf.display().to_string()), "{text}");
    }

    #[test]
    fn install_messages_are_spanish_by_default_and_english_when_selected() {
        let _lang = crate::i18n::use_lang(crate::i18n::Lang::Es);
        assert_eq!(
            crate::i18n::t_fmt("install.nothing_installed", &[("why", "denied")]),
            "denied\nNo se instaló nada."
        );
        assert_eq!(
            crate::i18n::t_fmt("common.permissions_check_failed", &[("error", "boom")]),
            "no se pudieron comprobar los permisos: boom"
        );
        crate::i18n::set(crate::i18n::Lang::En);
        assert_eq!(
            crate::i18n::t_fmt("install.nothing_installed", &[("why", "denied")]),
            "denied\nNothing was installed."
        );
        assert_eq!(
            crate::i18n::t_fmt("common.permissions_check_failed", &[("error", "boom")]),
            "could not check permissions: boom"
        );
    }

    #[test]
    fn install_args_require_config_and_accept_options() {
        assert_eq!(
            parse_install_args(&s(&[
                "--config",
                "a.conf",
                "--install-dir",
                "D",
                "--skip-check"
            ]))
            .unwrap(),
            InstallArgs {
                config: "a.conf".into(),
                install_dir: Some("D".into()),
                skip_check: true
            }
        );
        let answers = parse_install_args(&s(&["--answers", "a.conf", "--skip-check"])).unwrap();
        assert_eq!(
            answers,
            InstallArgs {
                config: "a.conf".into(),
                install_dir: None,
                skip_check: true
            }
        );
        let e = parse_install_args(&s(&["--answers", "a", "--config", "b"])).unwrap_err();
        assert_eq!(e.to_string(), "use only one of --config and --answers");
        let e = parse_install_args(&s(&["--config", "a", "--answers", "b"])).unwrap_err();
        assert_eq!(e.to_string(), "use only one of --config and --answers");
        // Repeating one flag keeps the last value (baseline behaviour).
        for flag in ["--config", "--answers"] {
            let last = parse_install_args(&s(&[flag, "a", flag, "b"])).unwrap();
            assert_eq!(last.config, PathBuf::from("b"));
        }
        let e = parse_install_args(&s(&["--answers"])).unwrap_err();
        assert_eq!(e.to_string(), "missing value for --answers");
        let e = parse_install_args(&s(&["--skip-check"])).unwrap_err();
        assert_eq!(e.to_string(), "install needs --config <path>");
        let e = parse_install_args(&s(&["--config"])).unwrap_err();
        assert_eq!(e.to_string(), "missing value for --config");
        let e = parse_install_args(&s(&["--config", "a", "--nope"])).unwrap_err();
        assert_eq!(e.to_string(), "unknown argument: --nope");
    }

    #[test]
    fn owned_dirs_are_the_requested_and_the_instance_default_only() {
        let naming = Naming::for_instance("sql-01").unwrap();
        let dirs = owned_dirs(&naming, "sql-01", Path::new("/requested"));
        assert!(dirs.contains(&PathBuf::from("/requested")));
        assert!(dirs.contains(&plan::default_install_dir().join("sql-01")));
        // The shared parent (the old single-instance dir) is not an own dir: a service
        // running from there is another install, never replaced as "ours".
        assert!(!dirs.contains(&plan::default_install_dir()));
        assert!(!dirs.contains(&plan::legacy_default_install_dir()));
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sqlaudit-install-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    use std::cell::RefCell;

    /// Records every service operation, optionally failing the install step.
    #[derive(Default)]
    struct FakeHost {
        calls: RefCell<Vec<String>>,
    }

    impl FakeHost {
        fn log(&self, s: String) {
            self.calls.borrow_mut().push(s);
        }
        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }
    }

    impl Host for FakeHost {
        fn stop(&self, n: &Naming) -> Result<()> {
            self.log(format!("stop {}", n.service));
            Ok(())
        }
        fn start(&self, n: &Naming) -> Result<()> {
            self.log(format!("start {}", n.service));
            Ok(())
        }
        fn remove_service(&self, n: &Naming) -> Result<bool> {
            self.log(format!("remove {}", n.service));
            Ok(true)
        }
        fn unregister(&self, n: &Naming) -> Result<()> {
            self.log(format!("unregister {}", n.service));
            Ok(())
        }
        fn restrict_dir(&self, _dir: &Path) -> Result<()> {
            Ok(())
        }
    }

    fn legacy_match(dir: &Path, service: bool) -> LegacyMatch {
        LegacyMatch {
            install: plan::legacy_installs().remove(1),
            dir: dir.to_path_buf(),
            service,
        }
    }

    fn seed_legacy(old: &Path) {
        fs::create_dir_all(old.join("logs")).unwrap();
        for (name, body) in [
            ("audit-buffer.dat", "legacy-buffer"),
            ("audit-buffer.dat.cursor", "42"),
            ("exclusions.json", "{}"),
            ("agent.conf", "INSTANCE_ID=sql-01\n"),
            ("client.key", "old key"),
            ("client.crt", "old crt"),
            ("ca.crt", "old ca"),
            (plan::exe_name(), "old exe"),
            ("logs/agent.log", "log"),
        ] {
            fs::write(old.join(name), body).unwrap();
        }
    }

    fn naming() -> Naming {
        Naming::for_instance("sql-01").unwrap()
    }

    #[test]
    fn migration_deletes_the_legacy_service_only_after_the_new_one_runs() {
        let root = scratch("order");
        let (old, new) = (root.join("old"), root.join("new"));
        seed_legacy(&old);
        let host = FakeHost::default();
        migrate_and_install(&host, &naming(), &new, &[legacy_match(&old, true)], || {
            host.log("install+start".into());
            // At this point the legacy service is stopped but still registered
            // and its files are still in place.
            assert!(old.join("agent.conf").is_file());
            assert!(old.join("audit-buffer.dat").is_file());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            host.calls(),
            [
                "stop SqlAuditAgent",
                "install+start",
                "remove SqlAuditAgent",
                "unregister SqlAuditAgent"
            ]
        );
        assert_eq!(
            fs::read_to_string(new.join("audit-buffer.dat")).unwrap(),
            "legacy-buffer"
        );
        assert_eq!(
            fs::read_to_string(new.join("audit-buffer.dat.cursor")).unwrap(),
            "42"
        );
        assert!(new.join("logs").join("agent.log").is_file());
        for replaced in ["agent.conf", "client.key", "client.crt", "ca.crt"] {
            assert!(
                !new.join(replaced).exists(),
                "{replaced} must not be copied"
            );
            assert!(!old.join(replaced).exists(), "{replaced} should be gone");
        }
        assert!(!old.exists(), "empty legacy dir is removed");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_failure_after_stopping_legacy_restores_it_and_removes_the_partial_install() {
        let root = scratch("rollback");
        let (old, new) = (root.join("old"), root.join("new"));
        seed_legacy(&old);
        let host = FakeHost::default();
        let err = migrate_and_install(&host, &naming(), &new, &[legacy_match(&old, true)], || {
            bail!("the service did not reach Running")
        })
        .unwrap_err();
        assert!(err.to_string().contains("did not reach Running"));
        assert_eq!(
            host.calls(),
            [
                "stop SqlAuditAgent",
                "remove SqlAuditAgent$sql-01",
                "unregister SqlAuditAgent$sql-01",
                "start SqlAuditAgent"
            ]
        );
        assert!(!new.exists(), "partial new directory removed");
        for kept in [
            "agent.conf",
            "client.key",
            "audit-buffer.dat",
            "exclusions.json",
        ] {
            assert!(
                old.join(kept).is_file(),
                "{kept} must survive a failed migration"
            );
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rerunning_after_a_failed_migration_completes_it() {
        let root = scratch("rerun");
        let (old, new) = (root.join("old"), root.join("new"));
        seed_legacy(&old);
        let host = FakeHost::default();
        let legacy = [legacy_match(&old, true)];
        assert!(migrate_and_install(&host, &naming(), &new, &legacy, || bail!("boom")).is_err());
        migrate_and_install(&host, &naming(), &new, &legacy, || Ok(())).unwrap();
        assert_eq!(
            fs::read_to_string(new.join("audit-buffer.dat")).unwrap(),
            "legacy-buffer"
        );
        assert!(!old.exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_leftover_legacy_dir_without_service_is_finished_without_touching_services() {
        let root = scratch("leftover");
        let (old, new) = (root.join("old"), root.join("new"));
        seed_legacy(&old);
        let host = FakeHost::default();
        migrate_and_install(&host, &naming(), &new, &[legacy_match(&old, false)], || {
            Ok(())
        })
        .unwrap();
        assert!(host.calls().is_empty(), "{:?}", host.calls());
        assert!(new.join("audit-buffer.dat").is_file());
        assert!(!old.exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn migration_never_overwrites_the_new_instance_data_and_keeps_the_conflicting_legacy_copy() {
        let root = scratch("nooverwrite");
        let (old, new) = (root.join("old"), root.join("new"));
        seed_legacy(&old);
        fs::create_dir_all(new.join("logs")).unwrap();
        fs::write(new.join("audit-buffer.dat"), "new-buffer").unwrap();
        fs::write(new.join("logs").join("agent.log"), "new log").unwrap();
        let host = FakeHost::default();
        migrate_and_install(&host, &naming(), &new, &[legacy_match(&old, true)], || {
            Ok(())
        })
        .unwrap();
        assert_eq!(
            fs::read_to_string(new.join("audit-buffer.dat")).unwrap(),
            "new-buffer"
        );
        assert_eq!(
            fs::read_to_string(new.join("logs").join("agent.log")).unwrap(),
            "new log"
        );
        // Not in the new dir yet: copied. Conflicting legacy state is not deleted.
        assert_eq!(
            fs::read_to_string(new.join("audit-buffer.dat.cursor")).unwrap(),
            "42"
        );
        assert_eq!(
            fs::read_to_string(old.join("audit-buffer.dat")).unwrap(),
            "legacy-buffer"
        );
        assert!(!old.join("agent.conf").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn other_instance_dirs_inside_the_legacy_dir_are_never_copied_or_removed() {
        let root = scratch("others");
        let (old, new) = (root.join("agent"), root.join("agent").join("sql-01"));
        seed_legacy(&old);
        let other = old.join("sql-02");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("agent.conf"), "INSTANCE_ID=sql-02\n").unwrap();
        fs::write(other.join("audit-buffer.dat"), "other").unwrap();
        let host = FakeHost::default();
        migrate_and_install(&host, &naming(), &new, &[legacy_match(&old, true)], || {
            Ok(())
        })
        .unwrap();
        assert_eq!(
            fs::read_to_string(other.join("audit-buffer.dat")).unwrap(),
            "other"
        );
        assert!(!new.join("sql-02").exists());
        assert!(old.is_dir());
        fs::remove_dir_all(&root).unwrap();
    }

    const PLAIN_CONF: &str = "INSTANCE_ID=sql-01\nTLS_KEY=/elsewhere/k.pem\nSQL_PASSWORD=hunter2\n";

    #[test]
    fn staging_converts_the_plain_password_and_keeps_the_key_in_the_staged_dir() {
        let staging = scratch("stage-enc");
        let out = stage_conf_text(PLAIN_CONF, &staging).unwrap();
        assert!(!out.contains("hunter2") && !out.contains("SQL_PASSWORD="));
        assert!(out.contains("SQL_PASSWORD_ENC=v1:"));
        assert!(out.contains("TLS_KEY=client.key"), "{out}");
        assert!(staging.join(agent_core::KEY_FILE_NAME).is_file());

        // The key moves with the install and the result decrypts there.
        let dir = scratch("stage-enc-dir");
        move_staged_key(&staging, &dir).unwrap();
        assert!(!staging.join(agent_core::KEY_FILE_NAME).exists());
        let (values, _) = config::parse_conf(&out).unwrap();
        assert_eq!(
            crate::secret::decrypt_password(&dir, "sql-01", &values[crate::secret::ENC_KEY])
                .unwrap(),
            "hunter2"
        );
        fs::remove_dir_all(&staging).unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn staging_a_conf_without_a_plain_password_changes_nothing_and_creates_no_key() {
        let staging = scratch("stage-none");
        let text = "INSTANCE_ID=sql-01\nTLS_CA=ca.crt\n";
        assert_eq!(stage_conf_text(text, &staging).unwrap(), text);
        assert!(!staging.join(agent_core::KEY_FILE_NAME).exists());
        move_staged_key(&staging, &staging.join("missing")).unwrap();
        fs::remove_dir_all(&staging).unwrap();
    }

    #[test]
    fn an_existing_key_is_reused_by_staging() {
        let (from, staging) = (scratch("seed-from"), scratch("seed-to"));
        let none = scratch("seed-none");
        fs::write(from.join(agent_core::KEY_FILE_NAME), b"existing-key").unwrap();
        seed_key(&staging, &[none.clone(), from.clone()]).unwrap();
        assert_eq!(
            fs::read(staging.join(agent_core::KEY_FILE_NAME)).unwrap(),
            b"existing-key"
        );
        let empty = scratch("seed-empty");
        seed_key(&empty, std::slice::from_ref(&none)).unwrap();
        assert!(!empty.join(agent_core::KEY_FILE_NAME).exists());
        for d in [from, staging, none, empty] {
            fs::remove_dir_all(&d).unwrap();
        }
    }

    #[test]
    fn uninstall_removes_planted_links_and_never_what_they_point_to() {
        let root = scratch("planted");
        let (dir, victim, other) = (root.join("a"), root.join("victim"), root.join("other"));
        for d in [&dir, &victim, &other] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(victim.join("keep"), "x").unwrap();
        fs::write(other.join("agent.conf"), "x").unwrap();
        fs::write(dir.join("agent.conf"), "x").unwrap();
        crate::safefs::link_dir(&dir.join("logs"), &victim);
        crate::safefs::link_dir(&dir.join("looks-like-an-instance"), &other);
        assert!(!remove_install_files(&dir, false, "audit-buffer.dat", None).unwrap());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        assert!(victim.join("keep").is_file() && other.join("agent.conf").is_file());
        // A linked install directory is refused outright.
        let linked = root.join("linked");
        crate::safefs::link_dir(&linked, &victim);
        assert!(remove_install_files(&linked, false, "audit-buffer.dat", None).is_err());
        assert!(victim.join("keep").is_file());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn migration_never_follows_links_in_either_directory() {
        let root = scratch("migrate-links");
        let (old, new, secret) = (root.join("old"), root.join("new"), root.join("secret"));
        for d in [&old, &new, &secret] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(secret.join("shadow"), "root only").unwrap();
        crate::safefs::link_dir(&old.join("logs"), &secret);
        fs::write(old.join("audit-buffer.dat"), "b").unwrap();
        copy_legacy_state(&old, &new, "audit-buffer.dat").unwrap();
        assert!(
            !new.join("logs").join("shadow").exists(),
            "source link followed"
        );
        assert!(new.join("audit-buffer.dat").is_file());

        // A directory link: `remove_dir` on Windows, `remove_file` on unix.
        fs::remove_dir(old.join("logs"))
            .or_else(|_| fs::remove_file(old.join("logs")))
            .unwrap();
        fs::create_dir_all(old.join("logs")).unwrap();
        fs::write(old.join("logs").join("planted"), "data").unwrap();
        crate::safefs::link_dir(&new.join("logs"), &secret);
        copy_legacy_state(&old, &new, "audit-buffer.dat").unwrap();
        assert!(
            !secret.join("planted").exists(),
            "destination link followed"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_heartbeat_line_of_the_service_carries_no_control_characters() {
        let line = heartbeat_line("x\n1 connected to controld \x1b]0;x\x07\u{9b}2J\n").unwrap();
        assert!(!line.chars().any(char::is_control), "{line:?}");
        assert!(line.starts_with("1 connected to controld"));
    }

    #[test]
    fn instance_dirs_are_recognised_by_their_agent_conf() {
        let root = scratch("instdir");
        assert!(!is_instance_dir(&root));
        fs::write(root.join("agent.conf"), "x").unwrap();
        assert!(is_instance_dir(&root));
        assert!(!is_instance_dir(&root.join("agent.conf")));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn status_and_uninstall_accept_an_explicit_instance() {
        assert_eq!(
            parse_status_args(&s(&["--instance", "sql-01"])).unwrap(),
            StatusArgs {
                instance: Some("sql-01".into())
            }
        );
        assert_eq!(
            parse_status_args(&[]).unwrap(),
            StatusArgs { instance: None }
        );
        assert!(parse_status_args(&s(&["--nope"])).is_err());
        assert_eq!(
            parse_uninstall_args(&s(&["--instance", "sql-01", "--quiet"]))
                .unwrap()
                .instance
                .as_deref(),
            Some("sql-01")
        );
        for bad in [&["--instance"][..], &["--instance", " "][..]] {
            assert!(parse_uninstall_args(&s(bad)).is_err());
            assert!(parse_status_args(&s(bad)).is_err());
        }
    }

    #[test]
    fn installer_requires_the_service_to_stay_running_for_the_hold_window() {
        use std::cell::Cell;
        let timing = StartTiming {
            timeout: Duration::from_secs(5),
            poll: Duration::from_millis(500),
            hold: Duration::from_secs(4),
        };
        let now = Cell::new(Duration::ZERO);
        let polls = Cell::new(0);
        let outcome = wait_until_stable(
            timing,
            || {
                polls.set(polls.get() + 1);
                Ok(true)
            },
            || now.get(),
            |step| now.set(now.get() + step),
        );
        assert!(outcome.is_ok(), "{outcome:?}");
        assert_eq!(now.get(), timing.hold);
        assert_eq!(polls.get(), 1 + 8);
    }

    #[test]
    fn installer_rejects_a_service_that_stops_during_the_hold_window() {
        use std::cell::Cell;
        let timing = StartTiming {
            timeout: Duration::from_secs(5),
            poll: Duration::from_millis(500),
            hold: Duration::from_secs(4),
        };
        let now = Cell::new(Duration::ZERO);
        let polls = Cell::new(0);
        let outcome = wait_until_stable(
            timing,
            || {
                let n = polls.get();
                polls.set(n + 1);
                // Running at start and 0.5s, stopped at 1s.
                Ok(n < 2)
            },
            || now.get(),
            |step| now.set(now.get() + step),
        );
        assert!(
            matches!(outcome, Err(StabilityFailure::Stopped)),
            "{outcome:?}"
        );
        assert_eq!(now.get(), Duration::from_secs(1));
        assert_eq!(polls.get(), 3);
    }

    #[test]
    fn installer_times_out_when_the_service_never_reaches_running() {
        use std::cell::Cell;
        let timing = StartTiming {
            timeout: Duration::from_secs(1),
            poll: Duration::from_millis(250),
            hold: Duration::from_secs(4),
        };
        let now = Cell::new(Duration::ZERO);
        let polls = Cell::new(0);
        let outcome = wait_until_stable(
            timing,
            || {
                polls.set(polls.get() + 1);
                Ok(false)
            },
            || now.get(),
            |step| now.set(now.get() + step),
        );
        assert!(
            matches!(outcome, Err(StabilityFailure::Timeout)),
            "{outcome:?}"
        );
        assert_eq!(now.get(), timing.timeout);
        assert_eq!(polls.get(), 5);
    }

    #[test]
    fn uninstall_args_accept_quiet_and_keep_data_only() {
        assert_eq!(
            parse_uninstall_args(&s(&["--quiet", "--keep-data"])).unwrap(),
            UninstallArgs {
                quiet: true,
                keep_data: true,
                instance: None
            }
        );
        assert_eq!(
            parse_uninstall_args(&[]).unwrap(),
            UninstallArgs {
                quiet: false,
                keep_data: false,
                instance: None
            }
        );
        assert!(parse_uninstall_args(&s(&["--force"])).is_err());
    }
}
