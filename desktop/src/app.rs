//! GPUI view for the SQL Audit control plane desktop console.

use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use gpui::{
    div, prelude::*, px, rgb, AnyElement, Context, Div, FocusHandle, FontWeight, KeyDownEvent,
    Keystroke, MouseButton, Render, ScrollHandle, SharedString, Stateful, Window,
};

use crate::api::{
    self, Agent, AlarmRule, Event, Filters, Incident, Instance, RangePreset, Snapshot,
};
use crate::format;
use crate::titlebar;

// Deck palette (design/audit-console/03-deck.html).
const BG: u32 = 0x050708;
const BG2: u32 = 0x080b0e;
const BG3: u32 = 0x0c1116;
const LINE: u32 = 0x1a222a;
const LINE2: u32 = 0x2a3540;
const TEXT: u32 = 0xdde3ea;
const MUTED: u32 = 0x9aa5b1;
const FAINT: u32 = 0x7d8895;
const ACCENT: u32 = 0x8cc4ff;
const SEL_BG: u32 = 0x0d1a25;
const SEL_BAR: u32 = 0x7fb6ff;
const LOGIN: u32 = 0x8cc4ff;
const DDL: u32 = 0xc9a7ff;
const DML: u32 = 0x74e0c8;
const PERMISSION: u32 = 0xe8b866;
const ADMIN: u32 = 0xff8a80;
const OK: u32 = 0x7fcf9b;
const FAIL: u32 = 0xff7b72;
const WARN: u32 = 0xe8b866;

#[cfg(target_os = "windows")]
const MONO: &str = "Consolas";
#[cfg(target_os = "macos")]
const MONO: &str = "Menlo";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const MONO: &str = "DejaVu Sans Mono";

const CATEGORIES: [(&str, &str); 5] = [
    ("login", "Login"),
    ("ddl", "DDL"),
    ("dml", "DML"),
    ("permission", "Permission"),
    ("admin", "Admin"),
];

const W_BAR: f32 = 2.0;
const W_GUTTER: f32 = 16.0;
const W_TIME: f32 = 64.0;
const W_CAT: f32 = 84.0;
const W_ACTION: f32 = 120.0;
const W_OUTCOME: f32 = 76.0;
const W_HOST: f32 = 92.0;

