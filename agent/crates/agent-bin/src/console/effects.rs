//! Runs the console's side effects on background threads and reports each result as a
//! [`Msg`]. Status, discovery and config edits reuse the agent code in-process; the connection
//! check and install/uninstall run as child processes of this executable (their output is
//! streamed to the screen, and nothing writes to the terminal the UI owns).

use super::ansi::{printable, strip_ansi};
use super::app::{Action, Effect, HealthLine, Level, Msg, PathEntry, StatusInfo};
use crate::command;
use crate::confedit;
use crate::config::{self, Config, SourceKind};
use crate::install;
use crate::plan::{self, Naming};
use crate::platform;
use crate::safefs::{self, Snapshot};
use anyhow::{Context, Result};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::Arc;

/// What the effects act on.
pub struct Ctx {
    pub conf_path: PathBuf,
    pub exe: PathBuf,
}

impl Ctx {
    fn conf_dir(&self) -> &Path {
        self.conf_path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    }

    /// Running as the `sqlaudit-agent` command on Linux: root, over files the service
    /// account can write.
    fn guarded(&self) -> bool {
        cfg!(unix) && command::is_launcher(&self.exe)
    }

    /// The config file to hand to code that opens the paths it names, and the private copy
    /// that must outlive that use.
    fn loadable_conf(&self) -> Result<(String, Option<Snapshot>)> {
        let copy = self
            .guarded()
            .then(|| Snapshot::take(&self.conf_path))
            .transpose()?;
        let path = copy.as_ref().map_or(&self.conf_path, |c| &c.conf);
        Ok((path.to_string_lossy().into_owned(), copy))
    }

    fn instance_id(&self) -> Result<String> {
        let text = safefs::read_plain_text(&self.conf_path)
            .with_context(|| format!("no se pudo leer {}", self.conf_path.display()))?;
        plan::conf_instance_id(&text).with_context(|| {
            format!(
                "{} no define INSTANCE_ID (use --config <archivo>)",
                self.conf_path.display()
            )
        })
    }
}

/// Starts `effect` on its own thread; the result arrives on `tx`.
pub fn spawn(effect: Effect, ctx: Arc<Ctx>, tx: Sender<Msg>) {
    std::thread::spawn(move || run(effect, &ctx, &tx));
}

fn run(effect: Effect, ctx: &Ctx, tx: &Sender<Msg>) {
    // A closed channel means the console is gone: nothing left to report to.
    let send = |m: Msg| {
        let _ = tx.send(m);
    };
    let text = |e: anyhow::Error| format!("{e:#}");
    match effect {
        Effect::LoadStatus => send(Msg::Status(status_info(ctx).map_err(text))),
        Effect::LoadConfig => send(Msg::ConfigText(
            safefs::read_plain_text(&ctx.conf_path)
                .with_context(|| format!("no se pudo leer {}", ctx.conf_path.display()))
                .map_err(text),
        )),
        Effect::SaveConfig { edits, password } => send(Msg::Saved(
            confedit::save_edits(&ctx.conf_path, &edits, password.as_deref()).map_err(text),
        )),
        Effect::RunCheck => {
            let args = ["--check".to_string(), "--config".to_string(), path_arg(ctx)];
            let env = check_log_filter(std::env::var_os("RUST_LOG").as_deref());
            let ok = child(ctx, &args, env, |l| send(Msg::CheckLine(l)));
            send(Msg::CheckDone(ok));
        }
        Effect::Discover => send(Msg::Discovered(discover(ctx).map_err(text))),
        Effect::RunAction(action) => {
            let ok = match action_args(action, ctx) {
                Ok(args) => child(ctx, &args, None, |l| send(Msg::ActionLine(l))),
                Err(e) => {
                    send(Msg::ActionLine(text(e)));
                    false
                }
            };
            send(Msg::ActionDone(ok));
        }
        Effect::LoadLogs => send(Msg::Logs(load_logs(ctx).map_err(text))),
    }
}

fn path_arg(ctx: &Ctx) -> String {
    ctx.conf_path.to_string_lossy().into_owned()
}

/// The `agent-bin` arguments that perform `action` (the same code as the CLI).
fn action_args(action: Action, ctx: &Ctx) -> Result<Vec<String>> {
    Ok(match action {
        Action::Install | Action::Update => {
            vec!["install".into(), "--config".into(), path_arg(ctx)]
        }
        Action::Uninstall { keep_data } => {
            let mut args = vec!["uninstall".into(), "--instance".into(), ctx.instance_id()?];
            if keep_data {
                args.push("--keep-data".into());
            }
            args
        }
    })
}

