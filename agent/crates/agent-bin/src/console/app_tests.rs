use super::*;
use crate::i18n::{self, Lang};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn es() -> i18n::TestLang {
    i18n::use_lang(Lang::Es)
}

const CONF: &str = "INSTANCE_ID=prod-1\nSOURCE=sqlserver\nSQL_PORT=1433\nSQL_USER=sa\nSQL_PASSWORD_ENC=v1:AAAA\nAUDIT_PATH=/old/*.sqlaudit\n";

fn app(privileged: bool) -> App {
    App::new(privileged)
}

fn press(app: &mut App, code: KeyCode) -> Vec<Effect> {
    app.update(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)))
}

fn typ(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

fn msg(app: &mut App, m: Msg) -> Vec<Effect> {
    app.update(Event::Msg(m))
}

fn goto(app: &mut App, screen: Screen) {
    while app.screen != screen {
        press(app, KeyCode::Tab);
    }
}

fn loaded_config(app: &mut App) {
    msg(app, Msg::ConfigText(Ok(CONF.to_string())));
    goto(app, Screen::Configuracion);
}

fn select(app: &mut App, key: &str) {
    app.cfg.selected = app.cfg.fields.iter().position(|f| f.key == key).unwrap();
}

fn value(app: &App, key: &str) -> String {
    app.cfg
        .fields
        .iter()
        .find(|f| f.key == key)
        .unwrap()
        .value
        .clone()
}

fn installed_info(installed: bool) -> StatusInfo {
    StatusInfo {
        service: "SqlAuditAgent$prod-1".into(),
        installed,
        running: installed,
        state: if installed { "active" } else { "not installed" }.into(),
        heartbeat: None,
        version: "0.1.0".into(),
        health: vec![],
    }
}

fn mentions_privileges(notice: &Option<String>) -> bool {
    let n = notice.clone().unwrap_or_default();
    n.contains("administrador") || n.contains("root")
}

#[test]
fn tab_and_backtab_cycle_through_every_screen() {
    let _lang = es();
    let mut a = app(false);
    let mut seen = vec![a.screen];
    for _ in 0..6 {
        press(&mut a, KeyCode::Tab);
        seen.push(a.screen);
    }
    assert_eq!(seen.first(), seen.last());
    assert_eq!(seen[..6], Screen::ALL);
    press(&mut a, KeyCode::BackTab);
    assert_eq!(a.screen, Screen::Logs);
}

#[test]
fn startup_and_screen_changes_request_the_data_they_show() {
    let _lang = es();
    let mut a = app(false);
    assert_eq!(a.init(), vec![Effect::LoadStatus, Effect::LoadConfig]);
    assert_eq!(press(&mut a, KeyCode::BackTab), vec![Effect::LoadLogs]);
    assert_eq!(press(&mut a, KeyCode::Tab), vec![Effect::LoadStatus]);
}

#[test]
fn q_quits_but_is_text_while_editing() {
    let _lang = es();
    let mut a = app(true);
    loaded_config(&mut a);
    select(&mut a, "SQL_USER");
    press(&mut a, KeyCode::Enter);
    typ(&mut a, "q");
    assert!(!a.quit);
    press(&mut a, KeyCode::Esc);
    press(&mut a, KeyCode::Char('q'));
    assert!(a.quit);
}

#[test]
fn config_fields_show_file_values_and_never_the_password() {
    let _lang = es();
    let mut a = app(true);
    loaded_config(&mut a);
    assert_eq!(value(&a, "SQL_PORT"), "1433");
    assert_eq!(value(&a, "SQL_USER"), "sa");
    assert_eq!(value(&a, "SQL_PASSWORD"), "");
    assert!(a.cfg.has_password);
    assert!(!a.cfg.dirty());
    let shown: Vec<String> = a.cfg.fields.iter().map(|f| f.shown(&a.cfg)).collect();
    assert!(shown.iter().all(|s| !s.contains("AAAA")));
}

#[test]
fn an_invalid_value_stays_in_the_editor_with_an_error_and_changes_nothing() {
    let _lang = es();
    let mut a = app(true);
    loaded_config(&mut a);
    select(&mut a, "SQL_PORT");
    press(&mut a, KeyCode::Enter);
    for _ in 0..4 {
        press(&mut a, KeyCode::Backspace);
    }
    typ(&mut a, "70000");
    assert!(press(&mut a, KeyCode::Enter).is_empty());
    assert!(a.cfg.error.is_some());
    assert!(a.cfg.edit.is_some());
    assert_eq!(value(&a, "SQL_PORT"), "1433");
    press(&mut a, KeyCode::Esc);
    assert!(a.cfg.edit.is_none());
    assert_eq!(value(&a, "SQL_PORT"), "1433");
    assert!(!a.cfg.dirty());
}

#[test]
fn a_valid_value_is_kept_and_marks_the_form_dirty() {
    let _lang = es();
    let mut a = app(true);
    loaded_config(&mut a);
    select(&mut a, "SQL_PORT");
    press(&mut a, KeyCode::Enter);
    for _ in 0..4 {
        press(&mut a, KeyCode::Backspace);
    }
    typ(&mut a, "1500");
    assert!(press(&mut a, KeyCode::Enter).is_empty());
    assert_eq!(value(&a, "SQL_PORT"), "1500");
    assert!(a.cfg.dirty() && a.cfg.edit.is_none() && a.cfg.error.is_none());
}

#[test]
fn choice_fields_cycle_their_options_and_instance_id_is_read_only() {
    let _lang = es();
    let mut a = app(true);
    loaded_config(&mut a);
    select(&mut a, "SOURCE");
    press(&mut a, KeyCode::Enter);
    assert_eq!(value(&a, "SOURCE"), "mock");
    assert!(a.cfg.edit.is_none());
    select(&mut a, "INSTANCE_ID");
    a.notice = None;
    press(&mut a, KeyCode::Enter);
    assert!(a.cfg.edit.is_none());
    assert_eq!(value(&a, "INSTANCE_ID"), "prod-1");
    assert!(a.notice.is_some());
}

#[test]
fn saving_needs_privileges_and_sends_only_the_changed_fields() {
    let _lang = es();
    for privileged in [false, true] {
        let mut a = app(privileged);
        loaded_config(&mut a);
        select(&mut a, "SQL_USER");
        press(&mut a, KeyCode::Enter);
        typ(&mut a, "2");
        press(&mut a, KeyCode::Enter);
        let effects = press(&mut a, KeyCode::Char('s'));
        if privileged {
            assert_eq!(
                effects,
                vec![Effect::SaveConfig {
                    edits: vec![("SQL_USER".into(), "sa2".into())],
                    password: None
                }]
            );
        } else {
            assert!(effects.is_empty());
            assert!(mentions_privileges(&a.notice), "{:?}", a.notice);
            assert!(a.cfg.dirty());
        }
    }
}

#[test]
fn the_password_is_typed_hidden_and_sent_for_encryption() {
    let _lang = es();
    let mut a = app(true);
    loaded_config(&mut a);
    select(&mut a, "SQL_PASSWORD");
    press(&mut a, KeyCode::Enter);
    typ(&mut a, "hunter2");
    assert_eq!(a.cfg.edit.as_ref().unwrap().shown(true), "*******");
    press(&mut a, KeyCode::Enter);
    let shown: Vec<String> = a.cfg.fields.iter().map(|f| f.shown(&a.cfg)).collect();
    assert!(shown.iter().all(|s| !s.contains("hunter2")));
    let effects = press(&mut a, KeyCode::Char('s'));
    assert_eq!(
        effects,
        vec![Effect::SaveConfig {
            edits: vec![],
            password: Some("hunter2".into())
        }]
    );
}

#[test]
fn save_results_reload_the_file_or_keep_the_edits() {
    let _lang = es();
    let mut a = app(true);
    loaded_config(&mut a);
    select(&mut a, "SQL_USER");
    press(&mut a, KeyCode::Enter);
    typ(&mut a, "x");
    press(&mut a, KeyCode::Enter);
    assert_eq!(
        msg(&mut a, Msg::Saved(Ok(Some("incomplete".into())))),
        vec![Effect::LoadConfig]
    );
    assert!(a.notice.clone().unwrap().contains("incomplete"));
    assert!(msg(&mut a, Msg::ConfigText(Ok(CONF.into()))).is_empty());
    assert!(!a.cfg.dirty());
    select(&mut a, "SQL_USER");
    press(&mut a, KeyCode::Enter);
    typ(&mut a, "y");
    press(&mut a, KeyCode::Enter);
    assert!(msg(&mut a, Msg::Saved(Err("denied".into()))).is_empty());
    assert!(a.cfg.dirty());
    assert!(a.notice.clone().unwrap().contains("denied"));
}

#[test]
fn connection_check_runs_once_and_collects_its_output() {
    let _lang = es();
    let mut a = app(false);
    goto(&mut a, Screen::Conexion);
    assert_eq!(press(&mut a, KeyCode::Enter), vec![Effect::RunCheck]);
    assert!(press(&mut a, KeyCode::Enter).is_empty());
    msg(&mut a, Msg::CheckLine("[OK]   SQL Server".into()));
    assert_eq!(a.check.result, None);
    msg(&mut a, Msg::CheckDone(false));
    assert_eq!(a.check.lines, vec!["[OK]   SQL Server".to_string()]);
    assert_eq!(a.check.result, Some(false));
    assert_eq!(press(&mut a, KeyCode::Enter), vec![Effect::RunCheck]);
    assert!(a.check.lines.is_empty());
}

fn entries() -> Vec<PathEntry> {
    let e = |n: &str, p: &str, enabled, file| PathEntry {
        audit_name: n.into(),
        path: p.into(),
        enabled,
        file_audit: file,
    };
    vec![
        e("A", "/a/*.sqlaudit", true, true),
        e("B", "/b/*.sqlaudit", true, true),
        e("OFF", "/c/*.sqlaudit", false, true),
        e("APP", "", true, false),
    ]
}

#[test]
fn discovery_preselects_enabled_file_audits_and_writes_the_chosen_paths() {
    let _lang = es();
    let mut a = app(true);
    goto(&mut a, Screen::Rutas);
    assert_eq!(press(&mut a, KeyCode::Char('d')), vec![Effect::Discover]);
    msg(&mut a, Msg::Discovered(Ok(entries())));
    assert_eq!(
        a.paths.selected_paths(),
        vec!["/a/*.sqlaudit", "/b/*.sqlaudit"]
    );
    press(&mut a, KeyCode::Char(' ')); // deselect A
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Char(' ')); // select OFF
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Char(' ')); // non-file audit: not selectable
    assert_eq!(
        a.paths.selected_paths(),
        vec!["/b/*.sqlaudit", "/c/*.sqlaudit"]
    );
    assert_eq!(
        press(&mut a, KeyCode::Char('g')),
        vec![Effect::SaveConfig {
            edits: vec![("AUDIT_PATH".into(), "/b/*.sqlaudit;/c/*.sqlaudit".into())],
            password: None
        }]
    );
}