/// Direct children of the audit scroll container before the first event row.
/// The table header lives outside the scrollable, so rows start at child 0.
const AUDIT_SCROLL_HEADER_CHILDREN: usize = 0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Audit,
    Instances,
    Databases,
    Agents,
    Alarms,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AlarmPane {
    Incidents,
    Rules,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Picker {
    Window,
    Instance,
    Database,
    Outcome,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PickerValue {
    Window(RangePreset),
    Instance(Option<String>),
    Database(Option<String>),
    Outcome(Option<bool>),
}

#[derive(Clone, Debug)]
struct PickerOption {
    value: PickerValue,
    label: String,
}

const RULE_GROUP_BY_START: usize = 6;
const RULE_THRESHOLD_FIELD: usize = 11;
const RULE_WINDOW_FIELD: usize = 12;
const RULE_CHANNEL_FIELD: usize = 13;
const RULE_TARGET_FIELD: usize = 14;

#[derive(Clone)]
enum FieldKind {
    Text {
        secret: bool,
        placeholder: Option<&'static str>,
    },
    Choice {
        options: Vec<String>,
    },
    Toggle,
    Static,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldType {
    Text,
    Choice,
    Toggle,
    Static,
}

#[derive(Clone)]
struct FormField {
    label: &'static str,
    value: String,
    kind: FieldKind,
}

impl FormField {
    fn field_type(&self) -> FieldType {
        match self.kind {
            FieldKind::Text { .. } => FieldType::Text,
            FieldKind::Choice { .. } => FieldType::Choice,
            FieldKind::Toggle => FieldType::Toggle,
            FieldKind::Static => FieldType::Static,
        }
    }
}

fn text_field(label: &'static str, value: impl Into<String>) -> FormField {
    FormField {
        label,
        value: value.into(),
        kind: FieldKind::Text {
            secret: false,
            placeholder: None,
        },
    }
}

fn secret_field(label: &'static str, placeholder: Option<&'static str>) -> FormField {
    FormField {
        label,
        value: String::new(),
        kind: FieldKind::Text {
            secret: true,
            placeholder,
        },
    }
}

fn choice_field(label: &'static str, value: &str, options: &[&str]) -> FormField {
    FormField {
        label,
        value: value.to_string(),
        kind: FieldKind::Choice {
            options: options.iter().map(|option| option.to_string()).collect(),
        },
    }
}

fn toggle_field(label: &'static str, on: bool) -> FormField {
    FormField {
        label,
        value: if on { "1" } else { "" }.to_string(),
        kind: FieldKind::Toggle,
    }
}

fn static_field(label: &'static str, value: impl Into<String>) -> FormField {
    FormField {
        label,
        value: value.into(),
        kind: FieldKind::Static,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FormMode {
    AddServer,
    EditServer,
    NewRule,
}

struct TextForm {
    mode: FormMode,
    fields: Vec<FormField>,
    active: usize,
    error: Option<String>,
    submitting: bool,
    editing_id: Option<String>,
}

impl TextForm {
    fn add_server() -> Self {
        Self {
            mode: FormMode::AddServer,
            fields: vec![
                text_field("Name *", ""),
                text_field("ID (optional)", ""),
                text_field("Host *", ""),
                text_field("Port (default 1433)", ""),
                text_field("Environment", ""),
                choice_field("SQL auth (windows|sql)", "windows", &["windows", "sql"]),
                text_field("SQL username", ""),
                secret_field("SQL password", None),
                text_field("Audit path", ""),
                text_field("Categories (comma list)", ""),
            ],
            active: 0,
            error: None,
            submitting: false,
            editing_id: None,
        }
    }

    fn edit_server(instance: &Instance) -> Self {
        let auth = match instance.sql_auth.as_str() {
            "sql" => "sql",
            "windows" => "windows",
            _ if instance.sql_username.is_empty() => "windows",
            _ => "sql",
        };
        Self {
            mode: FormMode::EditServer,
            fields: vec![
                text_field("Name *", instance.name.clone()),
                static_field("ID", instance.id.clone()),
                text_field("Host *", instance.host.clone()),
                text_field(
                    "Port (default 1433)",
                    if instance.port > 0 {
                        instance.port.to_string()
                    } else {
                        String::new()
                    },
                ),
                text_field("Environment", instance.environment.clone()),
                choice_field("SQL auth (windows|sql)", auth, &["windows", "sql"]),
                text_field("SQL username", instance.sql_username.clone()),
                secret_field("SQL password", Some("leave blank to keep current")),
                text_field("Audit path", instance.audit_path.clone()),
                text_field("Categories (comma list)", instance.categories.join(",")),
            ],
            active: 0,
            error: None,
            submitting: false,
            editing_id: Some(instance.id.clone()),
        }
    }

    fn new_rule(instances: &[Instance]) -> Self {
        let mut instance_options = vec!["any".to_string()];
        instance_options.extend(instances.iter().map(|instance| instance.id.clone()));
        let mut fields = vec![
            text_field("Name *", ""),
            choice_field(
                "Category",
                "any",
                &["any", "login", "ddl", "dml", "permission", "admin"],
            ),
            text_field("Action (optional)", ""),
            choice_field("Outcome", "any", &["any", "success", "failed"]),
            FormField {
                label: "Instance",
                value: "any".to_string(),
                kind: FieldKind::Choice {
                    options: instance_options,
                },
            },
            text_field("Database (optional)", ""),
            toggle_field("Group by: principal", false),
            toggle_field("Group by: instance_id", false),
            toggle_field("Group by: database_name", false),
            toggle_field("Group by: client_host", false),
            toggle_field("Group by: action", false),
            text_field("Threshold (events, >= 1)", "5"),
            text_field("Window (minutes, >= 1)", "10"),
            choice_field("Channel", "log", &["log", "webhook"]),
            text_field("Webhook target", ""),
        ];
        fields[RULE_TARGET_FIELD].kind = FieldKind::Text {
            secret: false,
            placeholder: Some("https://..."),
        };
        Self {
            mode: FormMode::NewRule,
            fields,
            active: 0,
            error: None,
            submitting: false,
            editing_id: None,
        }
    }

    fn is_visible(&self, index: usize) -> bool {
        match self.mode {
            FormMode::NewRule if index == RULE_TARGET_FIELD => {
                self.fields[RULE_CHANNEL_FIELD].value == "webhook"
            }
            _ => true,
        }
    }

    fn is_navigable(&self, index: usize) -> bool {
        self.is_visible(index)
            && self
                .fields
                .get(index)
                .is_some_and(|field| field.field_type() != FieldType::Static)
    }

    fn field_type(&self, index: usize) -> FieldType {
        self.fields[index].field_type()
    }

    fn move_active(&mut self, delta: isize) {
        let count = self.fields.len();
        if count == 0 {
            return;
        }
        let mut index = self.active.min(count - 1);
        for _ in 0..count {
            index = if delta < 0 {
                (index + count - 1) % count
            } else {
                (index + 1) % count
            };
            if self.is_navigable(index) {
                self.active = index;
                return;
            }
        }
    }

    fn ensure_active_navigable(&mut self) {
        if !self.is_navigable(self.active) {
            if let Some(index) = (0..self.fields.len()).find(|&index| self.is_navigable(index)) {
                self.active = index;
            }
        }
    }

    fn toggle(&mut self, index: usize) {
        let on = self.fields[index].value == "1";
        self.fields[index].value = if on { "" } else { "1" }.to_string();
        self.error = None;
    }

    fn cycle_choice(&mut self, index: usize, delta: isize) {
        let next = match &self.fields[index].kind {
            FieldKind::Choice { options } if !options.is_empty() => {
                let current = options
                    .iter()
                    .position(|option| option == &self.fields[index].value)
                    .unwrap_or(0) as isize;
                let len = options.len() as isize;
                let next_index = ((current + delta) % len + len) % len;
                Some(options[next_index as usize].clone())
            }
            _ => None,
        };
        if let Some(value) = next {
            self.fields[index].value = value;
            self.error = None;
            self.ensure_active_navigable();
        }
    }

    fn select_choice_by_char(&mut self, index: usize, ch: char) {
        let lower = ch.to_ascii_lowercase();
        let next = match &self.fields[index].kind {
            FieldKind::Choice { options } => {
                let matching: Vec<&String> = options
                    .iter()
                    .filter(|option| option.to_ascii_lowercase().starts_with(lower))
                    .collect();
                if matching.is_empty() {
                    None
                } else {
                    let next = match matching
                        .iter()
                        .position(|option| **option == self.fields[index].value)
                    {
                        Some(position) => matching[(position + 1) % matching.len()],
                        None => matching[0],
                    };
                    Some(next.clone())
                }
            }
            _ => None,
        };
        if let Some(value) = next {
            self.fields[index].value = value;
            self.error = None;
            self.ensure_active_navigable();
        }
    }

    fn select_pasted_choice(&mut self, index: usize, text: &str) {
        let next = match &self.fields[index].kind {
            FieldKind::Choice { options } => options
                .iter()
                .find(|option| option.eq_ignore_ascii_case(text))
                .cloned(),
            _ => None,
        };
        if let Some(value) = next {
            self.fields[index].value = value;
            self.error = None;
            self.ensure_active_navigable();
        }
    }
}

struct Notice {
    text: String,
    color: u32,
}

impl View {
    pub const ALL: [View; 5] = [
        View::Audit,
        View::Instances,
        View::Databases,
        View::Agents,
        View::Alarms,
    ];

    pub fn index(self) -> usize {
        match self {
            View::Audit => 0,
            View::Instances => 1,
            View::Databases => 2,
            View::Agents => 3,
            View::Alarms => 4,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            View::Audit => "Audit log",
            View::Instances => "Instances",
            View::Databases => "Databases",
            View::Agents => "Agents",
            View::Alarms => "Alarms",
        }
    }

    pub fn shortcut(self) -> &'static str {
        match self {
            View::Audit => "1",
            View::Instances => "2",
            View::Databases => "3",
            View::Agents => "4",
            View::Alarms => "5",
        }
    }
}

pub struct ControlPlane {
    api_base: String,
    token: Option<String>,
    tls: api::TlsConfig,
    startup_error: Option<String>,
    unauthorized: bool,
    view: View,
    filters: Filters,
    snapshot: Option<Snapshot>,
    loading: bool,
    error: Option<String>,
    last_updated: Option<SystemTime>,
    selected: [usize; 6],
    expanded_event: Option<String>,
    search_focused: bool,
    search_draft: String,
    open_picker: Option<Picker>,
    picker_highlight: usize,
    focus_handle: FocusHandle,
    scroll: [ScrollHandle; 6],
    fetch_generation: u64,
    alarm_pane: AlarmPane,
    notice: Option<Notice>,
    pending_prepare: Option<String>,
    confirm_delete: Option<String>,
    form: Option<TextForm>,
    instance_detail_generation: u64,
}

impl ControlPlane {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        api_base: String,
        token: Option<String>,
        tls: api::TlsConfig,
        startup_error: Option<String>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let mut app = Self {
            api_base,
            token,
            tls,
            startup_error: startup_error.clone(),
            unauthorized: false,
            view: View::Audit,
            filters: Filters::default(),
            snapshot: None,
            loading: false,
            error: startup_error,
            last_updated: None,
            selected: [0; 6],
            expanded_event: None,
            search_focused: false,
            search_draft: String::new(),
            open_picker: None,
            picker_highlight: 0,
            focus_handle,
            scroll: std::array::from_fn(|_| ScrollHandle::new()),
            fetch_generation: 0,
            alarm_pane: AlarmPane::Incidents,
            notice: None,
            pending_prepare: None,
            confirm_delete: None,
            form: None,
            instance_detail_generation: 0,
        };
        app.spawn_timers(cx);
        app.refresh(cx);
        app
    }

    fn spawn_timers(&mut self, cx: &mut Context<Self>) {
        // Tick the "Updated Xs ago" freshness label once per second.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        })
        .detach();

        // Auto-refresh the snapshot every 15 seconds.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_secs(15))
                .await;
            // Once unauthorized, only a manual `r` retries.
            if this
                .update(cx, |this, cx| {
                    if !this.unauthorized {
                        this.refresh(cx)
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.fetch_generation = self.fetch_generation.wrapping_add(1);
        let generation = self.fetch_generation;
        if let Some(error) = &self.startup_error {
            self.loading = false;
            self.unauthorized = false;
            self.error = Some(error.clone());
            cx.notify();
            return;
        }
        self.error = None;
        let Some(token) = self.token.clone() else {
            self.loading = false;
            self.unauthorized = true;
            cx.notify();
            return;
        };
        self.loading = true;
        self.unauthorized = false;
        cx.notify();

        let api_base = self.api_base.clone();
        let filters = self.filters.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_snapshot(&api_base, &token, &filters, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.fetch_generation != generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(snapshot) => {
                        this.last_updated = Some(SystemTime::now());
                        this.snapshot = Some(snapshot);
                        this.error = None;
                        this.clamp_selections();
                        let expanded_missing = match (&this.expanded_event, this.snapshot.as_ref())
                        {
                            (Some(id), Some(snapshot)) => {
                                !snapshot.events.items.iter().any(|event| &event.id == id)
                            }
                            _ => false,
                        };
                        if expanded_missing {
                            this.expanded_event = None;
                        }
                    }
                    Err(api::FetchError::Unauthorized) => {
                        this.unauthorized = true;
                    }
                    Err(api::FetchError::Other(message)) => {
                        this.error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clamp_selections(&mut self) {
        let counts = match &self.snapshot {
            Some(snapshot) => [
                snapshot.events.items.len(),
                snapshot.instances.len(),
                snapshot.databases.len(),
                snapshot.agents.len(),
                snapshot.alarms.incidents.len(),
                snapshot.alarms.rules.len(),
            ],
            None => [0; 6],
        };
        for (slot, count) in self.selected.iter_mut().zip(counts) {
            *slot = (*slot).min(count.saturating_sub(1));
        }
    }

    fn current_len(&self) -> usize {
        let Some(snapshot) = &self.snapshot else {
            return 0;
        };
        match self.view {
            View::Audit => snapshot.events.items.len(),
            View::Instances => snapshot.instances.len(),
            View::Databases => snapshot.databases.len(),
            View::Agents => snapshot.agents.len(),
            View::Alarms => match self.alarm_pane {
                AlarmPane::Incidents => snapshot.alarms.incidents.len(),
                AlarmPane::Rules => snapshot.alarms.rules.len(),
            },
        }
    }

    /// Selection/scroll slot of the focused table (Alarms has two tables).
    fn slot(&self) -> usize {
        if self.view == View::Alarms && self.alarm_pane == AlarmPane::Rules {
            5
        } else {
            self.view.index()
        }
    }

    fn selected_index(&self) -> usize {
        let len = self.current_len();
        if len == 0 {
            0
        } else {
            self.selected[self.slot()].min(len - 1)
        }
    }

    fn selected_incident(&self) -> Option<&Incident> {
        let incidents = &self.snapshot.as_ref()?.alarms.incidents;
        incidents.get(self.selected[4].min(incidents.len().saturating_sub(1)))
    }

    fn selected_rule(&self) -> Option<&AlarmRule> {
        let rules = &self.snapshot.as_ref()?.alarms.rules;
        rules.get(self.selected[5].min(rules.len().saturating_sub(1)))
    }

    fn event_child_index(&self, row_index: usize) -> usize {
        let expanded_row = self.snapshot.as_ref().and_then(|snapshot| {
            self.expanded_event.as_ref().and_then(|id| {
                snapshot
                    .events
                    .items
                    .iter()
                    .position(|event| &event.id == id)
            })
        });
        event_row_child_index(row_index, expanded_row, AUDIT_SCROLL_HEADER_CHILDREN)
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.current_len();
        if len == 0 {
            return;
        }
        let view_index = self.slot();
        let current = self.selected[view_index].min(len - 1);
        let next = if delta < 0 {
            current.saturating_sub(1)
        } else {
            (current + 1).min(len - 1)
        };
        if next == current {
            return;
        }
        self.selected[view_index] = next;
        let child = if self.view == View::Audit {
            self.event_child_index(next)
        } else {
            next
        };
        self.scroll[view_index].scroll_to_item(child);
        cx.notify();
    }

    fn select_row(&mut self, view: View, index: usize, cx: &mut Context<Self>) {
        if self.view != view || index >= self.current_len() {
            return;
        }
        let view_index = view.index();
        if self.selected[view_index] == index {
            return;
        }
        self.selected[view_index] = index;
        let child = if view == View::Audit {
            self.event_child_index(index)
        } else {
            index
        };
        self.scroll[view_index].scroll_to_item(child);
        cx.notify();
    }

    /// Left click on a table row: selects it and performs the row's primary
    /// action (toggle details in Audit, drill down in Instances/Databases).
    fn click_row(&mut self, view: View, index: usize, cx: &mut Context<Self>) {
        match view {
            View::Audit | View::Instances | View::Databases => {
                if self.view != view || index >= self.current_len() {
                    return;
                }
                self.selected[view.index()] = index;
                self.activate_selection(cx);
            }
            View::Agents | View::Alarms => self.select_row(view, index, cx),
        }
    }

    fn activate_selection(&mut self, cx: &mut Context<Self>) {
        match self.view {
            View::Audit => {
                let Some(id) = self.snapshot.as_ref().and_then(|snapshot| {
                    snapshot
                        .events
                        .items
                        .get(self.selected_index())
                        .map(|event| event.id.clone())
                }) else {
                    return;
                };
                self.expanded_event = toggled_event_expansion(self.expanded_event.as_deref(), &id);
                if self.expanded_event.is_some() {
                    let child = event_detail_child_index(
                        self.selected_index(),
                        AUDIT_SCROLL_HEADER_CHILDREN,
                    );
                    self.scroll[View::Audit.index()].scroll_to_item(child);
                }
                cx.notify();
            }
            View::Instances => {
                let Some(instance_id) = self.snapshot.as_ref().and_then(|snapshot| {
                    snapshot
                        .instances
                        .get(self.selected_index())
                        .map(|instance| instance.id.clone())
                }) else {
                    return;
                };
                let mut filters = Filters::cleared();
                filters.instance = Some(instance_id);
                self.filters = filters;
                self.search_draft.clear();
                self.search_focused = false;
                self.open_picker = None;
                self.expanded_event = None;
                self.view = View::Audit;
                self.filters_changed(cx);
            }
            View::Databases => {
                let Some((instance_id, database_name)) =
                    self.snapshot.as_ref().and_then(|snapshot| {
                        snapshot
                            .databases
                            .get(self.selected_index())
                            .map(|database| {
                                (database.instance_id.clone(), database.database_name.clone())
                            })
                    })
                else {
                    return;
                };
                let mut filters = Filters::cleared();
                filters.instance = Some(instance_id);
                filters.database = Some(database_name);
                self.filters = filters;
                self.search_draft.clear();
                self.search_focused = false;
                self.open_picker = None;
                self.expanded_event = None;
                self.view = View::Audit;
                self.filters_changed(cx);
            }
            View::Agents | View::Alarms => {}
        }
    }

    fn select_alarm_row(&mut self, pane: AlarmPane, index: usize, cx: &mut Context<Self>) {
        self.alarm_pane = pane;
        if index >= self.current_len() {
            return;
        }
        let slot = self.slot();
        self.selected[slot] = index;
        self.scroll[slot].scroll_to_item(index);
        cx.notify();
    }

    fn escape(&mut self, cx: &mut Context<Self>) {
        if self.notice.take().is_some() | self.confirm_delete.take().is_some() {
            cx.notify();
            return;
        }
        if self.view == View::Audit && self.expanded_event.is_some() {
            self.expanded_event = None;
            cx.notify();
            return;
        }
        if !self.filters.is_empty() {
            self.filters = Filters::cleared();
            self.search_draft.clear();
            self.open_picker = None;
            self.expanded_event = None;
            self.selected = [0; 6];
            self.refresh(cx);
        }
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        if self.view != view {
            self.view = view;
            self.expanded_event = None;
            self.form = None;
            self.search_focused = false;
            self.open_picker = None;
            self.instance_detail_generation = self.instance_detail_generation.wrapping_add(1);
            self.pending_prepare = None;
            self.confirm_delete = None;
            self.notice = None;
            cx.notify();
        }
    }

    fn set_category(&mut self, category: Option<String>, cx: &mut Context<Self>) {
        if self.filters.category == category {
            return;
        }
        self.filters.category = category;
        self.open_picker = None;
        self.filters_changed(cx);
    }

    fn filters_changed(&mut self, cx: &mut Context<Self>) {
        self.selected[View::Audit.index()] = 0;
        self.expanded_event = None;
        self.refresh(cx);
    }

    fn picker_options(&self, picker: Picker) -> Vec<PickerOption> {
        match picker {
            Picker::Window => RangePreset::ALL
                .iter()
                .map(|range| PickerOption {
                    value: PickerValue::Window(*range),
                    label: range.label().to_string(),
                })
                .collect(),
            Picker::Instance => {
                let mut options = vec![PickerOption {
                    value: PickerValue::Instance(None),
                    label: "all instances".to_string(),
                }];
                if let Some(snapshot) = &self.snapshot {
                    for instance in &snapshot.instances {
                        let label = if instance.name.is_empty() || instance.name == instance.id {
                            instance.id.clone()
                        } else {
                            format!("{} ({})", instance.name, instance.id)
                        };
                        options.push(PickerOption {
                            value: PickerValue::Instance(Some(instance.id.clone())),
                            label,
                        });
                    }
                }
                if let Some(current) = &self.filters.instance {
                    let value = PickerValue::Instance(Some(current.clone()));
                    if !options.iter().any(|option| option.value == value) {
                        options.push(PickerOption {
                            value,
                            label: current.clone(),
                        });
                    }
                }
                options
            }
            Picker::Database => {
                let mut options = vec![PickerOption {
                    value: PickerValue::Database(None),
                    label: "all databases".to_string(),
                }];
                if let Some(snapshot) = &self.snapshot {
                    for name in api::database_names_for(
                        &snapshot.databases,
                        self.filters.instance.as_deref(),
                    ) {
                        options.push(PickerOption {
                            value: PickerValue::Database(Some(name.clone())),
                            label: name,
                        });
                    }
                }
                if let Some(current) = &self.filters.database {
                    let value = PickerValue::Database(Some(current.clone()));
                    if !options.iter().any(|option| option.value == value) {
                        options.push(PickerOption {
                            value,
                            label: current.clone(),
                        });
                    }
                }
                options
            }
            Picker::Outcome => vec![
                PickerOption {
                    value: PickerValue::Outcome(None),
                    label: "any outcome".to_string(),
                },
                PickerOption {
                    value: PickerValue::Outcome(Some(true)),
                    label: "success".to_string(),
                },
                PickerOption {
                    value: PickerValue::Outcome(Some(false)),
                    label: "failed".to_string(),
                },
            ],
        }
    }

    fn picker_current_value(&self, picker: Picker) -> PickerValue {
        match picker {
            Picker::Window => PickerValue::Window(self.filters.range),
            Picker::Instance => PickerValue::Instance(self.filters.instance.clone()),
            Picker::Database => PickerValue::Database(self.filters.database.clone()),
            Picker::Outcome => PickerValue::Outcome(self.filters.success),
        }
    }

    fn toggle_picker(&mut self, picker: Picker, cx: &mut Context<Self>) {
        if self.open_picker == Some(picker) {
            self.open_picker = None;
            cx.notify();
            return;
        }
        let options = self.picker_options(picker);
        let current = self.picker_current_value(picker);
        self.picker_highlight = options
            .iter()
            .position(|option| option.value == current)
            .unwrap_or(0);
        self.open_picker = Some(picker);
        self.search_focused = false;
        cx.notify();
    }

    fn move_picker_highlight(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(picker) = self.open_picker else {
            return;
        };
        let len = self.picker_options(picker).len();
        if len == 0 {
            return;
        }
        let current = self.picker_highlight.min(len - 1) as isize;
        let len = len as isize;
        self.picker_highlight = (((current + delta) % len + len) % len) as usize;
        cx.notify();
    }

    fn apply_picker_value(&mut self, picker: Picker, value: PickerValue, cx: &mut Context<Self>) {
        self.open_picker = None;
        match (picker, value) {
            (Picker::Window, PickerValue::Window(range)) => {
                if self.filters.range == range {
                    cx.notify();
                    return;
                }
                self.filters.range = range;
            }
            (Picker::Instance, PickerValue::Instance(instance)) => {
                if self.filters.instance == instance {
                    cx.notify();
                    return;
                }
                self.filters.instance = instance;
                self.filters.database = None;
            }
            (Picker::Database, PickerValue::Database(database)) => {
                if self.filters.database == database {
                    cx.notify();
                    return;
                }
                self.filters.database = database;
            }
            (Picker::Outcome, PickerValue::Outcome(success)) => {
                if self.filters.success == success {
                    cx.notify();
                    return;
                }
                self.filters.success = success;
            }
            _ => {
                cx.notify();
                return;
            }
        }
        self.filters_changed(cx);
    }

    fn apply_highlighted_picker(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.open_picker else {
            return;
        };
        let options = self.picker_options(picker);
        if options.is_empty() {
            self.open_picker = None;
            cx.notify();
            return;
        }
        let index = self.picker_highlight.min(options.len() - 1);
        let value = options[index].value.clone();
        self.apply_picker_value(picker, value, cx);
    }

    fn clear_filters(&mut self, cx: &mut Context<Self>) {
        self.filters = Filters::cleared();
        self.search_draft.clear();
        self.search_focused = false;
        self.open_picker = None;
        self.confirm_delete = None;
        self.filters_changed(cx);
    }

    fn focus_search(&mut self, cx: &mut Context<Self>) {
        if self.view != View::Audit {
            self.view = View::Audit;
            self.expanded_event = None;
            self.form = None;
            self.instance_detail_generation = self.instance_detail_generation.wrapping_add(1);
            self.pending_prepare = None;
            self.confirm_delete = None;
            self.notice = None;
        }
        self.search_focused = true;
        self.open_picker = None;
        cx.notify();
    }

    fn submit_search(&mut self, cx: &mut Context<Self>) {
        let q = self.search_draft.trim().to_string();
        if self.filters.q == q {
            cx.notify();
            return;
        }
        self.filters.q = q;
        self.filters_changed(cx);
    }

    fn on_search_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Keystroke {
            modifiers,
            key,
            key_char,
            ..
        } = &event.keystroke;
        let pressed = key.as_str();
        let primary = modifiers.control || modifiers.platform;
        match pressed {
            "escape" => {
                self.search_focused = false;
                cx.notify();
                return;
            }
            "enter" if !event.is_held => {
                self.submit_search(cx);
                return;
            }
            "backspace" => {
                self.search_draft.pop();
                cx.notify();
                return;
            }
            "space" if !primary && !modifiers.alt => {
                self.search_draft.push(' ');
                cx.notify();
                return;
            }
            _ => {}
        }
        if primary || modifiers.alt {
            return;
        }
        if let Some(text) = key_char.as_deref() {
            if !text.chars().any(char::is_control) {
                for ch in text.chars() {
                    self.search_draft.push(ch);
                }
                cx.notify();
            }
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Keystroke { modifiers, key, .. } = &event.keystroke;
        let primary = modifiers.control || modifiers.platform;
        let pressed = key.as_str();
        if primary && pressed.eq_ignore_ascii_case("q") {
            cx.quit();
            return;
        }
        if self.form.is_some() {
            self.on_form_key(event, cx);
            return;
        }
        if self.search_focused {
            self.on_search_key(event, cx);
            return;
        }
        if primary || modifiers.alt {
            return;
        }
        if event.is_held && !matches!(pressed, "j" | "k" | "up" | "down") {
            return;
        }
        if let Some(instance_id) = self.pending_prepare.take() {
            match pressed {
                "w" => return self.prepare_agent(instance_id, "windows", cx),
                "l" => return self.prepare_agent(instance_id, "linux", cx),
                _ => {
                    self.notice = None;
                    cx.notify();
                    if pressed == "escape" {
                        return;
                    }
                }
            }
        }
        if self.confirm_delete.is_some() {
            if pressed == "enter" && !event.is_held {
                self.delete_rule(cx);
                return;
            }
            if pressed != "d" {
                self.confirm_delete = None;
                self.notice = None;
                cx.notify();
            }
        }
        if self.open_picker.is_some() {
            match pressed {
                "up" | "k" => self.move_picker_highlight(-1, cx),
                "down" | "j" => self.move_picker_highlight(1, cx),
                "enter" => self.apply_highlighted_picker(cx),
                "escape" | "tab" => {
                    self.open_picker = None;
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        let alarms = self.view == View::Alarms;
        match pressed {
            "/" => self.focus_search(cx),
            "tab" if alarms => {
                self.alarm_pane = match self.alarm_pane {
                    AlarmPane::Incidents => AlarmPane::Rules,
                    AlarmPane::Rules => AlarmPane::Incidents,
                };
                cx.notify();
            }
            "a" if alarms => self.incident_action("ack", cx),
            "x" if alarms => self.incident_action("resolve", cx),
            "e" if alarms => self.toggle_rule(cx),
            "d" if alarms => self.delete_rule(cx),
            "n" if alarms => self.open_rule_form(cx),
            "t" if alarms => self.create_template_rule(cx),
            "n" if self.view == View::Instances => self.open_add_server_form(cx),
            "e" if self.view == View::Instances => self.edit_selected_instance(cx),
            "p" if self.view == View::Instances => self.ask_prepare_os(cx),
            "j" | "down" => self.move_selection(1, cx),
            "k" | "up" => self.move_selection(-1, cx),
            "enter" => self.activate_selection(cx),
            "escape" => self.escape(cx),
            "1" => self.set_view(View::Audit, cx),
            "2" => self.set_view(View::Instances, cx),
            "3" => self.set_view(View::Databases, cx),
            "4" => self.set_view(View::Agents, cx),
            "5" => self.set_view(View::Alarms, cx),
            "r" => self.refresh(cx),
            "q" => cx.quit(),
            _ => {}
        }
    }

    fn open_add_server_form(&mut self, cx: &mut Context<Self>) {
        self.form = Some(TextForm::add_server());
        self.notice = None;
        self.open_picker = None;
        cx.notify();
    }

    fn set_notice(&mut self, text: impl Into<String>, color: u32, cx: &mut Context<Self>) {
        self.notice = Some(Notice {
            text: text.into(),
            color,
        });
        cx.notify();
    }

    /// Runs a mutating API job off the UI thread, reports its outcome in the
    /// notice line and refreshes the snapshot afterwards.
    fn run_action(
        &mut self,
        pending: String,
        job: impl FnOnce(&str, &str, &api::TlsConfig) -> Result<String, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(token) = self.token.clone() else {
            self.set_notice(api::UNAUTHORIZED_MESSAGE, FAIL, cx);
            return;
        };
        self.set_notice(pending, ACCENT, cx);
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { job(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(message) => this.set_notice(message, OK, cx),
                    Err(message) => this.set_notice(message, FAIL, cx),
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn incident_action(&mut self, action: &'static str, cx: &mut Context<Self>) {
        if self.alarm_pane != AlarmPane::Incidents {
            return;
        }
        let Some(id) = self.selected_incident().map(|incident| incident.id.clone()) else {
            return;
        };
        let done = if action == "ack" {
            "Incident acknowledged"
        } else {
            "Incident resolved"
        };
        self.run_action(
            format!("Updating incident {id}…"),
            move |base, token, tls| {
                api::incident_action(base, token, tls, &id, action).map(|_| done.to_string())
            },
            cx,
        );
    }

    fn toggle_rule(&mut self, cx: &mut Context<Self>) {
        if self.alarm_pane != AlarmPane::Rules {
            return;
        }
        let Some((id, name, enabled)) = self
            .selected_rule()
            .map(|rule| (rule.id.clone(), rule.name.clone(), !rule.enabled))
        else {
            return;
        };
        let state = if enabled { "enabled" } else { "disabled" };
        self.run_action(
            format!("Updating rule {name}…"),
            move |base, token, tls| {
                api::set_rule_enabled(base, token, tls, &id, enabled)
                    .map(|_| format!("Rule {name} {state}"))
            },
            cx,
        );
    }

    fn delete_rule(&mut self, cx: &mut Context<Self>) {
        if self.alarm_pane != AlarmPane::Rules {
            return;
        }
        let Some((id, name)) = self
            .selected_rule()
            .map(|rule| (rule.id.clone(), rule.name.clone()))
        else {
            return;
        };
        if self.confirm_delete.as_deref() != Some(id.as_str()) {
            self.confirm_delete = Some(id);
            self.set_notice(
                format!("Press d or Enter again, or click delete again, to delete rule {name} · any other key cancels"),
                WARN,
                cx,
            );
            return;
        }
        self.confirm_delete = None;
        self.run_action(
            format!("Deleting rule {name}…"),
            move |base, token, tls| {
                api::delete_rule(base, token, tls, &id).map(|_| format!("Rule {name} deleted"))
            },
            cx,
        );
    }

    fn create_template_rule(&mut self, cx: &mut Context<Self>) {
        self.run_action(
            "Creating template rule…".to_string(),
            |base, token, tls| {
                api::create_rule(base, token, tls, &api::template_rule_body())
                    .map(|_| "Template rule created (login · LOGIN_FAILED, ≥5 in 10m)".to_string())
            },
            cx,
        );
    }

    fn open_rule_form(&mut self, cx: &mut Context<Self>) {
        let instances = self
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.instances.clone())
            .unwrap_or_default();
        self.form = Some(TextForm::new_rule(&instances));
        self.notice = None;
        self.open_picker = None;
        cx.notify();
    }

    fn edit_selected_instance(&mut self, cx: &mut Context<Self>) {
        let Some(instance) = self
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.instances.get(self.selected_index()))
            .cloned()
        else {
            return;
        };
        let Some(token) = self.token.clone() else {
            self.form = Some(TextForm::edit_server(&instance));
            self.set_notice(api::UNAUTHORIZED_MESSAGE, FAIL, cx);
            return;
        };
        let id = instance.id.clone();
        self.instance_detail_generation = self.instance_detail_generation.wrapping_add(1);
        let generation = self.instance_detail_generation;
        self.set_notice(format!("Loading instance {id}…"), ACCENT, cx);
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_instance_detail(&api_base, &token, &tls, &id) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.instance_detail_generation != generation {
                    return;
                }
                if this.view != View::Instances || this.form.is_some() {
                    return;
                }
                match result {
                    Ok(detail) => {
                        this.form = Some(TextForm::edit_server(&detail));
                        this.notice = None;
                        cx.notify();
                    }
                    Err(message) => {
                        this.form = Some(TextForm::edit_server(&instance));
                        this.set_notice(
                            format!("Could not load instance detail: {message}"),
                            FAIL,
                            cx,
                        );
                    }
                }
            });
        })
        .detach();
    }

    fn ask_prepare_os(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.snapshot.as_ref().and_then(|snapshot| {
            snapshot
                .instances
                .get(self.selected_index())
                .map(|instance| instance.id.clone())
        }) else {
            return;
        };
        self.set_notice(
            format!(
                "Download installer for {id}: press w for Windows or l for Linux · Esc cancels"
            ),
            ACCENT,
            cx,
        );
        self.pending_prepare = Some(id);
    }

    fn prepare_agent(&mut self, instance_id: String, os: &'static str, cx: &mut Context<Self>) {
        self.pending_prepare = None;
        self.run_action(
            format!("Downloading {os} installer for {instance_id}…"),
            move |base, token, tls| {
                let bytes = api::fetch_agent_installer(base, token, tls, &instance_id, os)?;
                let path = api::save_installer(&instance_id, os, &bytes)?;
                Ok(format!("Saved installer: {}", path.display()))
            },
            cx,
        );
    }

    fn on_form_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Keystroke {
            modifiers,
            key,
            key_char,
            ..
        } = &event.keystroke;
        let pressed = key.as_str();
        let primary = modifiers.control || modifiers.platform;
        match pressed {
            "escape" => {
                if self.form.as_ref().is_some_and(|form| !form.submitting) {
                    self.form = None;
                    cx.notify();
                }
                return;
            }
            "enter" if !event.is_held => {
                self.submit_form(cx);
                return;
            }
            _ => {}
        }
        let Some(form) = self.form.as_mut().filter(|form| !form.submitting) else {
            return;
        };
        let index = form.active;
        if primary && pressed.eq_ignore_ascii_case("v") {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                let line = text.lines().next().unwrap_or("").trim_end().to_string();
                match form.field_type(index) {
                    FieldType::Text => {
                        form.fields[index].value.push_str(&line);
                        form.error = None;
                        cx.notify();
                    }
                    FieldType::Choice => {
                        form.select_pasted_choice(index, line.trim());
                        form.error = None;
                        cx.notify();
                    }
                    _ => {}
                }
            }
            return;
        }
        if primary || modifiers.alt {
            return;
        }
        match pressed {
            "tab" if modifiers.shift => form.move_active(-1),
            "tab" | "down" => form.move_active(1),
            "up" => form.move_active(-1),
            "backspace" => {
                if form.field_type(index) != FieldType::Text {
                    return;
                }
                form.fields[index].value.pop();
                form.error = None;
            }
            "right" => form.cycle_choice(index, 1),
            "left" => form.cycle_choice(index, -1),
            "space" => match form.field_type(index) {
                FieldType::Text => {
                    form.fields[index].value.push(' ');
                    form.error = None;
                }
                FieldType::Choice => form.cycle_choice(index, 1),
                FieldType::Toggle => form.toggle(index),
                FieldType::Static => return,
            },
            _ => match key_char.as_deref() {
                Some(text) if !text.chars().any(char::is_control) => {
                    let mut changed = false;
                    for ch in text.chars() {
                        match form.field_type(index) {
                            FieldType::Text => {
                                form.fields[index].value.push(ch);
                                changed = true;
                            }
                            FieldType::Choice if ch == ' ' => {
                                form.cycle_choice(index, 1);
                                changed = true;
                            }
                            FieldType::Choice => {
                                form.select_choice_by_char(index, ch);
                                changed = true;
                            }
                            FieldType::Toggle => {
                                if ch == ' ' {
                                    form.toggle(index);
                                    changed = true;
                                }
                            }
                            FieldType::Static => {}
                        }
                    }
                    if !changed {
                        return;
                    }
                    form.error = None;
                }
                _ => return,
            },
        }
        cx.notify();
    }

    fn submit_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_mut().filter(|form| !form.submitting) else {
            return;
        };
        let mode = form.mode;
        let body = match mode {
            FormMode::AddServer | FormMode::EditServer => {
                let fields: [String; api::FORM_FIELD_COUNT] = std::array::from_fn(|index| {
                    form.fields
                        .get(index)
                        .map(|field| field.value.clone())
                        .unwrap_or_default()
                });
                let result = if mode == FormMode::EditServer {
                    api::instance_update_body(&fields)
                } else {
                    api::instance_body(&fields)
                };
                match result {
                    Ok(body) => body,
                    Err(message) => {
                        form.error = Some(message);
                        cx.notify();
                        return;
                    }
                }
            }
            FormMode::NewRule => {
                let draft = rule_draft_from_form(form);
                match api::rule_body(&draft) {
                    Ok(body) => body,
                    Err(message) => {
                        form.error = Some(message);
                        cx.notify();
                        return;
                    }
                }
            }
        };
        let Some(token) = self.token.clone() else {
            form.error = Some(api::UNAUTHORIZED_MESSAGE.to_string());
            cx.notify();
            return;
        };
        form.submitting = true;
        form.error = None;
        let name = form.fields[0].value.trim().to_string();
        let editing_id = form.editing_id.clone();
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    match mode {
                        FormMode::AddServer => api::create_instance(&api_base, &token, &tls, &body)
                            .map(|_| format!("Server {name} added")),
                        FormMode::EditServer => {
                            let id = editing_id.unwrap_or_default();
                            api::update_instance(&api_base, &token, &tls, &id, &body)
                                .map(|_| format!("Server {name} updated"))
                        }
                        FormMode::NewRule => api::create_rule(&api_base, &token, &tls, &body)
                            .map(|_| format!("Rule {name} created")),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(message) => {
                    this.form = None;
                    this.set_notice(message, OK, cx);
                    this.refresh(cx);
                }
                Err(message) => {
                    if let Some(form) = this.form.as_mut() {
                        form.submitting = false;
                        form.error = Some(message);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn filters_summary(&self) -> String {
        let mut parts = Vec::new();
        if let Some(category) = &self.filters.category {
            parts.push(format!("category={category}"));
        }
        let q = self.filters.q.trim();
        if !q.is_empty() {
            parts.push(format!("q=\"{q}\""));
        }
        if self.filters.range != RangePreset::All {
            parts.push(format!("window={}", self.filters.range.key()));
        }
        if let Some(instance) = &self.filters.instance {
            parts.push(format!("instance={instance}"));
        }
        if let Some(database) = &self.filters.database {
            parts.push(format!("database={database}"));
        }
        match self.filters.success {
            Some(true) => parts.push("outcome=success".to_string()),
            Some(false) => parts.push("outcome=failed".to_string()),
            None => {}
        }
        if parts.is_empty() {
            "none".to_string()
        } else {
            parts.join(" · ")
        }
    }

    fn scope_summary(&self) -> String {
        match (&self.filters.instance, &self.filters.database) {
            (Some(instance), Some(database)) => {
                format!("instance {instance} · database {database}")
            }
            (Some(instance), None) => format!("instance {instance} · all databases"),
            (None, _) => "all instances · all databases".to_string(),
        }
    }

    fn render_sidebar(&self, now: SystemTime, cx: &mut Context<Self>) -> Div {
        let mut nav: Vec<AnyElement> = Vec::new();
        for view in View::ALL {
            let active = self.view == view;
            let label = view.label();
            let shortcut = view.shortcut();
            let mut item = div()
                .id(SharedString::from(format!("nav-{}", view.index())))
                .flex()
                .items_center()
                .justify_between()
                .h(px(34.0))
                .px(px(12.0))
                .border_l_2()
                .border_color(if active { rgb(SEL_BAR) } else { rgb(BG2) })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.set_view(view, cx);
                }))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(if active {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if active { rgb(TEXT) } else { rgb(MUTED) })
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(FAINT))
                        .child(shortcut),
                );
            if active {
                item = item.bg(rgb(SEL_BG));
            } else {
                item = item.hover(|style| style.bg(rgb(BG3)));
            }
            nav.push(item.into_any_element());
        }

        div()
            .flex()
            .flex_none()
            .flex_col()
            .w(px(232.0))
            .h_full()
            .bg(rgb(BG2))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(div().flex().flex_col().py(px(8.0)).children(nav))
            .child(div().flex_1())
            .child(self.render_sidebar_footer(now, cx))
    }

    fn render_sidebar_footer(&self, now: SystemTime, cx: &mut Context<Self>) -> Div {
        let (dot_color, status) = if self.unauthorized {
            (FAIL, "unauthorized".to_string())
        } else if self.error.is_some() {
            (FAIL, "unreachable".to_string())
        } else if self.snapshot.is_some() {
            if self.loading {
                (WARN, "refreshing…".to_string())
            } else {
                (OK, "connected".to_string())
            }
        } else if self.loading {
            (WARN, "connecting…".to_string())
        } else {
            (FAINT, "idle".to_string())
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .px(px(16.0))
            .py(px(12.0))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_none()
                            .size(px(6.0))
                            .rounded_full()
                            .bg(rgb(dot_color)),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(TEXT))
                            .child(status),
                    ),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(MUTED))
                    .child(format::format_freshness(self.last_updated, now)),
            )
            .child(
                action_button("sidebar-refresh", "↻ Refresh (r)", TEXT)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(FAINT))
                    .truncate()
                    .child(self.api_base.clone()),
            )
    }

    fn render_main(&self, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let mut container = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .px(px(16.0))
            .pt(px(10.0))
            .pb(px(4.0));
        let form_for_view = self.form.as_ref().filter(|form| match form.mode {
            FormMode::AddServer | FormMode::EditServer => self.view == View::Instances,
            FormMode::NewRule => self.view == View::Alarms,
        });
        if let Some(form) = form_for_view {
            container = container.child(render_form(form, cx));
        } else if self.unauthorized {
            container = container.child(render_unauthorized_state(self.token.is_none()));
        } else if let Some(error) = &self.error {
            container = container.child(render_error_state(error));
        } else if let Some(snapshot) = &self.snapshot {
            container = container.child(match self.view {
                View::Audit => self.render_audit(snapshot, now, cx),
                View::Instances => self.render_instances(snapshot, now, cx),
                View::Databases => self.render_databases(snapshot, now, cx),
                View::Agents => self.render_agents(snapshot, now, cx),
                View::Alarms => self.render_alarms(snapshot, now, cx),
            });
        } else {
            container = container.child(render_loading_state(&self.api_base));
        }
        container
    }

    fn render_tab(
        &self,
        category_key: &'static str,
        label: &'static str,
        count: i64,
        active: bool,
        category: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let category_owned: Option<String> = category.map(str::to_string);
        let label = label.to_string();
        let count_text = format::format_count(count);
        let mut tab = div()
            .id(SharedString::from(format!("tab-{category_key}")))
            .flex()
            .items_center()
            .gap(px(5.0))
            .h(px(26.0))
            .px(px(8.0))
            .rounded_sm()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                let next = if active { None } else { category_owned.clone() };
                this.set_category(next, cx);
            }))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if active { rgb(TEXT) } else { rgb(MUTED) })
                    .child(label),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(if active { rgb(ACCENT) } else { rgb(FAINT) })
                    .child(count_text),
            );
        if active {
            tab = tab.bg(rgb(SEL_BG)).border_b_1().border_color(rgb(SEL_BAR));
        } else {
            tab = tab.hover(|style| style.bg(rgb(BG3)));
        }
        tab.into_any_element()
    }

    fn render_search_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let focused = self.search_focused;
        let text = if self.search_draft.is_empty() {
            if focused {
                "▏".to_string()
            } else {
                "search action, principal, host…".to_string()
            }
        } else if focused {
            format!("{}▏", self.search_draft)
        } else {
            self.search_draft.clone()
        };
        let color = if self.search_draft.is_empty() && !focused {
            FAINT
        } else {
            TEXT
        };
        let box_div = div()
            .id("audit-search")
            .flex()
            .items_center()
            .gap(px(6.0))
            .h(px(26.0))
            .w(px(280.0))
            .px(px(8.0))
            .border_1()
            .border_color(rgb(if focused { SEL_BAR } else { LINE2 }))
            .rounded_sm()
            .bg(rgb(if focused { SEL_BG } else { BG2 }))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.search_focused = true;
                this.open_picker = None;
                cx.notify();
            }))
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.5))
                    .text_color(rgb(if focused { ACCENT } else { FAINT }))
                    .child("/"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.0))
                    .text_color(rgb(color))
                    .child(text),
            )
            .hover(|style| style.border_color(rgb(SEL_BAR)).bg(rgb(BG3)));
        box_div.into_any_element()
    }

    fn render_filter_control(
        &self,
        id: &'static str,
        label: &'static str,
        value: String,
        picker: Picker,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.open_picker == Some(picker);
        let border = if open || active { SEL_BAR } else { LINE2 };
        let value_color = if active || open { TEXT } else { MUTED };
        let control = div()
            .id(SharedString::from(id))
            .flex()
            .items_center()
            .gap(px(5.0))
            .h(px(26.0))
            .px(px(8.0))
            .border_1()
            .border_color(rgb(border))
            .rounded_sm()
            .bg(rgb(if open { SEL_BG } else { BG2 }))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_picker(picker, cx);
            }))
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .text_color(rgb(FAINT))
                    .child(label),
            )
            .child(
                div()
                    .flex_none()
                    .max_w(px(170.0))
                    .truncate()
                    .text_size(px(11.0))
                    .text_color(rgb(value_color))
                    .child(value),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(9.0))
                    .text_color(rgb(FAINT))
                    .child("▾"),
            )
            .hover(|style| style.bg(rgb(BG3)).border_color(rgb(SEL_BAR)));
        control.into_any_element()
    }

    fn render_picker_panel(&self, picker: Picker, cx: &mut Context<Self>) -> Div {
        let options = self.picker_options(picker);
        let current = self.picker_current_value(picker);
        let count = options.len();
        let mut items: Vec<AnyElement> = Vec::new();
        for (index, option) in options.into_iter().enumerate() {
            let highlighted = index == self.picker_highlight;
            let selected = option.value == current;
            let value = option.value;
            let label = option.label;
            let item = div()
                .id(SharedString::from(format!("picker-option-{index}")))
                .flex()
                .items_center()
                .justify_between()
                .h(px(26.0))
                .px(px(10.0))
                .rounded_sm()
                .cursor_pointer()
                .text_size(px(11.0))
                .text_color(rgb(if selected { TEXT } else { MUTED }))
                .child(div().truncate().child(if selected {
                    format!("✓ {label}")
                } else {
                    label
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.apply_picker_value(picker, value.clone(), cx);
                }));
            let item = if highlighted {
                item.bg(rgb(SEL_BG)).border_l_2().border_color(rgb(SEL_BAR))
            } else {
                item.hover(|style| style.bg(rgb(BG3)))
            };
            items.push(item.into_any_element());
        }
        let title = match picker {
            Picker::Window => "window",
            Picker::Instance => "instance",
            Picker::Database => "database",
            Picker::Outcome => "outcome",
        };
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .mb(px(6.0))
            .p(px(6.0))
            .border_1()
            .border_color(rgb(SEL_BAR))
            .rounded_sm()
            .bg(rgb(BG2))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(4.0))
                    .pb(px(2.0))
                    .text_size(px(10.0))
                    .text_color(rgb(FAINT))
                    .child(format!(
                        "{title} · click an option or ↑↓ + Enter · Esc closes"
                    ))
                    .child(format!("{count} options")),
            )
            .child(
                div()
                    .id("picker-options")
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .max_h(px(220.0))
                    .overflow_y_scroll()
                    .children(items),
            )
    }

    fn render_pane_tab(
        &self,
        id: &'static str,
        label: &'static str,
        pane: AlarmPane,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = div()
            .id(SharedString::from(id))
            .flex()
            .items_center()
            .h(px(24.0))
            .px(px(10.0))
            .rounded_sm()
            .border_1()
            .border_color(rgb(if active { SEL_BAR } else { LINE2 }))
            .bg(rgb(if active { SEL_BG } else { BG3 }))
            .cursor_pointer()
            .text_size(px(11.0))
            .font_weight(if active {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_color(rgb(if active { TEXT } else { MUTED }))
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.alarm_pane = pane;
                this.confirm_delete = None;
                cx.notify();
            }))
            .hover(|style| style.bg(rgb(SEL_BG)).border_color(rgb(SEL_BAR)));
        tab.into_any_element()
    }

    fn render_audit(&self, snapshot: &Snapshot, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let overview = &snapshot.overview;
        let events = &snapshot.events;
        let selected = self.selected_index();
        let expanded = self.expanded_event.as_deref();

        let header = div()
            .flex()
            .items_baseline()
            .justify_between()
            .gap(px(12.0))
            .pb(px(6.0))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.0))
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEXT))
                            .child("AUDIT LOG"),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(MUTED))
                            .truncate()
                            .child(format!(
                                "{} · {}",
                                self.scope_summary(),
                                self.filters.range.label()
                            )),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.0))
                    .text_color(rgb(MUTED))
                    .child(format::format_showing(events.items.len(), events.total)),
            );

        let mut category_counts = div().flex().items_center().gap(px(8.0));
        for (category_key, _) in CATEGORIES {
            let count = overview
                .events_by_category
                .get(category_key)
                .copied()
                .unwrap_or(0);
            category_counts = category_counts.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_color(rgb(category_color(category_key)))
                            .child(category_key),
                    )
                    .child(
                        div()
                            .text_color(rgb(FAINT))
                            .child(format::format_count(count)),
                    ),
            );
        }
        let last_event = overview
            .last_event_at
            .as_deref()
            .map(|value| format::format_relative(value, now))
            .unwrap_or_else(|| "—".to_string());
        let overview_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(10.0))
            .gap_y(px(4.0))
            .pb(px(6.0))
            .text_size(px(11.0))
            .child(div().text_color(rgb(TEXT)).child(format!(
                "{} events",
                format::format_count(overview.event_count)
            )))
            .child(div().text_color(rgb(FAINT)).child("·"))
            .child(category_counts)
            .child(div().text_color(rgb(FAINT)).child("·"))
            .child(
                div()
                    .text_color(rgb(if overview.agents_online > 0 {
                        OK
                    } else {
                        MUTED
                    }))
                    .child(format!("agents {} online", overview.agents_online)),
            )
            .child(div().text_color(rgb(FAINT)).child("·"))
            .child(
                div()
                    .text_color(rgb(MUTED))
                    .child(format!("last event {last_event}")),
            );

        let instance_label = match &self.filters.instance {
            Some(instance) => instance.clone(),
            None => "all".to_string(),
        };
        let database_label = match &self.filters.database {
            Some(database) => database.clone(),
            None => "all".to_string(),
        };
        let outcome_label = match self.filters.success {
            Some(true) => "success",
            Some(false) => "failed",
            None => "any",
        };
        let filter_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .py(px(6.0))
            .child(self.render_search_box(cx))
            .child(self.render_filter_control(
                "filter-window",
                "window",
                self.filters.range.label().to_string(),
                Picker::Window,
                self.filters.range != RangePreset::All,
                cx,
            ))
            .child(self.render_filter_control(
                "filter-instance",
                "instance",
                instance_label,
                Picker::Instance,
                self.filters.instance.is_some(),
                cx,
            ))
            .child(self.render_filter_control(
                "filter-database",
                "database",
                database_label,
                Picker::Database,
                self.filters.database.is_some(),
                cx,
            ))
            .child(self.render_filter_control(
                "filter-outcome",
                "outcome",
                outcome_label.to_string(),
                Picker::Outcome,
                self.filters.success.is_some(),
                cx,
            ));

        let mut tabs: Vec<AnyElement> = Vec::new();
        let all_active = self.filters.category.is_none();
        tabs.push(self.render_tab("all", "All", overview.event_count, all_active, None, cx));
        for (category_key, label) in CATEGORIES {
            let active = self.filters.category.as_deref() == Some(category_key);
            let count = overview
                .events_by_category
                .get(category_key)
                .copied()
                .unwrap_or(0);
            tabs.push(self.render_tab(category_key, label, count, active, Some(category_key), cx));
        }
        let clear_button = action_button("clear-filters", "Clear filters", TEXT)
            .on_click(cx.listener(|this, _, _, cx| this.clear_filters(cx)));
        let tabs_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .py(px(6.0))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(4.0))
                    .children(tabs),
            )
            .child(clear_button);

        let selection_hint = match events.items.get(selected) {
            Some(event) if !events.items.is_empty() => {
                let mut hint = format!(
                    "selected {}/{} · {}",
                    selected + 1,
                    events.items.len(),
                    event.action
                );
                if self.expanded_event.is_some() {
                    hint.push_str(" · Enter collapses details · Esc closes");
                } else {
                    hint.push_str(" · Enter opens details");
                    if !self.filters.is_empty() {
                        hint.push_str(" · Esc clears filter");
                    }
                }
                hint
            }
            _ => String::new(),
        };
        let list_head = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .pt(px(6.0))
            .pb(px(4.0))
            .child(
                div()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(FAINT))
                    .child("EVENTS"),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(MUTED))
                    .truncate()
                    .child(selection_hint),
            );

        let table_head = div()
            .flex()
            .items_center()
            .h(px(28.0))
            .bg(rgb(BG2))
            .border_t_1()
            .border_b_1()
            .border_color(rgb(LINE))
            .child(header_bar())
            .child(header_gutter())
            .child(header_cell("TIME", Some(W_TIME)))
            .child(header_cell("INSTANCE", None))
            .child(header_cell("DATABASE", None))
            .child(header_cell("CATEGORY", Some(W_CAT)))
            .child(header_cell("ACTION", Some(W_ACTION)))
            .child(header_cell("PRINCIPAL", None))
            .child(header_cell("OUTCOME", Some(W_OUTCOME)))
            .child(header_cell("CLIENT HOST", Some(W_HOST)));

        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, event) in events.items.iter().enumerate() {
            let is_selected = index == selected;
            let is_expanded = expanded == Some(event.id.as_str());
            let row = selectable_row(format!("event-row-{}", event.id), is_selected)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.click_row(View::Audit, index, cx);
                }))
                .child(row_bar(is_selected))
                .child(row_gutter(is_selected))
                .child(cell_text(
                    &format::format_relative(&event.occurred_at, now),
                    MUTED,
                    Some(W_TIME),
                    false,
                    11.0,
                ))
                .child(cell_text(&event.instance_id, MUTED, None, false, 11.0))
                .child(match &event.database_name {
                    Some(database) => cell_text(database, MUTED, None, false, 11.0),
                    None => cell_text("server", FAINT, None, false, 11.0),
                })
                .child(category_cell(event, Some(W_CAT)))
                .child(cell_text(&event.action, TEXT, Some(W_ACTION), true, 11.0))
                .child(cell_text(&event.principal, TEXT, None, false, 11.0))
                .child(outcome_cell(event.success, Some(W_OUTCOME)))
                .child(cell_text(
                    event.client_host.as_deref().unwrap_or("—"),
                    FAINT,
                    Some(W_HOST),
                    false,
                    11.0,
                ));
            rows.push(row.into_any_element());
            if is_expanded {
                rows.push(render_event_detail(event, now).into_any_element());
            }
        }

        let mut scroll = div()
            .id("events-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Audit.index()]);
        if events.items.is_empty() {
            scroll = scroll.child(self.empty_events());
        } else {
            scroll = scroll.children(rows);
        }

        let mut root = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(overview_row)
            .child(filter_row);
        if let Some(picker) = self.open_picker {
            root = root.child(self.render_picker_panel(picker, cx));
        }
        root.child(tabs_row)
            .child(list_head)
            .child(table_head)
            .child(scroll)
    }

    fn empty_events(&self) -> Div {
        if self.filters.is_empty() {
            empty_state(
                "No events yet",
                "Events appear here once an agent reports audit activity.",
            )
        } else {
            empty_state(
                "No events match the current filters",
                "Click Clear filters or press Esc, or pick another filter.",
            )
        }
    }

    fn render_instances(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let instances = &snapshot.instances;
        let subtitle = match &self.filters.instance {
            Some(instance) => format!("{} registered · audit filter: {instance}", instances.len()),
            None => format!("{} registered", instances.len()),
        };
        let header = view_header(
            "INSTANCES",
            subtitle,
            "Click a row/Enter audit · click buttons or n add · e edit · p prepare",
        );
        let actions = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .pb(px(6.0))
            .child(
                action_button("instances-add", "+ Add server (n)", TEXT)
                    .on_click(cx.listener(|this, _, _, cx| this.open_add_server_form(cx))),
            )
            .child(
                action_button("instances-edit", "Edit selected (e)", TEXT)
                    .on_click(cx.listener(|this, _, _, cx| this.edit_selected_instance(cx))),
            )
            .child(
                action_button("instances-prepare", "Prepare agent (p)", TEXT)
                    .on_click(cx.listener(|this, _, _, cx| this.ask_prepare_os(cx))),
            );
        let table_head = table_head(&[
            ("INSTANCE", None),
            ("ENGINE", Some(78.0)),
            ("HOST:PORT", Some(136.0)),
            ("ENVIRONMENT", Some(90.0)),
            ("EVENTS", Some(64.0)),
            ("LAST EVENT", Some(98.0)),
            ("AGENT", Some(88.0)),
        ]);
        let selected = self.selected_index();
        let mut rows: Vec<AnyElement> = Vec::new();
        if instances.is_empty() {
            rows.push(
                empty_state(
                    "No instances registered yet",
                    "Instances appear here once a factory or agent enrolls them.",
                )
                .into_any_element(),
            );
        } else {
            for (index, instance) in instances.iter().enumerate() {
                let is_selected = index == selected;
                rows.push(
                    selectable_row(format!("instance-row-{}", instance.id), is_selected)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.click_row(View::Instances, index, cx);
                        }))
                        .child(row_bar(is_selected))
                        .child(row_gutter(is_selected))
                        .child(cell_text(&instance.id, TEXT, None, true, 11.0))
                        .child(cell_text(
                            non_empty(&instance.engine),
                            MUTED,
                            Some(78.0),
                            false,
                            11.0,
                        ))
                        .child(cell_text(
                            &host_label(instance),
                            MUTED,
                            Some(136.0),
                            false,
                            11.0,
                        ))
                        .child(cell_text(
                            non_empty(&instance.environment),
                            MUTED,
                            Some(90.0),
                            false,
                            11.0,
                        ))
                        .child(cell_text(
                            &format::format_count(instance.event_count),
                            FAINT,
                            Some(64.0),
                            false,
                            11.0,
                        ))
                        .child(cell_text(
                            &relative_or_dash(instance.last_event_at.as_deref(), now),
                            MUTED,
                            Some(98.0),
                            false,
                            11.0,
                        ))
                        .child(instance_status_cell(instance, now, Some(88.0)))
                        .into_any_element(),
                );
            }
        }
        let scroll = div()
            .id("instances-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Instances.index()])
            .children(rows);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(actions)
            .child(table_head)
            .child(scroll)
    }

    fn render_databases(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let databases = &snapshot.databases;
        let header = view_header(
            "DATABASES",
            format!("{} tracked", databases.len()),
            "Enter drills into audit log · Esc clears filter",
        );
        let table_head = table_head(&[
            ("INSTANCE", None),
            ("DATABASE", None),
            ("EVENTS", Some(90.0)),
            ("LAST EVENT", Some(120.0)),
        ]);
        let selected = self.selected_index();
        let mut rows: Vec<AnyElement> = Vec::new();
        if databases.is_empty() {
            rows.push(
                empty_state(
                    "No databases yet",
                    "Databases appear once agents report audit events.",
                )
                .into_any_element(),
            );
        } else {
            for (index, database) in databases.iter().enumerate() {
                let is_selected = index == selected;
                rows.push(
                    selectable_row(
                        format!(
                            "database-row-{}-{}",
                            database.instance_id, database.database_name
                        ),
                        is_selected,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.click_row(View::Databases, index, cx);
                    }))
                    .child(row_bar(is_selected))
                    .child(row_gutter(is_selected))
                    .child(cell_text(&database.instance_id, TEXT, None, true, 11.0))
                    .child(cell_text(&database.database_name, TEXT, None, false, 11.0))
                    .child(cell_text(
                        &format::format_count(database.event_count),
                        FAINT,
                        Some(90.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &relative_or_dash(database.last_event_at.as_deref(), now),
                        MUTED,
                        Some(120.0),
                        false,
                        11.0,
                    ))
                    .into_any_element(),
                );
            }
        }
        let scroll = div()
            .id("databases-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Databases.index()])
            .children(rows);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(table_head)
            .child(scroll)
    }

    fn render_agents(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let agents = &snapshot.agents;
        let online = agents.iter().filter(|agent| agent.online).count();
        let header = view_header(
            "AGENTS",
            format!("{} registered · {online} online", agents.len()),
            "Esc clears filter",
        );
        let table_head = table_head(&[
            ("AGENT", None),
            ("INSTANCE", None),
            ("STATUS", Some(100.0)),
            ("LAST SEEN", Some(120.0)),
            ("VERSION", Some(90.0)),
        ]);
        let selected = self.selected_index();
        let mut rows: Vec<AnyElement> = Vec::new();
        if agents.is_empty() {
            rows.push(
                empty_state(
                    "No agents connected yet",
                    "Agents appear here once an instance enrolls and reports a heartbeat.",
                )
                .into_any_element(),
            );
        } else {
            for (index, agent) in agents.iter().enumerate() {
                let is_selected = index == selected;
                rows.push(agent_row(agent, index, is_selected, now, cx));
            }
        }
        let scroll = div()
            .id("agents-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Agents.index()])
            .children(rows);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(table_head)
            .child(scroll)
    }

    fn render_alarms(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let alarms = &snapshot.alarms;
        let header = view_header(
            "ALARMS",
            format!(
                "{} active incidents · {} rules",
                alarms.incidents.len(),
                alarms.rules.len()
            ),
            "Click pane/buttons or Tab · n new rule · t template",
        );
        let in_incidents = self.alarm_pane == AlarmPane::Incidents;
        let sel_incident = self.selected[4].min(alarms.incidents.len().saturating_sub(1));
        let sel_rule = self.selected[5].min(alarms.rules.len().saturating_sub(1));
        let actions_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .pb(px(4.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(self.render_pane_tab(
                        "alarm-pane-incidents",
                        "Incidents (Tab)",
                        AlarmPane::Incidents,
                        in_incidents,
                        cx,
                    ))
                    .child(self.render_pane_tab(
                        "alarm-pane-rules",
                        "Rules (Tab)",
                        AlarmPane::Rules,
                        !in_incidents,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        action_button("alarms-new-rule", "+ New rule (n)", TEXT)
                            .on_click(cx.listener(|this, _, _, cx| this.open_rule_form(cx))),
                    )
                    .child(
                        action_button("alarms-template", "Template (t)", TEXT)
                            .on_click(cx.listener(|this, _, _, cx| this.create_template_rule(cx))),
                    ),
            );

        let mut incident_rows: Vec<AnyElement> = Vec::new();
        if alarms.incidents.is_empty() {
            incident_rows.push(
                empty_state("No open incidents", "Nothing needs attention.").into_any_element(),
            );
        }
        for (index, incident) in alarms.incidents.iter().enumerate() {
            let is_selected = in_incidents && index == sel_incident;
            let status_color = match incident.status.as_str() {
                "open" => FAIL,
                "ack" => WARN,
                _ => OK,
            };
            incident_rows.push(
                selectable_row(format!("incident-row-{}", incident.id), is_selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_alarm_row(AlarmPane::Incidents, index, cx);
                    }))
                    .child(row_bar(is_selected))
                    .child(row_gutter(is_selected))
                    .child(cell_text(&incident.rule_name, TEXT, None, true, 11.0))
                    .child(cell_text(&incident.group_key, MUTED, None, false, 11.0))
                    .child(cell_text(
                        &format::format_count(incident.event_count),
                        FAINT,
                        Some(64.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &relative_or_dash(incident.opened_at.as_deref(), now),
                        MUTED,
                        Some(98.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &relative_or_dash(incident.last_event_at.as_deref(), now),
                        MUTED,
                        Some(98.0),
                        false,
                        11.0,
                    ))
                    .child(status_cell(&incident.status, status_color, Some(88.0)))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .w(px(150.0))
                            .child(
                                action_button(
                                    SharedString::from(format!("incident-ack-{}", incident.id)),
                                    "ack (a)",
                                    OK,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.select_alarm_row(AlarmPane::Incidents, index, cx);
                                        this.incident_action("ack", cx);
                                    },
                                )),
                            )
                            .child(
                                action_button(
                                    SharedString::from(format!("incident-resolve-{}", incident.id)),
                                    "resolve (x)",
                                    ACCENT,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.select_alarm_row(AlarmPane::Incidents, index, cx);
                                        this.incident_action("resolve", cx);
                                    },
                                )),
                            ),
                    )
                    .into_any_element(),
            );
        }

        let mut rule_rows: Vec<AnyElement> = Vec::new();
        if alarms.rules.is_empty() {
            rule_rows.push(
                empty_state(
                    "No alarm rules",
                    "Click + New rule or press n, or use Template (t) for failed logins.",
                )
                .into_any_element(),
            );
        }
        for (index, rule) in alarms.rules.iter().enumerate() {
            let is_selected = !in_incidents && index == sel_rule;
            let pending_delete = self.confirm_delete.as_deref() == Some(rule.id.as_str());
            let group_by = if rule.group_by.is_empty() {
                "—".to_string()
            } else {
                rule.group_by.join(", ")
            };
            rule_rows.push(
                selectable_row(format!("rule-row-{}", rule.id), is_selected)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_alarm_row(AlarmPane::Rules, index, cx);
                    }))
                    .child(row_bar(is_selected))
                    .child(row_gutter(is_selected))
                    .child(cell_text(
                        &rule.name,
                        if pending_delete { WARN } else { TEXT },
                        None,
                        true,
                        11.0,
                    ))
                    .child(cell_text(&rule.filter.summary(), MUTED, None, false, 11.0))
                    .child(cell_text(&group_by, MUTED, None, false, 11.0))
                    .child(cell_text(
                        &format::format_threshold(rule.threshold, rule.window_seconds),
                        TEXT,
                        Some(100.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        non_empty(&rule.notify_channel),
                        MUTED,
                        Some(76.0),
                        false,
                        11.0,
                    ))
                    .child(if rule.enabled {
                        status_cell("enabled", OK, Some(88.0))
                    } else {
                        status_cell("disabled", FAINT, Some(88.0))
                    })
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .w(px(170.0))
                            .child(
                                action_button(
                                    SharedString::from(format!("rule-toggle-{}", rule.id)),
                                    if rule.enabled {
                                        "disable (e)"
                                    } else {
                                        "enable (e)"
                                    },
                                    TEXT,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.select_alarm_row(AlarmPane::Rules, index, cx);
                                        this.toggle_rule(cx);
                                    },
                                )),
                            )
                            .child(
                                action_button(
                                    SharedString::from(format!("rule-delete-{}", rule.id)),
                                    if pending_delete {
                                        "confirm delete"
                                    } else {
                                        "delete (d)"
                                    },
                                    if pending_delete { WARN } else { FAIL },
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.select_alarm_row(AlarmPane::Rules, index, cx);
                                        this.delete_rule(cx);
                                    },
                                )),
                            ),
                    )
                    .into_any_element(),
            );
        }

        let mut column = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(actions_row);
        if let Some(error) = &alarms.error {
            column = column.child(
                div()
                    .pb(px(6.0))
                    .text_size(px(11.0))
                    .text_color(rgb(FAIL))
                    .child(format!("Alarms unavailable: {error}")),
            );
        }
        column
            .child(section_label(
                "INCIDENTS (open + acknowledged)",
                in_incidents,
                "click or a ack · x resolve",
            ))
            .child(table_head(&[
                ("RULE", None),
                ("GROUP KEY", None),
                ("EVENTS", Some(64.0)),
                ("OPENED", Some(98.0)),
                ("LAST EVENT", Some(98.0)),
                ("STATUS", Some(88.0)),
                ("ACTIONS", Some(150.0)),
            ]))
            .child(
                div()
                    .id("incidents-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll[4])
                    .children(incident_rows),
            )
            .child(section_label(
                "RULES",
                !in_incidents,
                "click or e toggle · d delete (twice) · n new rule · t template",
            ))
            .child(table_head(&[
                ("NAME", None),
                ("FILTER", None),
                ("GROUP BY", None),
                ("THRESHOLD", Some(100.0)),
                ("CHANNEL", Some(76.0)),
                ("ENABLED", Some(88.0)),
                ("ACTIONS", Some(170.0)),
            ]))
            .child(
                div()
                    .id("rules-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll[5])
                    .children(rule_rows),
            )
    }

    fn render_notice(&self, cx: &mut Context<Self>) -> Option<Div> {
        if let Some(instance_id) = &self.pending_prepare {
            let windows_id = instance_id.clone();
            let linux_id = instance_id.clone();
            let color = self
                .notice
                .as_ref()
                .map(|notice| notice.color)
                .unwrap_or(ACCENT);
            return Some(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(4.0))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .text_size(px(11.0))
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(color))
                            .child(format!("Download installer for {instance_id}:")),
                    )
                    .child(
                        action_button("prepare-windows", "Windows (w)", TEXT).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.prepare_agent(windows_id.clone(), "windows", cx);
                            }),
                        ),
                    )
                    .child(
                        action_button("prepare-linux", "Linux (l)", TEXT).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.prepare_agent(linux_id.clone(), "linux", cx);
                            },
                        )),
                    )
                    .child(
                        action_button("prepare-cancel", "Cancel (Esc)", MUTED).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.pending_prepare = None;
                                this.notice = None;
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }
        self.notice.as_ref().map(|notice| {
            div()
                .flex_none()
                .px(px(16.0))
                .py(px(4.0))
                .border_t_1()
                .border_color(rgb(LINE))
                .text_size(px(11.0))
                .text_color(rgb(notice.color))
                .truncate()
                .child(notice.text.clone())
        })
    }

    fn key_hints(&self) -> &'static str {
        if self.form.is_some() {
            return "type/space/click edit · Tab/↑↓ field · Enter/click Save · Esc/click Cancel";
        }
        match self.view {
            View::Audit | View::Databases | View::Agents => {
                "click or j/k select · Enter details · / search · 1-5 views · r refresh · q quit"
            }
            View::Instances => {
                "click or j/k select · Enter audit · click buttons or n add · e edit · p prepare · 1-5 · q quit"
            }
            View::Alarms => {
                "click or j/k select · Tab pane · click/ a ack · x resolve · e toggle · d delete · n new rule · t template · q quit"
            }
        }
    }

    fn render_status_bar(&self) -> Div {
        let view = self.view.label().to_lowercase();
        let filters = self.filters_summary();
        let len = self.current_len();
        let row = if len == 0 {
            "row 0/0".to_string()
        } else {
            format!("row {}/{}", self.selected_index() + 1, len)
        };
        let left = format!("view: {view} · filters: {filters} · {row}");
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .h(px(26.0))
            .px(px(16.0))
            .bg(rgb(BG2))
            .border_t_1()
            .border_color(rgb(LINE2))
            .text_size(px(10.5))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(MUTED))
                    .child(left),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(MUTED))
                    .child(self.key_hints()),
            )
    }
}

