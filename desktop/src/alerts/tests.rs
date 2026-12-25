use super::*;
use serde_json::json;

fn template(value: Value) -> AlarmTemplate {
    serde_json::from_value(value).unwrap()
}

fn inputs(names: &[&str]) -> Value {
    Value::Array(names.iter().map(|name| json!({"name": name})).collect())
}

fn bfok() -> AlarmTemplate {
    template(json!({
        "key": "bfok", "name": {"es": "Tras varios fallos", "en": "x"}, "severity": "critical",
        "threshold": 1, "window_seconds": 3600,
        "inputs": inputs(&["threshold", "window_seconds", "silence_minutes", "channel_ids",
            "after_failures", "exclude_principals"]),
        "after_failures": {"count": 5, "window_seconds": 300},
        "active": false, "rule_id": null, "rule_enabled": null, "coverage_gaps": []
    }))
}

fn offhours() -> AlarmTemplate {
    template(json!({
        "key": "offhours", "severity": "high", "threshold": 1, "window_seconds": 3600,
        "inputs": inputs(&["threshold", "window_seconds", "silence_minutes", "channel_ids",
            "outside_schedule"]),
        "outside_schedule": {"days": ["mon", "fri"], "from": "08:00", "to": "18:00"}
    }))
}

fn restore() -> AlarmTemplate {
    template(json!({
        "key": "restore", "severity": "high", "threshold": 1, "window_seconds": 600,
        "inputs": [{"name": "threshold"}, {"name": "channel_ids"},
            {"name": "accounts", "required": true}]
    }))
}

#[test]
fn templates_are_grouped_by_topic_sorted_by_severity_and_filtered_by_state() {
    let list: Vec<AlarmTemplate> = [
        ("spray", "high", false),
        ("bfok", "critical", true),
        ("xp", "critical", false),
        ("brandnew", "medium", false),
        ("massread", "high", false),
    ]
    .iter()
    .map(|(key, severity, active)| {
        template(json!({"key": key, "severity": severity, "active": active}))
    })
    .collect();
    let keys = |filter| -> Vec<(&str, Vec<String>)> {
        group_templates(&list, filter)
            .into_iter()
            .map(|(title, items)| (title, items.iter().map(|t| t.key.clone()).collect()))
            .collect()
    };
    let one = |key: &str| vec![key.to_string()];
    assert_eq!(
        keys(StateFilter::All),
        [
            (
                "Inicios de sesión y acceso",
                vec!["bfok".to_string(), "spray".to_string()]
            ),
            ("Datos y estructura", one("massread")),
            ("Servidor y auditoría", one("xp")),
            ("Otras", one("brandnew")),
        ]
    );
    assert_eq!(
        keys(StateFilter::Active),
        [("Inicios de sesión y acceso", one("bfok"))]
    );
    assert_eq!(keys(StateFilter::Inactive).len(), 4);
    assert_eq!(StateFilter::All.next(), StateFilter::Inactive);
    assert_eq!(StateFilter::Active.next(), StateFilter::All);
}

#[test]
fn state_and_newer_console_are_reported_per_template() {
    let off = template(json!({"key": "sa", "active": true, "rule_enabled": false}));
    assert_eq!(off.state_label(), Some("activada pero apagada"));
    let on = template(json!({"key": "sa", "active": true, "rule_enabled": true}));
    assert_eq!(on.state_label(), Some("activa"));
    assert_eq!(template(json!({"key": "sa"})).state_label(), None);
    assert!(!bfok().needs_newer_console());
    assert!(
        template(json!({"key": "z", "inputs": inputs(&["threshold", "moon_phase"])}))
            .needs_newer_console()
    );
}

#[test]
fn coverage_gaps_are_plain_words_with_instance_names() {
    let t = template(json!({"key": "massread", "coverage_gaps": [
        {"instance_id": "i1", "missing_categories": ["ddl", "dml"]},
        {"instance_id": "i2", "missing_categories": [], "missing_data": ["row_counts"]},
        {"instance_id": "i3", "missing_categories": null, "missing_data": ["other"]}
    ]}));
    let texts = t.coverage_texts(|id| {
        if id == "i1" {
            "Ventas".to_string()
        } else {
            id.to_string()
        }
    });
    assert_eq!(
        texts,
        [
            "Ventas no audita cambios de estructura (DDL), lectura y cambio de datos (DML): allí esta alarma no vería esos eventos.",
            "i2 todavía no ha enviado ningún conteo de filas: allí esta alarma puede no dispararse nunca.",
            "i3 no ha enviado datos que esta alarma necesita (other).",
        ]
    );
}

