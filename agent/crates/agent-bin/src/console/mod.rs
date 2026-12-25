//! `agent-bin console`: full-screen terminal UI to manage the agent (Linux and Windows,
//! keyboard only). State transitions live in [`app`], drawing in [`ui`], and everything that
//! touches the system in [`effects`].

pub mod ansi;
mod app;
mod effects;
mod ui;

use crate::confedit;
use crate::i18n;
use crate::platform;
use anyhow::{bail, Context, Result};
use app::{App, Effect, Event};
use crossterm::event::{self as terminal_event, Event as TermEvent};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

const TICK: Duration = Duration::from_millis(100);

#[derive(Debug, Default, PartialEq, Eq)]
struct Args {
    config: Option<PathBuf>,
    lang: Option<String>,
}

fn parse_args(args: &[String]) -> Result<Args> {
    let mut parsed = Args::default();
    let mut it = args.iter().peekable();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--config" => {
                let path = it.next().context("missing value for --config")?;
                parsed.config = Some(PathBuf::from(path));
            }
            "--lang" => {
                if it.peek().is_some_and(|v| !v.starts_with("--")) {
                    parsed.lang = it.next().cloned();
                }
            }
            other if other.starts_with("--lang=") => {
                parsed.lang = Some(other["--lang=".len()..].to_string());
            }
            other => bail!("unknown argument: {other}"),
        }
    }
    Ok(parsed)
}

/// Reads `LANGUAGE` from the config file; missing or malformed files yield `None` so language
/// resolution never fails startup.
fn config_language(path: &Path) -> Option<String> {
    let text = crate::safefs::read_plain_text(path).ok()?;
    let (values, _) = crate::config::parse_conf(&text).ok()?;
    values.get(crate::config::LANGUAGE_KEY).cloned()
}

pub fn run(args: &[String]) -> Result<ExitCode> {
    let parsed = parse_args(args)?;
    let ctx = Arc::new(effects::Ctx {
        conf_path: confedit::conf_path(parsed.config)?,
        exe: std::env::current_exe().context("locating the running executable")?,
    });
    let config_lang = config_language(&ctx.conf_path);
    let env_lang = std::env::var("SQLAUDIT_LANG").ok();
    i18n::set(i18n::resolve(
        parsed.lang.as_deref(),
        env_lang.as_deref(),
        config_lang.as_deref(),
    ));
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        bail!(
            "console needs an interactive terminal; in scripts use the non-interactive \
             subcommands: status, check, discover, config, install --answers"
        );
    }
    let theme = ui::Theme::from_no_color(std::env::var("NO_COLOR").ok().as_deref());
    let mut app = App::new(platform::require_privileges().is_ok());
    let mut terminal = ratatui::try_init().context("starting the terminal UI")?;
    let result = event_loop(&mut terminal, &mut app, &ctx, theme);
    ratatui::restore();
    result?;
    Ok(ExitCode::SUCCESS)
}

fn event_loop(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    ctx: &Arc<effects::Ctx>,
    theme: ui::Theme,
) -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let mut pending: Vec<Effect> = app.init();
    loop {
        for effect in pending.drain(..) {
            effects::spawn(effect, Arc::clone(ctx), tx.clone());
        }
        terminal.draw(|frame| ui::render(frame, app, theme))?;
        if app.quit {
            return Ok(());
        }
        if terminal_event::poll(TICK).context("reading the keyboard")? {
            if let TermEvent::Key(key) = terminal_event::read().context("reading the keyboard")? {
                pending.extend(app.update(Event::Key(key)));
            }
        }
        while let Ok(msg) = rx.try_recv() {
            pending.extend(app.update(Event::Msg(msg)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{config_language, parse_args};
    use crate::i18n::{resolve, Lang};
    use std::path::PathBuf;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn console_accepts_an_optional_config_file_and_language_flag() {
        assert_eq!(parse_args(&a(&[])).unwrap(), Default::default());
        let parsed = parse_args(&a(&["--config", "x.conf"])).unwrap();
        assert_eq!(parsed.config, Some(PathBuf::from("x.conf")));
        assert_eq!(parsed.lang, None);
        let parsed = parse_args(&a(&["--lang", "en"])).unwrap();
        assert_eq!(parsed.lang.as_deref(), Some("en"));
        let parsed = parse_args(&a(&["--lang=es", "--config", "x.conf"])).unwrap();
        assert_eq!(parsed.config, Some(PathBuf::from("x.conf")));
        assert_eq!(parsed.lang.as_deref(), Some("es"));
        // An invalid or missing language value is ignored; startup is not failed.
        assert_eq!(
            parse_args(&a(&["--lang", "fr"])).unwrap().lang.as_deref(),
            Some("fr")
        );
        assert_eq!(parse_args(&a(&["--lang"])).unwrap().lang, None);
        assert!(parse_args(&a(&["--config"])).is_err());
        assert!(parse_args(&a(&["--nope"])).is_err());
    }

    #[test]
    fn config_language_reads_the_key_and_invalid_or_missing_files_fall_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.conf");
        assert_eq!(config_language(&path), None);
        std::fs::write(&path, "INSTANCE_ID=prod-1\nLANGUAGE=en\n").unwrap();
        assert_eq!(config_language(&path).as_deref(), Some("en"));
        std::fs::write(&path, "LANGUAGE=fr\n").unwrap();
        assert_eq!(
            resolve(None, None, config_language(&path).as_deref()),
            Lang::Es
        );
        std::fs::write(&path, "not a config line\n").unwrap();
        assert_eq!(config_language(&path), None);
    }
}