impl Render for ControlPlane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Utc::now();
        let system_now = SystemTime::now();
        let bar = titlebar::titlebar("SQL Audit · control plane", true, window, |window, _| {
            window.remove_window()
        });
        let body = div()
            .id("root")
            .key_context("sql-audit")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    if this.search_focused {
                        this.search_focused = false;
                        cx.notify();
                    }
                }),
            )
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family(MONO)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .child(bar)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_sidebar(system_now, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(self.render_main(now, cx))
                            .children(self.render_notice(cx))
                            .child(self.render_status_bar()),
                    ),
            );
        titlebar::frame(window, body)
    }
}

fn toggled_event_expansion(current: Option<&str>, target: &str) -> Option<String> {
    if current == Some(target) {
        None
    } else {
        Some(target.to_string())
    }
}

fn event_row_child_index(
    row_index: usize,
    expanded_row: Option<usize>,
    header_children: usize,
) -> usize {
    header_children
        + match expanded_row {
            Some(expanded) if expanded < row_index => row_index + 1,
            _ => row_index,
        }
}

fn event_detail_child_index(row_index: usize, header_children: usize) -> usize {
    header_children + row_index + 1
}

fn category_color(category: &str) -> u32 {
    match category {
        "login" => LOGIN,
        "ddl" => DDL,
        "dml" => DML,
        "permission" => PERMISSION,
        "admin" => ADMIN,
        _ => MUTED,
    }
}