#[test]
fn coverage_gap_message_is_shown_for_baseline() {
    let t = template(json!({"key": "baseline", "coverage_gaps": [
        {"instance_id": "i1", "missing_categories": [], "missing_data": ["baseline"],
         "message": "sin línea base"}
    ]}));
    assert_eq!(
        t.coverage_texts(|id| id.to_string()),
        ["i1: sin línea base"]
    );
}

#[test]
fn new_high_risk_templates_are_grouped_by_topic() {
    let list: Vec<AlarmTemplate> = [
        ("trustworthy", "high"),
        ("clr", "critical"),
        ("ownership", "high"),
        ("serverrole", "high"),
        ("baseline", "critical"),
        ("classified", "high"),
    ]
    .iter()
    .map(|(key, severity)| template(json!({"key": key, "severity": severity})))
    .collect();
    let groups = group_templates(&list, StateFilter::All);
    let group_of = |key: &str| {
        groups
            .iter()
            .find(|(_, items)| items.iter().any(|t| t.key == key))
            .map(|(title, _)| *title)
    };
    assert_eq!(groups.len(), 3);
    assert_eq!(group_of("ownership"), Some("Permisos y cuentas"));
    assert_eq!(group_of("serverrole"), Some("Permisos y cuentas"));
    assert_eq!(group_of("trustworthy"), Some("Datos y estructura"));
    assert_eq!(group_of("classified"), Some("Datos y estructura"));
    assert_eq!(group_of("clr"), Some("Servidor y auditoría"));
    assert_eq!(group_of("baseline"), Some("Servidor y auditoría"));
    assert!(groups.iter().all(|(title, _)| *title != "Otras"));
}

#[test]
fn template_without_inputs_activates_without_required_fields_or_hidden_focus() {
    let t = template(json!({
        "key": "baseline", "name": {"es": "Cambios de configuración y permisos del servidor", "en": "x"},
        "severity": "critical", "inputs": [], "active": false, "coverage_gaps": []
    }));
    let mut form = TemplateForm::from_template(&t);
    assert!(form.keys.is_empty());
    assert!(form.validate(&t).is_empty());
    assert_eq!(form.body(&t), json!({}));
    assert_eq!(form.preview_body(&t), Some(json!({})));
    let channels = ["c1".to_string()];
    assert_eq!(
        focus_order(&form, channels.len()),
        [Focus::Range, Focus::Submit, Focus::Cancel]
    );
    let mut focus = Focus::Range;
    assert_eq!(
        panel_key(&mut form, &mut focus, &channels, "enter", false),
        PanelAction::Submit
    );
    assert_eq!(
        panel_key(&mut form, &mut focus, &channels, "tab", false),
        PanelAction::Moved
    );
    assert_eq!(focus, Focus::Submit);
}

#[test]
fn form_starts_from_the_template_defaults_and_builds_only_listed_inputs() {
    let t = bfok();
    let mut form = TemplateForm::from_template(&t);
    assert_eq!(form.value(FieldKey::Threshold), "1");
    assert_eq!(form.value(FieldKey::Window), "60");
    assert_eq!(form.value(FieldKey::FailCount), "5");
    assert_eq!(form.value(FieldKey::FailWindow), "5");
    assert_eq!(form.value(FieldKey::Silence), "0");
    form.set(FieldKey::Exclude, " ana, bob\nana ,");
    form.toggle_channel("c1");
    assert!(form.validate(&t).is_empty());
    assert_eq!(
        form.body(&t),
        json!({
            "threshold": 1, "window_seconds": 3600, "silence_minutes": 0,
            "channel_ids": ["c1"], "exclude_principals": ["ana", "bob"],
            "after_failures": {"count": 5, "window_seconds": 300}
        })
    );
    // Channels and silence do not change what the preview counts.
    assert_eq!(
        form.preview_body(&t),
        Some(json!({
            "threshold": 1, "window_seconds": 3600,
            "exclude_principals": ["ana", "bob"],
            "after_failures": {"count": 5, "window_seconds": 300}
        }))
    );
}