#[test]
fn writing_audit_paths_needs_a_selection_and_privileges() {
    let _lang = es();
    let mut a = app(true);
    goto(&mut a, Screen::Rutas);
    msg(&mut a, Msg::Discovered(Ok(entries())));
    press(&mut a, KeyCode::Char(' '));
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Char(' '));
    assert!(a.paths.selected_paths().is_empty());
    assert!(press(&mut a, KeyCode::Char('g')).is_empty());
    assert!(a.notice.is_some());

    let mut b = app(false);
    goto(&mut b, Screen::Rutas);
    msg(&mut b, Msg::Discovered(Ok(entries())));
    assert!(press(&mut b, KeyCode::Char('g')).is_empty());
    assert!(mentions_privileges(&b.notice), "{:?}", b.notice);
}

#[test]
fn discovery_errors_are_shown_not_selected() {
    let _lang = es();
    let mut a = app(true);
    goto(&mut a, Screen::Rutas);
    press(&mut a, KeyCode::Char('d'));
    msg(&mut a, Msg::Discovered(Err("login failed".into())));
    assert!(a.paths.entries.is_empty());
    assert_eq!(a.paths.error.as_deref(), Some("login failed"));
    assert!(!a.paths.running);
}

fn service_app(installed: bool, privileged: bool) -> App {
    let mut a = app(privileged);
    msg(&mut a, Msg::Status(Ok(installed_info(installed))));
    goto(&mut a, Screen::Servicio);
    a
}