fn sized_cell(cell: Div, width: Option<f32>) -> Div {
    match width {
        Some(width) => cell.flex_none().w(px(width)),
        None => cell.flex_1().min_w_0(),
    }
}

fn action_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    color: u32,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .justify_center()
        .h(px(22.0))
        .px(px(8.0))
        .rounded_sm()
        .border_1()
        .border_color(rgb(LINE2))
        .bg(rgb(BG3))
        .cursor_pointer()
        .text_size(px(10.5))
        .text_color(rgb(color))
        .child(label.into())
        .hover(|style| style.bg(rgb(SEL_BG)).border_color(rgb(SEL_BAR)))
}

fn header_bar() -> Div {
    div().flex_none().w(px(W_BAR))
}

fn header_gutter() -> Div {
    div().flex_none().w(px(W_GUTTER))
}

fn header_cell(label: &str, width: Option<f32>) -> Div {
    let cell = div()
        .px(px(6.0))
        .truncate()
        .text_size(px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(FAINT))
        .child(label.to_string());
    sized_cell(cell, width)
}

fn table_head(columns: &[(&str, Option<f32>)]) -> Div {
    let mut head = div()
        .flex()
        .items_center()
        .h(px(28.0))
        .bg(rgb(BG2))
        .border_t_1()
        .border_b_1()
        .border_color(rgb(LINE))
        .child(header_bar())
        .child(header_gutter());
    for (label, width) in columns {
        head = head.child(header_cell(label, *width));
    }
    head
}

