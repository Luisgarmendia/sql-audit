//! `sqlaudit-tui`: keyboard-only terminal console for the SQL Audit control
//! plane. Pure state lives in `app`, `connection`, `profile` and `screens`,
//! rendering in `ui`; this file only does terminal and network I/O.

mod app;
mod automation;
mod client;
mod connection;
mod open;
mod profile;
mod screens;
mod ui;

use std::io::{self, Stdout, Write};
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

use app::{MainState, MainTask, NavCounts, Screen};
use connection::{ConnectionEvent, ConnectionForm, ProbeStatus};
use screens::audit::Osc52Support;
use sql_audit_desktop::api::{self, Overview, TlsConfig};
use sql_audit_desktop::relaunch_after_update;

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
    start: StartOptions,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("sqlaudit-tui: {error}");
        std::process::exit(1);
    }
}

/// Start options `--view` and `--incident`.
struct StartOptions {
    view: Option<Screen>,
    incident: Option<String>,
}

fn start_options(cli: &profile::Cli) -> Result<StartOptions, String> {
    let view = match cli.view.as_deref() {
        Some(value) => Some(Screen::from_name(value).ok_or_else(|| {
            format!("vista desconocida: {value} (usa panel, audit, alarms o agents)")
        })?),
        None => None,
    };
    Ok(StartOptions {
        view,
        incident: cli.incident.clone(),
    })
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(helper) = relaunch_after_update::parse_helper_args(&args)? {
        return relaunch_after_update::run_helper(&helper);
    }
    let cli = profile::parse_args(&args)?;
    if cli.help {
        print!("{}", automation::USAGE);
        return Ok(());
    }
    if cli.version {
        println!("{}", automation::version_line());
        return Ok(());
    }
    let start = start_options(&cli)?;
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
    if cli.print_config {
        print!("{}", automation::config_lines(&settings));
    }
    if cli.check_config {
        let (line, code) = automation::check_config(|| probe(&settings, &tls));
        println!("{line}");
        if code != 0 {
            std::process::exit(code);
        }
    }
    if cli.print_config || cli.check_config {
        return Ok(());
    }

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

    let mut runtime = Runtime {
        session,
        settings,
        profile_path,
        tls,
        start,
    };
    let theme = ui::UiTheme::from_no_color(std::env::var("NO_COLOR").ok().as_deref());
    if let Session::Main(state) = &mut runtime.session {
        state.screens.audit.osc52 = osc52_support();
        let tasks = state.apply_start(runtime.start.view, runtime.start.incident.as_deref());
        run_tasks(None, theme, state, &runtime.settings, &runtime.tls, tasks)?;
    }

    let mut terminal = init_terminal()?;
    let result = event_loop(&mut terminal, theme, runtime);
    restore_terminal(&mut terminal);
    result
}

fn osc52_support() -> Osc52Support {
    let term = std::env::var("TERM").ok();
    let tmux = std::env::var_os("TMUX").is_some();
    let screen = term
        .as_deref()
        .map(|term| term.starts_with("screen"))
        .unwrap_or(false);
    Osc52Support::from_env(term.as_deref(), tmux, screen)
}

fn state_from_overview(settings: &profile::Settings, overview: &Overview) -> MainState {
    let connection = format!(
        "conectado a {} · {}",
        settings.url,
        api::control_plane_version_line(overview.version.as_deref())
    );
    let mut state = MainState::new(connection, NavCounts::from_overview(overview));
    state.screens.audit.console_url = screens::audit::console_base(&settings.url);
    state.mark_refreshed(Utc::now());
    state
}

fn probe(runtime_settings: &profile::Settings, tls: &TlsConfig) -> Result<Overview, String> {
    client::probe_overview(&runtime_settings.url, &runtime_settings.token, tls)
}

fn draw_main(terminal: &mut Tui, theme: ui::UiTheme, state: &MainState) -> Result<(), String> {
    terminal
        .draw(|frame| ui::draw(frame, ui::View::Main(state), theme))
        .map(|_| ())
        .map_err(|error| format!("no se pudo dibujar: {error}"))
}

fn draw_connection(
    terminal: &mut Tui,
    theme: ui::UiTheme,
    form: &ConnectionForm,
) -> Result<(), String> {
    terminal
        .draw(|frame| ui::draw(frame, ui::View::Connection(form), theme))
        .map(|_| ())
        .map_err(|error| format!("no se pudo dibujar: {error}"))
}

/// Runs the network and clipboard tasks queued by the pure state. With a
/// terminal, the loading state is drawn before each synchronous request so a
/// slow server is visible.
fn run_tasks(
    mut terminal: Option<&mut Tui>,
    theme: ui::UiTheme,
    state: &mut MainState,
    settings: &profile::Settings,
    tls: &TlsConfig,
    tasks: Vec<MainTask>,
) -> Result<(), String> {
    for task in tasks {
        match task {
            MainTask::Load(request) => {
                state.begin_load(&request);
                if let Some(terminal) = terminal.as_deref_mut() {
                    draw_main(terminal, theme, state)?;
                }
                let data = client::load(&settings.url, &settings.token, tls, &request);
                state.apply_data(data, Utc::now());
            }
            MainTask::CopyOsc52(sequence) => {
                let mut stdout = io::stdout();
                let _ = stdout.write_all(sequence.as_bytes());
                let _ = stdout.flush();
            }
            MainTask::ShowUrl(url) => {
                if let Err(reason) = open::open_in_browser(&url) {
                    state.browser_failed(&url, &reason);
                }
            }
        }
    }
    Ok(())
}