#[test]
fn install_needs_a_confirmation_before_anything_runs() {
    let _lang = es();
    let mut a = service_app(false, true);
    assert!(press(&mut a, KeyCode::Enter).is_empty());
    assert!(a.service.confirm.is_some());
    // Esc cancels; Enter on the default (No) cancels too.
    assert!(press(&mut a, KeyCode::Esc).is_empty());
    assert!(a.service.confirm.is_none());
    press(&mut a, KeyCode::Enter);
    assert!(press(&mut a, KeyCode::Enter).is_empty());
    assert!(a.service.confirm.is_none());
    // Choosing Sí confirms.
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Left);
    assert_eq!(
        press(&mut a, KeyCode::Enter),
        vec![Effect::RunAction(Action::Install)]
    );
    assert!(a.service.running && a.service.confirm.is_none());
    assert!(press(&mut a, KeyCode::Enter).is_empty());
}

#[test]
fn uninstall_variants_confirm_with_the_s_shortcut() {
    let _lang = es();
    let mut a = service_app(true, true);
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Enter);
    assert_eq!(
        press(&mut a, KeyCode::Char('s')),
        vec![Effect::RunAction(Action::Uninstall { keep_data: false })]
    );
    msg(&mut a, Msg::ActionLine("Stopped".into()));
    msg(&mut a, Msg::ActionDone(true));
    assert_eq!(a.service.lines, vec!["Stopped".to_string()]);
    assert_eq!(a.service.result, Some(true));
    assert!(!a.service.running);
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Enter);
    assert_eq!(
        press(&mut a, KeyCode::Char('s')),
        vec![Effect::RunAction(Action::Uninstall { keep_data: true })]
    );
}