fn selectable_row(id: String, selected: bool) -> Stateful<Div> {
    let row = div()
        .id(SharedString::from(id))
        .flex()
        .items_center()
        .h(px(28.0))
        .border_b_1()
        .border_color(rgb(LINE))
        .cursor_pointer();
    if selected {
        row.bg(rgb(SEL_BG))
    } else {
        row.hover(|style| style.bg(rgb(BG3)))
    }
}

fn row_bar(selected: bool) -> Div {
    div()
        .flex_none()
        .w(px(W_BAR))
        .h(px(27.0))
        .bg(rgb(if selected { SEL_BAR } else { BG }))
}

fn row_gutter(selected: bool) -> Div {
    div()
        .flex_none()
        .w(px(W_GUTTER))
        .h(px(28.0))
        .flex()
        .items_center()
        .pl(px(4.0))
        .text_size(px(11.0))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(SEL_BAR))
        .child(if selected { "›" } else { "" })
}

fn cell_text(text: &str, color: u32, width: Option<f32>, bold: bool, size: f32) -> Div {
    let cell = div()
        .px(px(6.0))
        .truncate()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(text.to_string());
    let cell = if bold {
        cell.font_weight(FontWeight::SEMIBOLD)
    } else {
        cell
    };
    sized_cell(cell, width)
}