#[test]
fn schedule_first_seen_rows_and_missing_defaults() {
    let t = offhours();
    let mut form = TemplateForm::from_template(&t);
    assert_eq!(form.days, ["mon", "fri"]);
    form.toggle_day(1);
    form.set(FieldKey::To, "24:00");
    assert_eq!(
        form.body(&t)["outside_schedule"],
        json!({"days": ["mon", "tue", "fri"], "from": "08:00", "to": "24:00"})
    );

    let both = template(json!({"key": "newhost",
        "inputs": inputs(&["first_seen", "rows_over"]),
        "first_seen": {"learning_days": 7}, "rows_over": 10000}));
    let form = TemplateForm::from_template(&both);
    assert_eq!(
        form.body(&both),
        json!({"first_seen": {"learning_days": 7}, "rows_over": 10000})
    );

    // No default from the server: nothing is invented nor sent.
    let bare = template(json!({"key": "newhost",
        "inputs": inputs(&["first_seen", "rows_over", "after_failures", "outside_schedule"])}));
    let form = TemplateForm::from_template(&bare);
    assert!(form.validate(&bare).is_empty());
    assert_eq!(form.body(&bare), json!({}));
}

#[test]
fn validation_reports_every_wrong_field_and_blocks_the_preview() {
    let t = restore();
    let form = TemplateForm::from_template(&t);
    assert_eq!(
        form.validate(&t).get("accounts").map(String::as_str),
        Some("indique al menos una cuenta")
    );
    assert_eq!(form.preview_body(&t), None);

    let t = bfok();
    let mut form = TemplateForm::from_template(&t);
    form.set(FieldKey::Threshold, "0");
    form.set(FieldKey::Window, "x");
    form.set(FieldKey::Silence, "-1");
    form.set(FieldKey::FailWindow, "1441");
    let many: Vec<String> = (0..21).map(|i| format!("u{i}")).collect();
    form.set(FieldKey::Exclude, &many.join(","));
    let errors = form.validate(&t);
    assert_eq!(
        errors.keys().copied().collect::<Vec<_>>(),
        [
            "after_failures",
            "exclude_principals",
            "silence_minutes",
            "threshold",
            "window_seconds"
        ]
    );

    let t = offhours();
    let mut form = TemplateForm::from_template(&t);
    form.set(FieldKey::To, "08:00");
    assert!(form.validate(&t).contains_key("outside_schedule"));

    let t = template(json!({"key": "massread",
        "inputs": [{"name": "rows_over", "max": 50}, {"name": "first_seen"}]}));
    let mut form = TemplateForm::from_template(&t);
    form.set(FieldKey::RowsOver, "51");
    form.set(FieldKey::LearningDays, "366");
    assert_eq!(
        form.validate(&t).keys().copied().collect::<Vec<_>>(),
        ["first_seen", "rows_over"]
    );
}

#[test]
fn server_rejections_are_explained() {
    let t = bfok();
    let active = activation_error(
        &t,
        "El plano de control devolvió HTTP 409 para /x: alarm template already active",
    );
    assert_eq!(active.field, None);
    assert!(active.reload);
    assert_eq!(
        active.text,
        "Esta alarma ya está activa. Use «ver regla» para cambiarla."
    );
    let field = activation_error(
        &t,
        "El plano de control devolvió HTTP 400 para /x: invalid alarm rule: after_failures window_seconds must be 1 to 86400",
    );
    assert_eq!(field.field, Some("after_failures"));
    assert!(field.text.starts_with("El servidor rechazó este valor: "));
    let gone = activation_error(&t, "El plano de control devolvió HTTP 404 para /x: nope");
    assert_eq!(gone.text, "El servidor ya no ofrece esta alarma.");
    let other = activation_error(&t, "sin conexión");
    assert_eq!(other.text, "No se pudo activar la alarma: sin conexión");
    assert!(!other.reload);
}

#[test]
fn a_noisy_preview_is_flagged() {
    assert!(!fires_a_lot(9, 2, "1"));
    assert!(fires_a_lot(10, 0, "1"));
    assert!(fires_a_lot(0, 3, "100"));
    assert!(!fires_a_lot(49, 0, "5"));
}