#[test]
fn write_actions_explain_missing_privileges_and_update_needs_an_install() {
    let _lang = es();
    let mut a = service_app(false, false);
    assert!(press(&mut a, KeyCode::Enter).is_empty());
    assert!(a.service.confirm.is_none());
    assert!(mentions_privileges(&a.notice), "{:?}", a.notice);

    let mut b = service_app(false, true);
    press(&mut b, KeyCode::Down); // Actualizar
    assert!(press(&mut b, KeyCode::Enter).is_empty());
    assert!(b.service.confirm.is_none());
    assert!(b.notice.clone().unwrap().contains("instalad"));
}

#[test]
fn log_filter_is_typed_applied_and_cleared() {
    let _lang = es();
    let mut a = app(false);
    goto(&mut a, Screen::Logs);
    msg(
        &mut a,
        Msg::Logs(Ok("INFO start\nWARN disk\ninfo again\n".into())),
    );
    assert_eq!(a.logs.visible().len(), 3);
    press(&mut a, KeyCode::Char('/'));
    typ(&mut a, "info");
    assert_eq!(a.logs.visible(), vec!["INFO start", "info again"]);
    press(&mut a, KeyCode::Enter);
    assert!(!a.logs.filtering);
    assert_eq!(a.logs.visible().len(), 2);
    press(&mut a, KeyCode::Char('/'));
    press(&mut a, KeyCode::Esc);
    assert!(a.logs.filter.is_empty());
    assert_eq!(a.logs.visible().len(), 3);
    assert_eq!(press(&mut a, KeyCode::Char('r')), vec![Effect::LoadLogs]);
}