fn category_cell(event: &Event, width: Option<f32>) -> Div {
    let color = category_color(&event.category);
    let cell = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(6.0))
        .overflow_hidden()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .child(
            div()
                .flex_none()
                .size(px(5.0))
                .rounded_full()
                .bg(rgb(color)),
        )
        .child(div().truncate().child(event.category.to_uppercase()));
    sized_cell(cell, width)
}

fn outcome_cell(success: bool, width: Option<f32>) -> Div {
    let (glyph, label, color) = if success {
        ("✓", "success", OK)
    } else {
        ("✗", "failed", FAIL)
    };
    let cell = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(6.0))
        .overflow_hidden()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .child(glyph.to_string())
        .child(label.to_string());
    sized_cell(cell, width)
}

fn status_cell(label: &str, color: u32, width: Option<f32>) -> Div {
    let cell = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(6.0))
        .overflow_hidden()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color))
        .child(
            div()
                .flex_none()
                .size(px(5.0))
                .rounded_full()
                .bg(rgb(color)),
        )
        .child(label.to_string());
    sized_cell(cell, width)
}

fn fact_item(label: &str, value: &str, color: u32) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .flex_1()
        .min_w_0()
        .child(
            div()
                .text_size(px(9.5))
                .text_color(rgb(FAINT))
                .child(label.to_uppercase()),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(color))
                .whitespace_normal()
                .child(value.to_string()),
        )
}