fn event_loop(terminal: &mut Tui, theme: ui::UiTheme, mut runtime: Runtime) -> Result<(), String> {
    loop {
        match &runtime.session {
            Session::Connection(form) => draw_connection(terminal, theme, form)?,
            Session::Main(state) => draw_main(terminal, theme, state)?,
        }

        let timeout = Duration::from_millis(250);
        if !event::poll(timeout).map_err(|error| format!("no se pudo leer la terminal: {error}"))? {
            let now = Utc::now();
            let due = match &runtime.session {
                Session::Main(state) => state.refresh_due(now) && state.mode() == app::Mode::Normal,
                Session::Connection(_) => false,
            };
            if due {
                if let Session::Main(state) = &mut runtime.session {
                    let effect = state.apply(app::Action::Refresh, now);
                    run_tasks(
                        Some(&mut *terminal),
                        theme,
                        state,
                        &runtime.settings,
                        &runtime.tls,
                        effect.tasks,
                    )?;
                }
            }
            continue;
        }

        match event::read().map_err(|error| format!("no se pudo leer la terminal: {error}"))? {
            Event::Resize(width, height) => terminal
                .resize(ratatui::layout::Rect::new(0, 0, width, height))
                .map_err(|error| format!("no se pudo redimensionar: {error}"))?,
            Event::Key(key)
                if key.kind != KeyEventKind::Release
                    && handle_key(terminal, theme, &mut runtime, key)? =>
            {
                return Ok(());
            }
            _ => {}
        }
    }
}

/// Returns true when the user asked to leave.
fn handle_key(
    terminal: &mut Tui,
    theme: ui::UiTheme,
    runtime: &mut Runtime,
    key: KeyEvent,
) -> Result<bool, String> {
    let profile_path = runtime.profile_path.clone();
    let start_view = runtime.start.view;
    let start_incident = runtime.start.incident.clone();
    let mut tasks = Vec::new();
    let mut quit = false;
    match &mut runtime.session {
        Session::Connection(form) => match form.handle_key(key) {
            ConnectionEvent::Quit => quit = true,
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
                form.status = Some(ProbeStatus::Loading);
                draw_connection(terminal, theme, form)?;
                match probe(&runtime.settings, &runtime.tls) {
                    Ok(overview) => {
                        form.apply_probe(Ok(overview.clone()));
                        let mut state = state_from_overview(&runtime.settings, &overview);
                        state.screens.audit.osc52 = osc52_support();
                        tasks = state.apply_start(start_view, start_incident.as_deref());
                        runtime.session = Session::Main(Box::new(state));
                    }
                    Err(error) => {
                        form.apply_probe(Err(error));
                    }
                }
            }
            ConnectionEvent::None => {}
        },
        Session::Main(state) => {
            let action = app::key_to_action(key, state.mode());
            let effect = state.apply(action, Utc::now());
            tasks = effect.tasks;
            quit = effect.quit;
        }
    }
    if let Session::Main(state) = &mut runtime.session {
        run_tasks(
            Some(terminal),
            theme,
            state,
            &runtime.settings,
            &runtime.tls,
            tasks,
        )?;
    }
    Ok(quit)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn relaunch_flag_is_handled_before_profile_cli_parsing() {
        let args = v(&[
            "sqlaudit-tui.exe",
            relaunch_after_update::RELAUNCH_FLAG,
            "4321",
            "C:\\Program Files\\SQL Audit Platform\\platform\\sql-audit-desktop.exe",
            "1700000000000",
        ]);
        let helper = relaunch_after_update::parse_helper_args(&args)
            .unwrap()
            .expect("helper args");
        assert_eq!(helper.old_pid, 4321);
        assert_eq!(helper.started_unix_ms, 1_700_000_000_000);
        // The normal CLI parser does not know the private flag.
        assert!(profile::parse_args(&args).is_err());
    }

    #[test]
    fn normal_tui_flags_are_never_treated_as_helper_mode() {
        for args in [
            v(&["sqlaudit-tui.exe", "--help"]),
            v(&["sqlaudit-tui.exe", "--version"]),
            v(&["sqlaudit-tui.exe", "--url", "http://cp:8080"]),
            v(&["sqlaudit-tui.exe", "--check-config"]),
            v(&["sqlaudit-tui.exe", "--print-config"]),
        ] {
            assert_eq!(
                relaunch_after_update::parse_helper_args(&args).unwrap(),
                None,
                "{args:?}"
            );
            assert!(profile::parse_args(&args).is_ok(), "{args:?}");
        }
    }

    #[test]
    fn invalid_helper_args_fail_instead_of_falling_back_to_cli() {
        let args = v(&[
            "sqlaudit-tui.exe",
            relaunch_after_update::RELAUNCH_FLAG,
            "not-a-pid",
            "C:\\desktop.exe",
            "1000",
        ]);
        assert!(relaunch_after_update::parse_helper_args(&args).is_err());
        assert!(profile::parse_args(&args).is_err());
    }
}