/// Runs this executable with `args` and optional environment overrides, passing each output
/// line (stdout and stderr, ANSI stripped) to `line`; true when it exits 0.
fn child(
    ctx: &Ctx,
    args: &[String],
    env: Option<(&str, &str)>,
    mut line: impl FnMut(String),
) -> bool {
    let mut cmd = Command::new(&ctx.exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some((key, value)) = env {
        cmd.env(key, value);
    }
    let spawned = cmd.spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            line(format!("No se pudo ejecutar {}: {e}", ctx.exe.display()));
            return false;
        }
    };
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        readers.push(pump(out, tx.clone()));
    }
    if let Some(err) = child.stderr.take() {
        readers.push(pump(err, tx.clone()));
    }
    drop(tx);
    for l in rx {
        line(l);
    }
    for r in readers {
        let _ = r.join();
    }
    child.wait().is_ok_and(|s| s.success())
}

/// Log filter for the check child: dependency crates log INFO noise (tiberius, rustls…), so
/// the console asks for WARN and above unless the user already chose a filter. The check's
/// own `[OK]`/`[INFO]`/`[WARN]`/`[FAIL]` lines go through println, not tracing, so they stay.
fn check_log_filter(rust_log: Option<&OsStr>) -> Option<(&'static str, &'static str)> {
    rust_log.is_none().then_some(("RUST_LOG", "warn"))
}

fn pump(
    stream: impl std::io::Read + Send + 'static,
    tx: Sender<String>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        for l in BufReader::new(stream)
            .lines()
            .map_while(std::result::Result::ok)
        {
            if tx.send(strip_ansi(&l)).is_err() {
                break;
            }
        }
    })
}

fn discover(ctx: &Ctx) -> Result<Vec<PathEntry>> {
    let (conf, _copy) = ctx.loadable_conf()?;
    let inv = config::load(
        [
            "--config".to_string(),
            conf,
            "--discover-audits".to_string(),
        ],
        |k| std::env::var(k).ok(),
        None,
    )
    .context("configuración no válida")?;
    let conn = inv.config.sql.as_ref().context(
        "faltan los datos de conexión a SQL Server (SQL_HOST, SQL_AUTH, SQL_USER y contraseña)",
    )?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("no se pudo iniciar el runtime")?;
    let entries = runtime
        .block_on(agent_core::discover_audits(conn))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(entries
        .into_iter()
        .map(|e| PathEntry {
            audit_name: e.audit_name,
            path: e.path,
            enabled: e.enabled,
            file_audit: e.file_audit,
        })
        .collect())
}

fn load_logs(ctx: &Ctx) -> Result<String> {
    let id = ctx.instance_id()?;
    let naming = Naming::for_instance(&id).context("INSTANCE_ID vacío")?;
    let dir = install::status_report(Some(&id))
        .ok()
        .and_then(|s| s.dir)
        .unwrap_or_else(|| ctx.conf_dir().to_path_buf());
    platform::recent_log(&naming, &dir)
        .map(|log| printable(&log))
        .context(
            "no hay log disponible (¿el servicio está instalado? en Linux se lee con journalctl)",
        )
}

fn status_info(ctx: &Ctx) -> Result<StatusInfo> {
    let id = ctx.instance_id()?;
    let report = install::status_report(Some(&id))?;
    let copy = ctx.loadable_conf();
    let loaded = match &copy {
        Ok((conf, _)) => config::load(["--config".to_string(), conf.clone()], |_| None, None),
        Err(e) => Err(anyhow::anyhow!("{e:#}")),
    };
    let needs_host_key = safefs::read_plain_text(&ctx.conf_path).is_ok_and(|t| {
        t.lines()
            .any(|l| l.trim_start().starts_with(crate::secret::ENC_KEY))
    });
    let mut health = health_lines(
        loaded
            .as_ref()
            .map(|i| &i.config)
            .map_err(|e| format!("{e:#}")),
        needs_host_key,
        ctx.conf_dir(),
        report.running,
        &|p| p.exists(),
    );
    if ctx.guarded() {
        let installed = command::installed_version(&ctx.conf_dir().join(plan::exe_name()));
        if let Some(text) = command::version_notice(&id, installed.as_deref()) {
            health.push(HealthLine {
                level: Level::Warn,
                text,
            });
        }
    }
    Ok(StatusInfo {
        service: report.service,
        installed: report.installed,
        running: report.running,
        state: report.text,
        heartbeat: report.heartbeat,
        version: agent_core::VERSION.to_string(),
        health,
    })
}