fn render_event_detail(event: &Event, now: DateTime<Utc>) -> Div {
    let occurred = format!(
        "{} · {}",
        format::format_exact(&event.occurred_at),
        format::format_relative(&event.occurred_at, now)
    );
    let outcome_color = if event.success { OK } else { FAIL };
    let facts: Vec<(&str, String, u32)> = vec![
        ("id", event.id.clone(), TEXT),
        ("occurred_at", occurred, TEXT),
        (
            "received_at",
            format::format_exact(&event.received_at),
            TEXT,
        ),
        ("instance_id", event.instance_id.clone(), TEXT),
        (
            "database_name",
            event
                .database_name
                .clone()
                .unwrap_or_else(|| "server level".to_string()),
            TEXT,
        ),
        ("engine", event.engine.clone(), TEXT),
        (
            "category",
            event.category.clone(),
            category_color(&event.category),
        ),
        ("action", event.action.clone(), TEXT),
        ("principal", event.principal.clone(), TEXT),
        (
            "outcome",
            if event.success {
                "success".to_string()
            } else {
                "failed".to_string()
            },
            outcome_color,
        ),
        ("severity", event.severity.clone(), TEXT),
        (
            "client_host",
            event.client_host.clone().unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        (
            "object_name",
            event.object_name.clone().unwrap_or_else(|| "—".to_string()),
            TEXT,
        ),
        ("session_id", event.session_id.clone(), TEXT),
        ("sequence_no", event.sequence_no.to_string(), TEXT),
    ];

    let mut fact_rows: Vec<AnyElement> = Vec::new();
    for chunk in facts.chunks(3) {
        let mut row = div().flex().items_start().gap(px(16.0)).w_full();
        for (label, value, color) in chunk {
            row = row.child(fact_item(label, value, *color));
        }
        for _ in chunk.len()..3 {
            row = row.child(div().flex_1().min_w_0());
        }
        fact_rows.push(row.into_any_element());
    }

    let raw = format::pretty_raw_json(&event.raw);
    let raw_text = if raw.is_empty() {
        "{}".to_string()
    } else {
        raw
    };
    let raw_block = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .flex_1()
        .min_w_0()
        .child(
            div()
                .text_size(px(9.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(FAINT))
                .child("RAW PAYLOAD"),
        )
        .child(
            div()
                .id(SharedString::from(format!("raw-{}", event.id)))
                .max_h(px(196.0))
                .overflow_y_scroll()
                .bg(rgb(BG))
                .border_1()
                .border_color(rgb(LINE))
                .rounded_sm()
                .p(px(8.0))
                .text_size(px(10.5))
                .text_color(rgb(0xc4d0dc))
                .whitespace_nowrap()
                .child(raw_text),
        );

    div()
        .flex()
        .bg(rgb(BG2))
        .border_b_1()
        .border_color(rgb(LINE2))
        .child(div().flex_none().w(px(W_BAR)).bg(rgb(SEL_BAR)))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .items_start()
                .gap(px(20.0))
                .px(px(14.0))
                .py(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(8.0))
                        .children(fact_rows),
                )
                .child(raw_block),
        )
}

fn agent_row(
    agent: &Agent,
    index: usize,
    is_selected: bool,
    now: DateTime<Utc>,
    cx: &mut Context<ControlPlane>,
) -> AnyElement {
    selectable_row(format!("agent-row-{}", agent.id), is_selected)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.select_row(View::Agents, index, cx);
        }))
        .child(row_bar(is_selected))
        .child(row_gutter(is_selected))
        .child(cell_text(&agent.id, TEXT, None, true, 11.0))
        .child(cell_text(
            non_empty(&agent.instance_id),
            MUTED,
            None,
            false,
            11.0,
        ))
        .child(status_cell(
            if agent.online { "online" } else { "offline" },
            if agent.online { OK } else { FAIL },
            Some(100.0),
        ))
        .child(cell_text(
            &relative_or_dash(agent.last_seen_at.as_deref(), now),
            MUTED,
            Some(120.0),
            false,
            11.0,
        ))
        .child(cell_text(
            non_empty(&agent.version),
            MUTED,
            Some(90.0),
            false,
            11.0,
        ))
        .into_any_element()
}

fn instance_status_cell(instance: &Instance, now: DateTime<Utc>, width: Option<f32>) -> Div {
    let last_seen = instance.agent_last_seen_at.as_deref();
    if last_seen.is_none() {
        return status_cell("no agent", FAINT, width);
    }
    if format::is_online(last_seen, now) {
        status_cell("online", OK, width)
    } else {
        status_cell("offline", FAIL, width)
    }
}

fn host_label(instance: &Instance) -> String {
    if instance.host.is_empty() {
        "—".to_string()
    } else if instance.port > 0 {
        format!("{}:{}", instance.host, instance.port)
    } else {
        instance.host.clone()
    }
}

fn non_empty(value: &str) -> &str {
    if value.is_empty() {
        "—"
    } else {
        value
    }
}

fn relative_or_dash(value: Option<&str>, now: DateTime<Utc>) -> String {
    match value {
        Some(value) if !value.is_empty() => format::format_relative(value, now),
        _ => "—".to_string(),
    }
}

fn view_header(title: &str, subtitle: String, hint: &str) -> Div {
    div()
        .flex()
        .items_baseline()
        .justify_between()
        .gap(px(12.0))
        .pb(px(8.0))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(8.0))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(TEXT))
                        .child(title.to_string()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(MUTED))
                        .truncate()
                        .child(subtitle),
                ),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(10.5))
                .text_color(rgb(FAINT))
                .child(hint.to_string()),
        )
}

fn section_label(title: &str, active: bool, hint: &str) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .pt(px(8.0))
        .pb(px(4.0))
        .child(
            div()
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(if active { ACCENT } else { FAINT }))
                .child(if active {
                    format!("› {title}")
                } else {
                    title.to_string()
                }),
        )
        .child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(MUTED))
                .truncate()
                .child(if active { hint } else { "" }.to_string()),
        )
}