#[test]
fn every_control_is_reachable_and_operable_by_keyboard() {
    let t = offhours();
    let mut form = TemplateForm::from_template(&t);
    let channels = ["c1".to_string()];
    let order = focus_order(&form, channels.len());
    let tail = [
        Focus::Channel(0),
        Focus::CreateChannel,
        Focus::Range,
        Focus::Submit,
        Focus::Cancel,
    ];
    assert_eq!(&order[order.len() - tail.len()..], &tail);
    assert_eq!(
        order.iter().filter(|f| matches!(f, Focus::Day(_))).count(),
        7
    );
    let mut focus = order[0];
    let key = |form: &mut TemplateForm, focus: &mut Focus, key: &str, shift: bool| {
        panel_key(form, focus, &channels, key, shift)
    };
    for expected in order.iter().skip(1) {
        assert_eq!(key(&mut form, &mut focus, "tab", false), PanelAction::Moved);
        assert_eq!(focus, *expected);
        if let Focus::Text(index) = focus {
            assert_eq!(form.fields.active, index);
        }
    }
    key(&mut form, &mut focus, "tab", true);
    assert_eq!(focus, Focus::Submit);
    focus = Focus::Day(1);
    assert_eq!(
        key(&mut form, &mut focus, "space", false),
        PanelAction::Changed
    );
    assert!(form.days.contains(&"tue".to_string()));
    focus = Focus::Channel(0);
    key(&mut form, &mut focus, "space", false);
    assert_eq!(form.channel_ids, ["c1"]);
    assert_eq!(
        key(&mut form, &mut focus, "enter", false),
        PanelAction::Submit
    );
    focus = Focus::Cancel;
    assert_eq!(
        key(&mut form, &mut focus, "enter", false),
        PanelAction::Close
    );
    focus = Focus::CreateChannel;
    assert_eq!(
        key(&mut form, &mut focus, "enter", false),
        PanelAction::CreateChannel
    );
    focus = Focus::Range;
    assert_eq!(
        key(&mut form, &mut focus, "right", false),
        PanelAction::Range(1)
    );
    assert_eq!(
        key(&mut form, &mut focus, "escape", false),
        PanelAction::Close
    );
    // View shortcuts do nothing inside the panel.
    assert_eq!(key(&mut form, &mut focus, "1", false), PanelAction::None);
}

#[test]
fn rule_conditions_are_described_in_words() {
    let conditions: RuleConditions = serde_json::from_value(json!({
        "after_failures": {"count": 5, "window_seconds": 300},
        "outside_schedule": {"days": ["mon", "sat"], "from": "08:00", "to": "18:00"},
        "first_seen": {"learning_days": 7},
        "rows_over": 10000
    }))
    .unwrap();
    assert_eq!(
        conditions.texts("America/Lima"),
        [
            "solo un inicio de sesión correcto tras 5 o más fallidos en 5 min",
            "solo fuera de lun, sáb, de 08:00 a 18:00 (America/Lima)",
            "solo el primer acceso de una cuenta desde un equipo (aprendizaje: 7 días)",
            "solo sentencias con más de 10000 filas",
        ]
    );
    assert!(RuleConditions::default().texts("UTC").is_empty());
    let mut body = json!({"threshold": 1});
    conditions.merge_into(&mut body);
    assert_eq!(body["rows_over"], 10000);
    assert_eq!(body["after_failures"]["count"], 5);
    let mut plain = json!({"threshold": 1});
    RuleConditions::default().merge_into(&mut plain);
    assert_eq!(plain, json!({"threshold": 1}));
}

#[test]
fn a_catalog_that_is_not_a_list_is_rejected() {
    assert_eq!(parse_templates(br#"[{"key":"sa"}]"#).unwrap().len(), 1);
    assert!(parse_templates(b"{}").is_err());
}

#[test]
fn classified_condition_is_described() {
    let conditions: RuleConditions =
        serde_json::from_value(serde_json::json!({"classified": true})).unwrap();
    assert_eq!(
        conditions.texts("UTC"),
        ["solo acceso a datos clasificados"]
    );
    let mut body = json!({"threshold": 1});
    conditions.merge_into(&mut body);
    assert_eq!(body["classified"], true);
}

#[test]
fn classified_template_without_inputs_sends_empty_activation_body() {
    let t = template(json!({
        "key": "classified", "name": {"es": "Acceso a datos clasificados", "en": "x"},
        "severity": "high", "threshold": 1, "window_seconds": 3600,
        "inputs": [],
        "classified": true,
        "active": false, "rule_id": null, "rule_enabled": null, "coverage_gaps": []
    }));
    let form = TemplateForm::from_template(&t);
    assert!(form.keys.is_empty());
    assert!(form.validate(&t).is_empty());
    assert_eq!(form.body(&t), json!({}));
    assert_eq!(form.preview_body(&t), Some(json!({})));
    assert!(!t.needs_newer_console());
}