#[test]
fn load_errors_are_kept_for_display() {
    let _lang = es();
    let mut a = app(false);
    msg(&mut a, Msg::Status(Err("no instance".into())));
    assert_eq!(
        a.status.as_ref().unwrap().as_ref().unwrap_err(),
        "no instance"
    );
    msg(&mut a, Msg::ConfigText(Err("missing file".into())));
    assert_eq!(a.cfg.load_error.as_deref(), Some("missing file"));
    assert!(a.cfg.fields.is_empty());
}

#[test]
fn language_row_switches_live_and_saves_only_the_language() {
    let _lang = es();
    let mut a = app(true);
    loaded_config(&mut a);
    assert_eq!(value(&a, "LANGUAGE"), "es");
    assert_eq!(i18n::current(), Lang::Es);
    select(&mut a, "LANGUAGE");
    assert!(press(&mut a, KeyCode::Enter).is_empty());
    assert_eq!(value(&a, "LANGUAGE"), "en");
    assert_eq!(i18n::current(), Lang::En);
    assert!(a.cfg.dirty());
    assert_eq!(
        press(&mut a, KeyCode::Char('s')),
        vec![Effect::SaveConfig {
            edits: vec![("LANGUAGE".into(), "en".into())],
            password: None
        }]
    );
    assert_eq!(msg(&mut a, Msg::Saved(Ok(None))), vec![Effect::LoadConfig]);
    msg(&mut a, Msg::ConfigText(Ok(CONF.into())));
    assert_eq!(i18n::current(), Lang::En);
    assert_eq!(value(&a, "LANGUAGE"), "en");
    assert!(!a.cfg.dirty());
    select(&mut a, "LANGUAGE");
    press(&mut a, KeyCode::Enter);
    assert_eq!(value(&a, "LANGUAGE"), "es");
    assert_eq!(i18n::current(), Lang::Es);
}

#[test]
fn english_notices_and_validation_errors_are_complete() {
    let _lang = i18n::use_lang(Lang::En);
    let mut a = app(false);
    loaded_config(&mut a);
    select(&mut a, "SQL_PORT");
    press(&mut a, KeyCode::Enter);
    for _ in 0..4 {
        press(&mut a, KeyCode::Backspace);
    }
    typ(&mut a, "70000");
    press(&mut a, KeyCode::Enter);
    assert!(
        a.cfg
            .error
            .as_deref()
            .is_some_and(|e| e.starts_with("Invalid value:")),
        "{:?}",
        a.cfg.error
    );
    press(&mut a, KeyCode::Esc);
    select(&mut a, "INSTANCE_ID");
    press(&mut a, KeyCode::Enter);
    assert!(a
        .notice
        .as_deref()
        .is_some_and(|n| n.contains("cannot be changed")));
    a.notice = None;
    assert!(press(&mut a, KeyCode::Char('s')).is_empty());
    assert_eq!(a.notice.as_deref(), Some("There are no changes to save."));

    let mut b = app(false);
    goto(&mut b, Screen::Servicio);
    press(&mut b, KeyCode::Enter);
    assert!(b
        .notice
        .as_deref()
        .is_some_and(|n| n.starts_with("Administrator/root privileges")));
    msg(&mut b, Msg::Saved(Err("denied".into())));
    assert!(
        b.notice
            .as_deref()
            .is_some_and(|n| n.starts_with("Could not save: denied")),
        "{:?}",
        b.notice
    );
}