fn rule_draft_from_form(form: &TextForm) -> api::RuleDraft {
    let mut group_by = Vec::new();
    for (offset, field) in api::GROUP_BY_FIELDS.iter().enumerate() {
        if form.fields[RULE_GROUP_BY_START + offset].value == "1" {
            group_by.push((*field).to_string());
        }
    }
    api::RuleDraft {
        name: form.fields[0].value.clone(),
        category: form.fields[1].value.clone(),
        action: form.fields[2].value.clone(),
        outcome: form.fields[3].value.clone(),
        instance: form.fields[4].value.clone(),
        database: form.fields[5].value.clone(),
        group_by,
        threshold: form.fields[RULE_THRESHOLD_FIELD].value.clone(),
        window_minutes: form.fields[RULE_WINDOW_FIELD].value.clone(),
        channel: form.fields[RULE_CHANNEL_FIELD].value.clone(),
        target: form.fields[RULE_TARGET_FIELD].value.clone(),
    }
}

fn render_form(form: &TextForm, cx: &mut Context<ControlPlane>) -> Div {
    let mut rows: Vec<AnyElement> = Vec::new();
    for (index, field) in form.fields.iter().enumerate() {
        if !form.is_visible(index) {
            continue;
        }
        let active = index == form.active && form.is_navigable(index);
        let navigable = form.is_navigable(index);
        let cursor = if active { "▏" } else { "" };
        let (value, value_color) = match &field.kind {
            FieldKind::Text {
                secret,
                placeholder,
            } => {
                let raw = if *secret {
                    "•".repeat(field.value.chars().count())
                } else {
                    field.value.clone()
                };
                if raw.is_empty() {
                    match placeholder {
                        Some(text) => (format!("{text}{cursor}"), FAINT),
                        None => (cursor.to_string(), TEXT),
                    }
                } else {
                    (format!("{raw}{cursor}"), TEXT)
                }
            }
            FieldKind::Choice { .. } => (format!("‹ {} ›{cursor}", field.value), TEXT),
            FieldKind::Toggle => {
                let on = field.value == "1";
                (
                    format!(
                        "{} {}{cursor}",
                        if on { "[x]" } else { "[ ]" },
                        if on { "on" } else { "off" }
                    ),
                    if on { OK } else { MUTED },
                )
            }
            FieldKind::Static => (field.value.clone(), MUTED),
        };
        let mut row = div()
            .id(SharedString::from(format!("form-field-{index}")))
            .flex()
            .items_center()
            .h(px(30.0))
            .border_b_1()
            .border_color(rgb(LINE))
            .bg(rgb(if active { SEL_BG } else { BG }))
            .child(
                div()
                    .flex_none()
                    .w(px(W_BAR))
                    .h(px(29.0))
                    .bg(rgb(if active { SEL_BAR } else { BG })),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(220.0))
                    .px(px(10.0))
                    .text_size(px(11.0))
                    .text_color(rgb(if active { TEXT } else { MUTED }))
                    .child(field.label.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(rgb(value_color))
                    .child(value),
            );
        if navigable {
            row = row
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    let Some(form) = this.form.as_mut().filter(|form| !form.submitting) else {
                        return;
                    };
                    if !form.is_navigable(index) {
                        return;
                    }
                    form.active = index;
                    match form.field_type(index) {
                        FieldType::Choice => form.cycle_choice(index, 1),
                        FieldType::Toggle => form.toggle(index),
                        _ => {}
                    }
                    form.error = None;
                    cx.notify();
                }));
            if !active {
                row = row.hover(|style| style.bg(rgb(BG3)));
            }
        }
        rows.push(row.into_any_element());
    }
    let status = if form.submitting {
        let text = match form.mode {
            FormMode::AddServer => "Adding server…",
            FormMode::EditServer => "Saving changes…",
            FormMode::NewRule => "Creating rule…",
        };
        Some((text.to_string(), ACCENT))
    } else {
        form.error.clone().map(|error| (error, FAIL))
    };
    let (title, subtitle, footer) = match form.mode {
        FormMode::AddServer => (
            "ADD SERVER",
            "register a SQL Server instance".to_string(),
            "After adding, select the server and click Prepare agent or press p.",
        ),
        FormMode::EditServer => (
            "EDIT SERVER",
            format!("update {}", form.editing_id.as_deref().unwrap_or_default()),
            "Password blank keeps the current password.",
        ),
        FormMode::NewRule => (
            "NEW ALARM RULE",
            "create a recurrence alarm rule".to_string(),
            "Click a field or use Space to cycle choices/toggles. Blank filter matches every event.",
        ),
    };
    let save_label = match form.mode {
        FormMode::AddServer => "Save server",
        FormMode::EditServer => "Save changes",
        FormMode::NewRule => "Create rule",
    };
    let save_button = action_button("form-save", save_label, OK)
        .on_click(cx.listener(|this, _, _, cx| this.submit_form(cx)));
    let cancel_button =
        action_button("form-cancel", "Cancel", MUTED).on_click(cx.listener(|this, _, _, cx| {
            if this.form.as_ref().is_some_and(|form| !form.submitting) {
                this.form = None;
                cx.notify();
            }
        }));
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .max_w(px(760.0))
        .child(view_header(
            title,
            subtitle,
            "Click a field or Space cycles choice/toggle · Enter/click Save · Esc/click Cancel",
        ))
        .child(div().flex().flex_col().children(rows))
        .children(status.map(|(text, color)| {
            div()
                .pt(px(8.0))
                .text_size(px(11.0))
                .text_color(rgb(color))
                .child(text)
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .pt(px(10.0))
                .child(save_button)
                .child(cancel_button)
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(FAINT))
                        .child(footer),
                ),
        )
}

fn empty_state(title: &str, detail: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .py(px(44.0))
        .w_full()
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(TEXT))
                .child(title.to_string()),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(MUTED))
                .child(detail.to_string()),
        )
}

fn unauthorized_lines(no_token: bool, searched: &[String]) -> Vec<String> {
    let mut lines = Vec::new();
    if no_token {
        let paths = if searched.is_empty() {
            api::DEFAULT_TOKEN_FILE.to_string()
        } else {
            searched.join(", ")
        };
        lines.push(format!("Tokens searched: {paths}"));
        lines.push(
            "Is the control plane service running? (sc query SqlAuditPlatformControl)".to_string(),
        );
    }
    lines.push("Press r to retry.".to_string());
    lines
}

fn render_unauthorized_state(no_token: bool) -> Div {
    let searched = if no_token {
        api::token_search_paths()
    } else {
        Vec::new()
    };
    let mut state = div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .px(px(16.0))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(FAIL))
                .text_center()
                .child(api::UNAUTHORIZED_MESSAGE),
        );
    for line in unauthorized_lines(no_token, &searched) {
        state = state.child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(MUTED))
                .text_center()
                .child(line),
        );
    }
    state
}

fn render_error_state(error: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .px(px(16.0))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(FAIL))
                .text_center()
                .child(error.to_string()),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(MUTED))
                .text_center()
                .child("Press r to retry."),
        )
}

fn render_loading_state(api_base: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(TEXT))
                .child("Loading audit data…"),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(FAINT))
                .child(format!("from {api_base}")),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggled_event_expansion_opens_switches_and_collapses() {
        assert_eq!(toggled_event_expansion(None, "a"), Some("a".to_string()));
        assert_eq!(
            toggled_event_expansion(Some("a"), "b"),
            Some("b".to_string())
        );
        assert_eq!(toggled_event_expansion(Some("a"), "a"), None);
    }

    #[test]
    fn event_row_child_index_accounts_for_expanded_detail_and_headers() {
        assert_eq!(event_row_child_index(4, None, 0), 4);
        assert_eq!(event_row_child_index(4, Some(4), 0), 4);
        assert_eq!(event_row_child_index(4, Some(2), 0), 5);
        assert_eq!(event_row_child_index(0, Some(2), 0), 0);
        assert_eq!(event_row_child_index(4, Some(2), 2), 7);
    }

    #[test]
    fn event_detail_child_index_accounts_for_headers() {
        assert_eq!(event_detail_child_index(0, 0), 1);
        assert_eq!(event_detail_child_index(4, 0), 5);
        assert_eq!(event_detail_child_index(4, 2), 7);
    }

    fn sample_instance() -> Instance {
        Instance {
            id: "sql-01".to_string(),
            name: "SQL 01".to_string(),
            engine: "sqlserver".to_string(),
            host: "db01.example".to_string(),
            port: 1433,
            environment: "prod".to_string(),
            sql_username: "sa".to_string(),
            audit_path: "D:\\SqlAudit".to_string(),
            sql_auth: "sql".to_string(),
            categories: vec!["login".to_string(), "ddl".to_string()],
            event_count: 0,
            last_event_at: None,
            agent_status: None,
            agent_last_seen_at: None,
        }
    }

    #[test]
    fn edit_server_form_prefills_snapshot_and_keeps_password_blank() {
        let form = TextForm::edit_server(&sample_instance());
        assert_eq!(form.mode, FormMode::EditServer);
        assert_eq!(form.editing_id.as_deref(), Some("sql-01"));
        assert_eq!(form.fields[0].value, "SQL 01");
        assert_eq!(form.fields[1].value, "sql-01");
        assert_eq!(form.fields[1].field_type(), FieldType::Static);
        assert_eq!(form.fields[2].value, "db01.example");
        assert_eq!(form.fields[3].value, "1433");
        assert_eq!(form.fields[4].value, "prod");
        assert_eq!(form.fields[5].value, "sql");
        assert_eq!(form.fields[6].value, "sa");
        assert_eq!(form.fields[7].value, "");
        match &form.fields[7].kind {
            FieldKind::Text {
                secret: true,
                placeholder: Some("leave blank to keep current"),
            } => {}
            _ => panic!("password field must be a secret with the keep-current placeholder"),
        }
        assert_eq!(form.fields[8].value, "D:\\SqlAudit");
        assert_eq!(form.fields[9].value, "login,ddl");
        assert!(!form.is_navigable(1), "static id field is skipped by Tab");
    }

    #[test]
    fn new_rule_form_reveals_target_for_webhook_and_collects_payload() {
        let mut form = TextForm::new_rule(&[sample_instance()]);
        assert!(!form.is_visible(RULE_TARGET_FIELD));
        assert_eq!(form.fields[4].value, "any");
        form.fields[4].value = "sql-01".to_string();
        form.fields[0].value = "Burst".to_string();
        form.fields[1].value = "login".to_string();
        form.fields[2].value = "LOGIN_FAILED".to_string();
        form.fields[3].value = "failed".to_string();
        form.fields[5].value = "Billing".to_string();
        form.toggle(RULE_GROUP_BY_START);
        form.toggle(RULE_GROUP_BY_START + 1);
        form.fields[RULE_CHANNEL_FIELD].value = "webhook".to_string();
        assert!(form.is_visible(RULE_TARGET_FIELD));
        form.fields[RULE_TARGET_FIELD].value = "https://hook.example/x".to_string();
        let body = api::rule_body(&rule_draft_from_form(&form)).unwrap();
        assert_eq!(body["name"], "Burst");
        assert_eq!(body["filter"]["category"], "login");
        assert_eq!(body["filter"]["action"], "LOGIN_FAILED");
        assert_eq!(body["filter"]["success"], false);
        assert_eq!(body["filter"]["instance"], "sql-01");
        assert_eq!(body["filter"]["database"], "Billing");
        assert_eq!(
            body["group_by"],
            serde_json::json!(["principal", "instance_id"])
        );
        assert_eq!(body["window_seconds"], 600);
        assert_eq!(body["notify_channel"], "webhook");
        assert_eq!(body["notify_target"], "https://hook.example/x");
    }

    #[test]
    fn form_navigation_skips_static_and_hidden_fields() {
        let mut form = TextForm::new_rule(&[sample_instance()]);
        form.active = RULE_CHANNEL_FIELD;
        form.move_active(1);
        assert_eq!(form.active, 0, "hidden webhook target is skipped");
        form.move_active(-1);
        assert_eq!(form.active, RULE_CHANNEL_FIELD);
        form.fields[RULE_CHANNEL_FIELD].value = "webhook".to_string();
        form.move_active(1);
        assert_eq!(form.active, RULE_TARGET_FIELD);

        let mut edit = TextForm::edit_server(&sample_instance());
        edit.active = 0;
        edit.move_active(1);
        assert_eq!(edit.active, 2, "static id field is skipped");
    }

    #[test]
    fn unauthorized_lines_report_searched_tokens_and_service_hint() {
        let searched = vec![
            "controld-data/admin.token".to_string(),
            "C:\\ProgramData\\SQL Audit Platform\\admin.token".to_string(),
        ];
        assert_eq!(
            unauthorized_lines(true, &searched),
            vec![
                "Tokens searched: controld-data/admin.token, C:\\ProgramData\\SQL Audit Platform\\admin.token",
                "Is the control plane service running? (sc query SqlAuditPlatformControl)",
                "Press r to retry.",
            ]
        );
        assert_eq!(
            unauthorized_lines(false, &searched),
            vec!["Press r to retry."]
        );
    }
}
