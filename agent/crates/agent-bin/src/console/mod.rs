//! `agent-bin console`: full-screen terminal UI to manage the agent (Linux and Windows,
//! keyboard only). State transitions live in [`app`], drawing in [`ui`], and everything that
//! touches the system in [`effects`].

pub mod ansi;
mod app;
mod effects;
mod ui;

use crate::confedit;
use crate::platform;
use anyhow::{bail, Context, Result};
use app::{App, Effect, Event};
use crossterm::event::{self as terminal_event, Event as TermEvent};
use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

const TICK: Duration = Duration::from_millis(100);

/// `console [--config <file>]`: the config file defaults to the `agent.conf` next to the
/// executable.
fn parse_args(args: &[String]) -> Result<Option<PathBuf>> {
    match args {
        [] => Ok(None),
        [flag, path] if flag == "--config" => Ok(Some(PathBuf::from(path))),
        [flag] if flag == "--config" => bail!("missing value for --config"),
        [other, ..] => bail!("unknown argument: {other}"),
    }
}

pub fn run(args: &[String]) -> Result<ExitCode> {
    let explicit = parse_args(args)?;
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        bail!(
            "console needs an interactive terminal; in scripts use the non-interactive \
             subcommands: status, check, discover, config, install --answers"
        );
    }
    let ctx = Arc::new(effects::Ctx {
        conf_path: confedit::conf_path(explicit)?,
        exe: std::env::current_exe().context("locating the running executable")?,
    });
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
    use super::parse_args;
    use std::path::PathBuf;

    fn a(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn console_accepts_only_an_optional_config_file() {
        assert_eq!(parse_args(&a(&[])).unwrap(), None);
        assert_eq!(
            parse_args(&a(&["--config", "x.conf"])).unwrap(),
            Some(PathBuf::from("x.conf"))
        );
        assert!(parse_args(&a(&["--config"])).is_err());
        assert!(parse_args(&a(&["--nope"])).is_err());
    }
}