/// Local health checks (no network): config, TLS files, host key, source and service state.
pub fn health_lines(
    loaded: std::result::Result<&Config, String>,
    needs_host_key: bool,
    conf_dir: &Path,
    running: bool,
    exists: &dyn Fn(&Path) -> bool,
) -> Vec<HealthLine> {
    let line = |level, text: String| HealthLine { level, text };
    let mut out = Vec::new();
    match loaded {
        Err(e) => out.push(line(Level::Fail, format!("agent.conf no es válido: {e}"))),
        Ok(cfg) => {
            out.push(line(Level::Ok, "agent.conf válido".to_string()));
            for (what, path) in [
                ("certificado cliente", &cfg.tls_cert),
                ("clave del cliente", &cfg.tls_key),
                ("certificado CA", &cfg.tls_ca),
            ] {
                out.push(if exists(path) {
                    line(Level::Ok, format!("{what}: presente"))
                } else {
                    line(Level::Fail, format!("{what}: falta {}", path.display()))
                });
            }
            out.push(match cfg.source {
                SourceKind::SqlServer => line(Level::Ok, "origen: SQL Server".to_string()),
                SourceKind::Mock => line(
                    Level::Warn,
                    "origen: mock (no audita SQL Server)".to_string(),
                ),
            });
        }
    }
    if needs_host_key {
        let key = conf_dir.join(agent_core::KEY_FILE_NAME);
        out.push(if exists(&key) {
            line(
                Level::Ok,
                "clave de cifrado de la contraseña: presente".to_string(),
            )
        } else {
            line(
                Level::Fail,
                format!("clave de cifrado de la contraseña: falta {}", key.display()),
            )
        });
    }
    out.push(if running {
        line(Level::Ok, "servicio en ejecución".to_string())
    } else {
        line(Level::Warn, "servicio detenido o no instalado".to_string())
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(source: &str) -> Config {
        config::load(["--source".to_string(), source.to_string()], |_| None, None)
            .map(|i| i.config)
            .unwrap_or_else(|_| panic!("mock config"))
    }

    fn texts(lines: &[HealthLine], level: Level) -> Vec<String> {
        lines
            .iter()
            .filter(|l| l.level == level)
            .map(|l| l.text.clone())
            .collect()
    }

    #[test]
    fn health_reports_missing_files_and_state_without_the_network() {
        let c = cfg("mock");
        let present = |p: &Path| p.ends_with(c.tls_cert.file_name().unwrap());
        let lines = health_lines(Ok(&c), true, Path::new("/etc/a"), false, &present);
        let fails = texts(&lines, Level::Fail);
        assert_eq!(fails.len(), 3, "{fails:?}"); // key, CA and host key missing
        assert!(fails.iter().any(|t| t.contains("agent.key.secret")));
        assert!(texts(&lines, Level::Ok).contains(&"certificado cliente: presente".to_string()));
        let warns = texts(&lines, Level::Warn);
        assert!(warns.iter().any(|t| t.contains("mock")));
        assert!(warns.iter().any(|t| t.contains("detenido")));
    }

    #[test]
    fn health_with_everything_in_place_has_no_failures() {
        let c = cfg("mock");
        let lines = health_lines(Ok(&c), false, Path::new("."), true, &|_| true);
        assert!(texts(&lines, Level::Fail).is_empty());
        assert!(texts(&lines, Level::Ok).contains(&"servicio en ejecución".to_string()));
    }

    #[test]
    fn health_reports_an_invalid_config_and_skips_the_file_checks() {
        let lines = health_lines(Err("boom".into()), false, Path::new("."), true, &|_| true);
        assert_eq!(
            texts(&lines, Level::Fail),
            vec!["agent.conf no es válido: boom"]
        );
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn the_check_child_is_quiet_unless_rust_log_already_asks_for_more() {
        assert_eq!(check_log_filter(None), Some(("RUST_LOG", "warn")));
        assert_eq!(check_log_filter(Some(OsStr::new("info"))), None);
        assert_eq!(check_log_filter(Some(OsStr::new(""))), None);
    }

    #[test]
    fn uninstall_and_install_run_the_cli_commands() {
        let dir = tempfile::tempdir().unwrap();
        let conf = dir.path().join("agent.conf");
        std::fs::write(&conf, "INSTANCE_ID=prod-1\n").unwrap();
        let ctx = Ctx {
            conf_path: conf.clone(),
            exe: PathBuf::from("agent-bin"),
        };
        let conf_arg = conf.to_string_lossy().into_owned();
        assert_eq!(
            action_args(Action::Install, &ctx).unwrap(),
            ["install", "--config", conf_arg.as_str()]
        );
        assert_eq!(
            action_args(Action::Update, &ctx).unwrap(),
            ["install", "--config", conf_arg.as_str()]
        );
        assert_eq!(
            action_args(Action::Uninstall { keep_data: true }, &ctx).unwrap(),
            ["uninstall", "--instance", "prod-1", "--keep-data"]
        );
        assert_eq!(
            action_args(Action::Uninstall { keep_data: false }, &ctx).unwrap(),
            ["uninstall", "--instance", "prod-1"]
        );
        let missing = Ctx {
            conf_path: dir.path().join("none.conf"),
            exe: PathBuf::from("agent-bin"),
        };
        assert!(action_args(Action::Uninstall { keep_data: false }, &missing).is_err());
    }
}
