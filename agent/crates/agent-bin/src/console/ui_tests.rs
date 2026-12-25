use super::*;
use crate::console::app::{Event, HealthLine, Msg, PathEntry, StatusInfo};
use crate::i18n::{self, Lang};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::style::Color;
use ratatui::Terminal;

fn es() -> i18n::TestLang {
    i18n::use_lang(Lang::Es)
}

const CONF: &str = "INSTANCE_ID=prod-1\nSOURCE=sqlserver\nSQL_PORT=1433\nSQL_USER=sa\nSQL_PASSWORD_ENC=v1:AAAA\nAUDIT_PATH=/old/*.sqlaudit\n";

fn draw(app: &App, theme: Theme) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    terminal.draw(|f| render(f, app, theme)).unwrap();
    terminal
}

fn rows(terminal: &Terminal<TestBackend>) -> Vec<String> {
    let buf = terminal.backend().buffer();
    (0..buf.area.height)
        .map(|y| {
            (0..buf.area.width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
        })
        .collect()
}

fn screen_text(app: &App) -> Vec<String> {
    rows(&draw(app, Theme { color: true }))
}

fn press(app: &mut App, code: KeyCode) {
    app.update(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
}

fn goto(app: &mut App, screen: Screen) {
    while app.screen != screen {
        press(app, KeyCode::Tab);
    }
}

fn status() -> StatusInfo {
    StatusInfo {
        service: "SqlAuditAgent$prod-1".into(),
        installed: true,
        running: true,
        state: "active".into(),
        heartbeat: Some("connected to controld".into()),
        version: "0.1.0".into(),
        health: vec![
            HealthLine {
                level: Level::Ok,
                text: "agent.conf válido".into(),
            },
            HealthLine {
                level: Level::Fail,
                text: "falta ca.crt".into(),
            },
        ],
    }
}

fn contains(lines: &[String], needle: &str) -> bool {
    lines.iter().any(|l| l.contains(needle))
}

#[test]
fn every_screen_fits_80x24_with_the_menu_and_the_help_bar() {
    let _lang = es();
    let mut app = App::new(false);
    app.update(Event::Msg(Msg::Status(Ok(status()))));
    app.update(Event::Msg(Msg::ConfigText(Ok(CONF.into()))));
    for screen in Screen::ALL {
        goto(&mut app, screen);
        let lines = screen_text(&app);
        assert_eq!(lines.len(), 24);
        assert!(lines.iter().all(|l| l.chars().count() == 80));
        for s in Screen::ALL {
            assert!(contains(&lines, s.title()), "{:?} menu entry", s);
        }
        let last = lines.last().unwrap();
        assert!(last.contains("Tab") && last.contains("q salir"), "{last:?}");
    }
}

#[test]
fn estado_shows_service_version_heartbeat_and_health() {
    let _lang = es();
    let mut app = App::new(false);
    app.update(Event::Msg(Msg::Status(Ok(status()))));
    let lines = screen_text(&app);
    for needle in [
        "SqlAuditAgent$prod-1",
        "active",
        "0.1.0",
        "connected to controld",
        "solo lectura",
        "[OK]",
        "agent.conf válido",
        "[FALLO]",
        "falta ca.crt",
    ] {
        assert!(contains(&lines, needle), "{needle}\n{}", lines.join("\n"));
    }
}

#[test]
fn estado_shows_a_load_error() {
    let _lang = es();
    let mut app = App::new(true);
    app.update(Event::Msg(Msg::Status(Err("sin instancia".into()))));
    assert!(contains(&screen_text(&app), "sin instancia"));
}

#[test]
fn configuracion_masks_the_password_and_hides_typed_characters() {
    let _lang = es();
    let mut app = App::new(true);
    app.update(Event::Msg(Msg::ConfigText(Ok(CONF.into()))));
    goto(&mut app, Screen::Configuracion);
    let lines = screen_text(&app);
    assert!(contains(&lines, "sqlserver") && contains(&lines, "1433"));
    assert!(contains(&lines, "******** (cifrada)"));
    assert!(!contains(&lines, "AAAA"));
    // Type a new password: only asterisks reach the screen.
    app.cfg.selected = app
        .cfg
        .fields
        .iter()
        .position(|f| f.key == "SQL_PASSWORD")
        .unwrap();
    press(&mut app, KeyCode::Enter);
    for c in "hunter2".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    let lines = screen_text(&app);
    assert!(contains(&lines, "*******_"));
    assert!(!contains(&lines, "hunter2"));
}

#[test]
fn configuracion_shows_validation_errors_and_the_dirty_mark() {
    let _lang = es();
    let mut app = App::new(true);
    app.update(Event::Msg(Msg::ConfigText(Ok(CONF.into()))));
    goto(&mut app, Screen::Configuracion);
    app.cfg.selected = app
        .cfg
        .fields
        .iter()
        .position(|f| f.key == "SQL_PORT")
        .unwrap();
    press(&mut app, KeyCode::Enter);
    for _ in 0..4 {
        press(&mut app, KeyCode::Backspace);
    }
    for c in "99999".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    press(&mut app, KeyCode::Enter);
    let lines = screen_text(&app);
    assert!(contains(&lines, "Valor no válido"), "{}", lines.join("\n"));
    assert!(contains(&lines, "Enter aceptar"));
    press(&mut app, KeyCode::Esc);
    app.cfg.fields[0].value = "https://x".into();
    assert!(contains(&screen_text(&app), "Configuración *"));
}

#[test]
fn the_selected_field_stays_visible_when_the_form_scrolls() {
    let _lang = es();
    let mut app = App::new(true);
    app.update(Event::Msg(Msg::ConfigText(Ok(CONF.into()))));
    goto(&mut app, Screen::Configuracion);
    app.cfg.selected = app.cfg.fields.len() - 1;
    assert!(contains(&screen_text(&app), "Buffer máximo"));
}

#[test]
fn conexion_shows_output_and_result() {
    let _lang = es();
    let mut app = App::new(false);
    goto(&mut app, Screen::Conexion);
    assert!(contains(&screen_text(&app), "Enter para ejecutar"));
    press(&mut app, KeyCode::Enter);
    app.update(Event::Msg(Msg::CheckLine(
        "[OK]   SQL Server db: connected".into(),
    )));
    app.update(Event::Msg(Msg::CheckLine(
        "[FAIL] controld: unreachable".into(),
    )));
    assert!(contains(&screen_text(&app), "Ejecutando"));
    app.update(Event::Msg(Msg::CheckDone(false)));
    let lines = screen_text(&app);
    assert!(contains(&lines, "[OK]   SQL Server db: connected"));
    assert!(contains(&lines, "[FAIL] controld: unreachable"));
    assert!(contains(&lines, "Resultado: FALLÓ"));
}

#[test]
fn rutas_lists_audits_with_their_selection() {
    let _lang = es();
    let mut app = App::new(true);
    goto(&mut app, Screen::Rutas);
    assert!(contains(&screen_text(&app), "Pulse d"));
    app.update(Event::Msg(Msg::Discovered(Ok(vec![
        PathEntry {
            audit_name: "A1".into(),
            path: "/var/opt/mssql/audit/*.sqlaudit".into(),
            enabled: true,
            file_audit: true,
        },
        PathEntry {
            audit_name: "APP".into(),
            path: String::new(),
            enabled: true,
            file_audit: false,
        },
    ]))));
    let lines = screen_text(&app);
    assert!(contains(&lines, "[x] A1 /var/opt/mssql/audit/*.sqlaudit"));
    assert!(contains(&lines, "APP (no es de archivo)"));
    press(&mut app, KeyCode::Char(' '));
    assert!(contains(&screen_text(&app), "[ ] A1"));
}

#[test]
fn servicio_lists_actions_and_draws_the_confirmation_dialog() {
    let _lang = es();
    let mut app = App::new(true);
    app.update(Event::Msg(Msg::Status(Ok(status()))));
    goto(&mut app, Screen::Servicio);
    let lines = screen_text(&app);
    assert!(contains(&lines, "Instalar el servicio"));
    assert!(contains(&lines, "Desinstalar (borra los datos)"));
    press(&mut app, KeyCode::Enter);
    let lines = screen_text(&app);
    assert!(contains(&lines, "Confirmar"));
    assert!(contains(&lines, "Ya hay un servicio instalado"));
    assert!(contains(&lines, "Sí") && contains(&lines, "No"));
    assert!(lines.last().unwrap().contains("n/Esc No"));
    press(&mut app, KeyCode::Esc);
    assert!(!contains(&screen_text(&app), "Confirmar"));
}

#[test]
fn servicio_shows_progress_output() {
    let _lang = es();
    let mut app = App::new(true);
    app.update(Event::Msg(Msg::Status(Ok(status()))));
    goto(&mut app, Screen::Servicio);
    app.service.running = true;
    app.update(Event::Msg(Msg::ActionLine(
        "Stopped the existing service".into(),
    )));
    let lines = screen_text(&app);
    assert!(contains(&lines, "Stopped the existing service"));
    assert!(contains(&lines, "Ejecutando"));
}

#[test]
fn logs_show_the_tail_the_filter_and_errors() {
    let _lang = es();
    let mut app = App::new(false);
    goto(&mut app, Screen::Logs);
    let text: String = (0..40)
        .map(|i| format!("{} line {i}\n", if i % 2 == 0 { "INFO" } else { "WARN" }))
        .collect();
    app.update(Event::Msg(Msg::Logs(Ok(text))));
    let lines = screen_text(&app);
    assert!(contains(&lines, "line 39") && !contains(&lines, "line 0\n"));
    assert!(!contains(&lines, "INFO line 0 "));
    press(&mut app, KeyCode::Char('/'));
    for c in "info".chars() {
        press(&mut app, KeyCode::Char(c));
    }
    let lines = screen_text(&app);
    assert!(contains(&lines, "Filtro: info_"));
    assert!(contains(&lines, "INFO line 38"));
    assert!(!contains(&lines, "WARN line 39"));
    press(&mut app, KeyCode::Enter);
    app.update(Event::Msg(Msg::Logs(
        Err("journalctl no disponible".into()),
    )));
    assert!(contains(&screen_text(&app), "journalctl no disponible"));
}

#[test]
fn the_notice_line_shows_why_an_action_was_refused() {
    let _lang = es();
    let mut app = App::new(false);
    goto(&mut app, Screen::Servicio);
    press(&mut app, KeyCode::Enter);
    let lines = screen_text(&app);
    assert!(contains(&lines, "Se requieren privilegios"));
    assert!(
        lines[22].contains("privilegios"),
        "notice sits above the help bar"
    );
}

fn colors(terminal: &Terminal<TestBackend>) -> bool {
    let buf = terminal.backend().buffer();
    buf.content()
        .iter()
        .any(|c| c.fg != Color::Reset || c.bg != Color::Reset)
}

#[test]
fn no_color_removes_every_color_but_keeps_the_text() {
    let _lang = es();
    let mut app = App::new(false);
    app.update(Event::Msg(Msg::Status(Ok(status()))));
    let plain = draw(&app, Theme::from_no_color(Some("1")));
    let colored = draw(&app, Theme::from_no_color(None));
    assert!(!colors(&plain));
    assert!(colors(&colored));
    assert_eq!(rows(&plain), rows(&colored));
    assert!(Theme::from_no_color(Some("")).color);
}

#[test]
fn english_rendering_covers_representative_screens_and_messages() {
    let _lang = i18n::use_lang(Lang::En);
    let mut app = App::new(true);
    app.update(Event::Msg(Msg::Status(Ok(StatusInfo {
        service: "SqlAuditAgent$prod-1".into(),
        installed: true,
        running: true,
        state: "active".into(),
        heartbeat: None,
        version: "0.1.0".into(),
        health: vec![HealthLine {
            level: Level::Ok,
            text: "agent.conf valid".into(),
        }],
    }))));
    app.update(Event::Msg(Msg::ConfigText(Ok(CONF.into()))));
    let lines = screen_text(&app);
    for needle in [
        "Status",
        "Service:",
        "Status:",
        "Version:",
        "Last heartbeat:",
        "none recorded",
        "Privileges:",
        "administrator/root",
        "Health (local checks)",
        "agent.conf valid",
        "Tab/←→ screen  q quit",
    ] {
        assert!(contains(&lines, needle), "{needle}\n{}", lines.join("\n"));
    }
    for screen in Screen::ALL {
        goto(&mut app, screen);
        let lines = screen_text(&app);
        assert!(lines.last().unwrap().contains("Tab/←→ screen  q quit"));
    }
    goto(&mut app, Screen::Configuracion);
    let lines = screen_text(&app);
    assert!(contains(&lines, "Configuration"));
    assert!(contains(&lines, "Language"));
    assert!(contains(&lines, "SQL password"));
    assert!(contains(&lines, "******** (encrypted)"));
    assert!(!contains(&lines, "Configuración"));

    goto(&mut app, Screen::Conexion);
    assert!(contains(&screen_text(&app), "Enter to run the check."));
    goto(&mut app, Screen::Rutas);
    assert!(contains(&screen_text(&app), "Press d"));
    goto(&mut app, Screen::Servicio);
    let lines = screen_text(&app);
    assert!(contains(&lines, "Install the service"));
    assert!(contains(&lines, "Uninstall (deletes data)"));
    press(&mut app, KeyCode::Enter);
    let lines = screen_text(&app);
    assert!(contains(&lines, "Confirm"));
    assert!(contains(&lines, "A service is already installed"));
    assert!(contains(&lines, "Yes") && contains(&lines, "No"));
    assert!(lines.last().unwrap().contains("n/Esc No"));
    press(&mut app, KeyCode::Esc);
    goto(&mut app, Screen::Logs);
    assert!(contains(&screen_text(&app), "Filter: (none; / to filter)"));
}

#[test]
fn toggling_the_language_row_switches_the_rendered_ui_live() {
    let _lang = es();
    let mut app = App::new(true);
    app.update(Event::Msg(Msg::ConfigText(Ok(CONF.into()))));
    goto(&mut app, Screen::Configuracion);
    let lines = screen_text(&app);
    assert!(contains(&lines, "Configuración"));
    assert!(contains(&lines, "Idioma"));
    app.cfg.selected = app
        .cfg
        .fields
        .iter()
        .position(|f| f.key == "LANGUAGE")
        .unwrap();
    press(&mut app, KeyCode::Enter);
    assert_eq!(i18n::current(), Lang::En);
    let lines = screen_text(&app);
    assert!(contains(&lines, "Configuration"), "{}", lines.join("\n"));
    assert!(contains(&lines, "Language"));
    assert!(!contains(&lines, "Idioma"));
    assert!(contains(&lines, "en"));
}
