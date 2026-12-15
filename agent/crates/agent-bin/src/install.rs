//! `install`, `uninstall` and `status` subcommands. Platform specifics live in
//! `platform_*`; the layout decisions in `plan`.

use crate::check;
use crate::config;
use crate::plan::{self, Sources};
use crate::platform;
use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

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
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--skip-check" => skip_check = true,
            "--config" | "--install-dir" => {
                let v = it
                    .next()
                    .with_context(|| format!("missing value for {a}"))?;
                if a == "--config" {
                    config = Some(PathBuf::from(v));
                } else {
                    install_dir = Some(PathBuf::from(v));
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
}

fn parse_uninstall_args(args: &[String]) -> Result<UninstallArgs> {
    let mut out = UninstallArgs {
        quiet: false,
        keep_data: false,
    };
    for a in args {
        match a.as_str() {
            "--quiet" => out.quiet = true,
            "--keep-data" => out.keep_data = true,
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

/// Directories an install of ours may live in: the requested one, the platform default,
/// the legacy default and the one recorded by a previous install.
fn owned_dirs(requested: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![
        requested.to_path_buf(),
        plan::default_install_dir(),
        plan::legacy_default_install_dir(),
    ];
    dirs.extend(platform::registered_install_dir());
    dirs
}

/// Whether the service name is taken by a service of ours (`Ok(true)`), free
/// (`Ok(false)`), or held by another product, which is an error: it is never touched.
fn ensure_owned(dirs: &[PathBuf]) -> Result<bool> {
    match platform::existing_binary_path()? {
        None => Ok(false),
        Some(command) if plan::owns_command(&command, dirs) => Ok(true),
        Some(command) => bail!(
            "service {} already exists but does not belong to this agent (its binary is \
             `{command}`); refusing to modify it. Nothing was changed",
            plan::SERVICE_NAME
        ),
    }
}

/// Sibling directory the new files are prepared in before they replace the old ones.
fn staging_dir(dir: &Path) -> PathBuf {
    let mut name = dir.as_os_str().to_os_string();
    name.push(".staging");
    PathBuf::from(name)
}

/// Copies the plan's files into its (restricted) directory and runs the check against
/// the staged config unless `skip_check`.
fn stage_and_check(staged: &plan::InstallPlan, skip_check: bool) -> Result<()> {
    let dir = &staged.install_dir;
    if dir.exists() {
        fs::remove_dir_all(dir)
            .with_context(|| format!("clearing leftover staging directory {}", dir.display()))?;
    }
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    platform::restrict_dir(dir)?;
    for item in &staged.copies {
        if item.to == staged.installed_conf {
            let text = fs::read_to_string(&item.from)
                .with_context(|| format!("reading {}", item.from.display()))?;
            fs::write(&item.to, plan::rewrite_tls_paths(&text))
        } else {
            fs::copy(&item.from, &item.to).map(|_| ())
        }
        .with_context(|| format!("copying {} to {}", item.from.display(), item.to.display()))?;
        platform::harden_file(
            &item.to,
            item.to.file_name() == Some(plan::exe_name().as_ref()),
        )?;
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

pub fn install(args: &[String]) -> Result<ExitCode> {
    let args = parse_install_args(args)?;
    platform::require_privileges()?;

    // Validate everything that can be validated before touching the system.
    let conf_path = absolute(&args.config)?;
    if !conf_path.is_file() {
        bail!("config file {} not found", conf_path.display());
    }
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
    let dir = absolute(&args.install_dir.unwrap_or_else(plan::default_install_dir))?;
    let sources = Sources {
        exe: &exe,
        conf: &conf_path,
        tls_cert: &source_cfg.tls_cert,
        tls_key: &source_cfg.tls_key,
        tls_ca: &source_cfg.tls_ca,
    };
    let install_plan = plan::plan_install(&dir, &sources);

    // Stage and verify the new files first: a failure here leaves any existing
    // installation untouched.
    let replacing = ensure_owned(&owned_dirs(&dir))?;
    let staging = staging_dir(&dir);
    let staged_plan = plan::plan_install(&staging, &sources);
    let verified = stage_and_check(&staged_plan, args.skip_check);
    if let Err(e) = verified {
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }

    // Swap: stop the owned service, move the staged files in, register and start.
    if replacing {
        platform::remove_existing_service()?;
        println!("Stopped the existing {} service", plan::SERVICE_NAME);
    }
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    platform::restrict_dir(&dir)?;
    for (staged, target) in staged_plan.copies.iter().zip(&install_plan.copies) {
        // Installing from inside the install dir: that file is already in place (and the
        // running exe cannot be replaced).
        if same_file(&target.from, &target.to) {
            continue;
        }
        fs::rename(&staged.to, &target.to).with_context(|| {
            format!("moving {} to {}", staged.to.display(), target.to.display())
        })?;
    }
    let _ = fs::remove_dir_all(&staging);

    platform::register_and_start(&dir)?;
    println!("SQL Audit Agent installed");
    println!(
        "  service:   {} (running, starts automatically)",
        plan::SERVICE_NAME
    );
    println!("  directory: {}", dir.display());
    println!("  config:    {}", install_plan.installed_conf.display());
    println!("  version:   {}", env!("CARGO_PKG_VERSION"));
    println!(
        "  uninstall: {} uninstall",
        dir.join(plan::exe_name()).display()
    );
    Ok(ExitCode::SUCCESS)
}

/// The directory `install` recorded, else the platform default.
fn installed_dir() -> PathBuf {
    platform::registered_install_dir().unwrap_or_else(plan::default_install_dir)
}

pub fn uninstall(args: &[String]) -> Result<ExitCode> {
    let args = parse_uninstall_args(args)?;
    platform::require_privileges()?;
    let say = |msg: String| {
        if !args.quiet {
            println!("{msg}");
        }
    };
    let dir = installed_dir();
    let owned = ensure_owned(&owned_dirs(&dir))?;
    let exe = std::env::current_exe().context("locating the running executable")?;

    // Resolve what to keep before anything is removed.
    let buffer_file = config::load(
        [
            "--config".to_string(),
            dir.join(plan::CONF_NAME).to_string_lossy().into_owned(),
        ],
        |_| None,
        None,
    )
    .ok()
    .and_then(|i| {
        i.config
            .buffer_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
    })
    .unwrap_or_else(|| "audit-buffer.dat".to_string());

    if owned && platform::remove_existing_service()? {
        say(format!(
            "Stopped and removed the {} service",
            plan::SERVICE_NAME
        ));
    } else {
        say(format!(
            "The {} service was not installed",
            plan::SERVICE_NAME
        ));
    }
    platform::unregister()?;

    if !dir.join(plan::CONF_NAME).is_file() {
        say(format!(
            "No installation found in {}; nothing else to remove",
            dir.display()
        ));
        return Ok(ExitCode::SUCCESS);
    }
    let running_inside = exe.parent().is_some_and(|p| same_file(p, &dir));
    let defer_exe = cfg!(windows) && running_inside;
    for entry in fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry.with_context(|| format!("reading {}", dir.display()))?;
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if (args.keep_data && plan::is_data_file(&name, &buffer_file))
            || (defer_exe && same_file(&path, &exe))
        {
            continue;
        }
        if path.is_dir() {
            fs::remove_dir_all(&path)
        } else {
            fs::remove_file(&path)
        }
        .with_context(|| format!("removing {}", path.display()))?;
    }
    if defer_exe {
        platform::delete_running_exe(&exe, &dir)?;
        say("The agent executable is removed a few seconds after this command exits".to_string());
    } else if !args.keep_data {
        fs::remove_dir(&dir).with_context(|| format!("removing {}", dir.display()))?;
    }
    if args.keep_data {
        say(format!("Kept buffer and cursor files in {}", dir.display()));
    }
    say("SQL Audit Agent uninstalled".to_string());
    Ok(ExitCode::SUCCESS)
}

pub fn status(args: &[String]) -> Result<ExitCode> {
    if let Some(a) = args.first() {
        bail!("unknown argument: {a}");
    }
    let info = platform::service_state()?;
    println!("Service {}: {}", plan::SERVICE_NAME, info.text);
    if info.installed {
        let heartbeat = platform::recent_log(&installed_dir())
            .and_then(|log| plan::last_heartbeat(&log).map(str::to_string));
        match heartbeat {
            Some(line) => println!("Last heartbeat: {line}"),
            None => println!("Last heartbeat: none recorded yet"),
        }
    }
    Ok(if info.running {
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
        let e = parse_install_args(&s(&["--skip-check"])).unwrap_err();
        assert_eq!(e.to_string(), "install needs --config <path>");
        let e = parse_install_args(&s(&["--config"])).unwrap_err();
        assert_eq!(e.to_string(), "missing value for --config");
        let e = parse_install_args(&s(&["--config", "a", "--nope"])).unwrap_err();
        assert_eq!(e.to_string(), "unknown argument: --nope");
    }

    #[test]
    fn owned_dirs_include_legacy_default_directory() {
        let dirs = owned_dirs(Path::new("/requested"));
        assert!(dirs.contains(&PathBuf::from("/requested")));
        assert!(dirs.contains(&plan::default_install_dir()));
        assert!(dirs.contains(&plan::legacy_default_install_dir()));
    }

    #[test]
    fn uninstall_args_accept_quiet_and_keep_data_only() {
        assert_eq!(
            parse_uninstall_args(&s(&["--quiet", "--keep-data"])).unwrap(),
            UninstallArgs {
                quiet: true,
                keep_data: true
            }
        );
        assert_eq!(
            parse_uninstall_args(&[]).unwrap(),
            UninstallArgs {
                quiet: false,
                keep_data: false
            }
        );
        assert!(parse_uninstall_args(&s(&["--force"])).is_err());
    }
}
