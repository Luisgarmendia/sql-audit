//! `sqlaudit-tui`: keyboard-only terminal console for the SQL Audit control
//! plane. Pure state lives in `app`, `connection`, `profile` and rendering in
//! `ui`; this file only does terminal and network I/O.

mod app;
mod client;
mod connection;
mod profile;
mod ui;

use std::io::{self, Stdout};
use std::panic;
use std::path::PathBuf;
use std::time::Duration;

use chrono::Utc;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, Event, KeyEvent, KeyEventKind};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::Terminal;

use app::{MainState, NavCounts};
use connection::{ConnectionEvent, ConnectionForm, ProbeStatus};
use sql_audit_desktop::api::{self, Overview, TlsConfig};

type Tui = Terminal<CrosstermBackend<Stdout>>;

enum Session {
    Connection(ConnectionForm),
    Main(Box<MainState>),
}

struct Runtime {
    session: Session,
    settings: profile::Settings,
    profile_path: Option<PathBuf>,
    tls: TlsConfig,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("sqlaudit-tui: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let cli = profile::parse_args(&args)?;
    let profile_path = profile::profile_path_from_env();
    let saved = match &profile_path {
        Some(path) => profile::load_profile(path)?,
        None => None,
    };
    let settings = profile::resolve_settings(
        &cli,
        std::env::var("SQLAUDIT_URL").ok(),
        std::env::var("SQLAUDIT_TOKEN_FILE").ok(),
        saved.as_ref(),
        |path| profile::read_token_file(std::path::Path::new(path)),
    )?;
    let tls = if cli.insecure {
        TlsConfig::insecure()
    } else {
        TlsConfig::default()
    };

    let effective = profile::ConnectionProfile::new(&settings.url, &settings.token);
    let mut form = ConnectionForm::new(Some(&effective));
    if saved.is_none() {
        form.save = !effective.is_complete();
    }

    let mut startup_main = None;
    if effective.is_complete() {
        match client::probe_overview(&settings.url, &settings.token, &tls) {
            Ok(overview) => {
                startup_main = Some(Box::new(state_from_overview(&settings, &overview)))
            }
            Err(error) => form.status = Some(ProbeStatus::Error(error)),
        }
    }

    let session = match startup_main {
        Some(state) => Session::Main(state),
        None => Session::Connection(form),
    };

    let mut terminal = init_terminal()?;
    let theme = ui::UiTheme::from_no_color(std::env::var("NO_COLOR").ok().as_deref());
    let result = event_loop(
        &mut terminal,
        theme,
        Runtime {
            session,
            settings,
            profile_path,
            tls,
        },
    );
    restore_terminal(&mut terminal);
    result
}

fn state_from_overview(settings: &profile::Settings, overview: &Overview) -> MainState {
    let connection = format!(
        "conectado a {} · {}",
        settings.url,
        api::control_plane_version_line(overview.version.as_deref())
    );
    let mut state = MainState::new(connection, NavCounts::from_overview(overview));
    state.mark_refreshed(Utc::now());
    state
}

fn probe(runtime_settings: &profile::Settings, tls: &TlsConfig) -> Result<Overview, String> {
    client::probe_overview(&runtime_settings.url, &runtime_settings.token, tls)
}

fn refresh(state: &mut MainState, settings: &profile::Settings, tls: &TlsConfig) {
    match probe(settings, tls) {
        Ok(overview) => {
            state.counts = NavCounts::from_overview(&overview);
            state.mark_refreshed(Utc::now());
        }
        Err(_) => {
            // Keep the last good data; the status bar still shows the
            // connection and the freshness of the last successful refresh.
        }
    }
}

fn event_loop(terminal: &mut Tui, theme: ui::UiTheme, mut runtime: Runtime) -> Result<(), String> {
    loop {
        match &runtime.session {
            Session::Connection(form) => {
                terminal
                    .draw(|frame| ui::draw(frame, ui::View::Connection(form), theme))
                    .map_err(|error| format!("no se pudo dibujar: {error}"))?;
            }
            Session::Main(state) => {
                terminal
                    .draw(|frame| ui::draw(frame, ui::View::Main(state), theme))
                    .map_err(|error| format!("no se pudo dibujar: {error}"))?;
            }
        }

        let timeout = Duration::from_millis(250);
        if !event::poll(timeout).map_err(|error| format!("no se pudo leer la terminal: {error}"))? {
            if let Session::Main(state) = &mut runtime.session {
                if state.refresh_due(Utc::now()) {
                    refresh(state, &runtime.settings, &runtime.tls);
                }
            }
            continue;
        }

        match event::read().map_err(|error| format!("no se pudo leer la terminal: {error}"))? {
            Event::Resize(width, height) => terminal
                .resize(ratatui::layout::Rect::new(0, 0, width, height))
                .map_err(|error| format!("no se pudo redimensionar: {error}"))?,
            Event::Key(key)
                if key.kind != KeyEventKind::Release && handle_key(&mut runtime, key)? =>
            {
                return Ok(());
            }
            _ => {}
        }
    }
}

/// Returns true when the user asked to leave.
fn handle_key(runtime: &mut Runtime, key: KeyEvent) -> Result<bool, String> {
    let profile_path = runtime.profile_path.clone();
    match &mut runtime.session {
        Session::Connection(form) => match form.handle_key(key) {
            ConnectionEvent::Quit => Ok(true),
            ConnectionEvent::Probe => {
                form.url = profile::normalize_url(&form.url);
                if form.url.is_empty() || form.token.is_empty() {
                    form.status = Some(ProbeStatus::Error(
                        "Escribe la URL y el token para probar.".to_string(),
                    ));
                    return Ok(false);
                }
                if form.save {
                    if let Err(error) = save_profile(profile_path.as_deref(), form) {
                        form.status = Some(ProbeStatus::Error(error));
                        return Ok(false);
                    }
                }
                runtime.settings.url = form.url.clone();
                runtime.settings.token = form.token.clone();
                match probe(&runtime.settings, &runtime.tls) {
                    Ok(overview) => {
                        form.apply_probe(Ok(overview.clone()));
                        runtime.session = Session::Main(Box::new(state_from_overview(
                            &runtime.settings,
                            &overview,
                        )));
                    }
                    Err(error) => {
                        form.apply_probe(Err(error));
                    }
                }
                Ok(false)
            }
            ConnectionEvent::None => Ok(false),
        },
        Session::Main(state) => {
            let action = app::key_to_action(key, state.mode());
            let effect = state.apply(action, Utc::now());
            if effect.refresh {
                refresh(state, &runtime.settings, &runtime.tls);
            }
            Ok(effect.quit)
        }
    }
}

fn save_profile(path: Option<&std::path::Path>, form: &ConnectionForm) -> Result<(), String> {
    let Some(path) = path else {
        return Err("No se encontró la carpeta de configuración del usuario.".to_string());
    };
    profile::save_profile(path, &form.profile())
}

fn init_terminal() -> Result<Tui, String> {
    install_panic_hook();
    enable_raw_mode().map_err(|error| format!("no se pudo activar el modo terminal: {error}"))?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)
        .map_err(|error| format!("no se pudo entrar en pantalla alternativa: {error}"))?;
    let backend = CrosstermBackend::new(stdout);
    Terminal::new(backend).map_err(|error| format!("no se pudo iniciar la terminal: {error}"))
}

fn restore_terminal(terminal: &mut Tui) {
    let _ = disable_raw_mode();
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();
}

fn install_panic_hook() {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let mut stdout = io::stdout();
        let _ = execute!(
            stdout,
            LeaveAlternateScreen,
            ratatui::crossterm::cursor::Show
        );
        previous(info);
    }));
}
