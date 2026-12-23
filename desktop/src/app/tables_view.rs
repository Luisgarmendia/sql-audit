//! Bases de datos / tablas view: inventory database list, tables of the open
//! database, follow forms and the per-table summary panel.

use super::*;
use crate::api::{
    Database, FollowedSummary, InventoryColumn, InventoryDatabase, InventoryTable, TableRange,
    TableSummary,
};
use crate::text_edit::EditState;
use std::collections::BTreeMap;

pub(super) const FOLLOW_ACTIONS: [&str; 4] = api::FOLLOW_ACTION_NAMES;
pub(super) const FOLLOW_LABEL_FIELD: usize = 4;
pub(super) const PENDING_HINT: &str = "Aplique el script para el DBA y espere eventos";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TablesKeyScope {
    FollowForm,
    DatabaseSearch,
    TableSearch,
    DatabaseList,
    TableList,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OpenDatabase {
    pub instance_id: String,
    pub database_name: String,
}

/// Merged view row of the Bases de datos list: inventory snapshot plus
/// event-only databases marked as having no inventory yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DatabaseRow {
    pub instance_id: String,
    pub database_name: String,
    pub tables: Option<i64>,
    pub columns: Option<i64>,
    pub updated_at: Option<String>,
    pub event_count: i64,
    pub last_event_at: Option<String>,
    pub in_inventory: bool,
    /// Empty from an older server, or for a database known only by events.
    pub status: String,
    pub reported_at: Option<String>,
}

impl DatabaseRow {
    pub(super) fn matches(&self, filter: &str) -> bool {
        let haystack = format!(
            "{} {} {}",
            self.instance_id,
            self.database_name,
            if self.in_inventory {
                "inventario"
            } else {
                "sin inventario"
            }
        );
        matches_filter(&haystack, filter)
    }
}

/// State of a listed database as the server reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DatabaseState {
    Read,
    NoPermission,
    Offline,
    System,
    Error,
    NotReported,
}

/// The groups the header counts and the list filters by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StateGroup {
    Read,
    NotReadable,
    System,
    NotReported,
}

impl DatabaseState {
    /// `None` for an empty status; a reason this console does not know is
    /// an error.
    pub(super) fn from_status(status: &str) -> Option<Self> {
        Some(match status {
            "" => return None,
            "read" => Self::Read,
            "no_permission" => Self::NoPermission,
            "offline" => Self::Offline,
            "system" => Self::System,
            "unknown" => Self::NotReported,
            _ => Self::Error,
        })
    }

    pub(super) fn group(self) -> StateGroup {
        match self {
            Self::Read => StateGroup::Read,
            Self::NoPermission | Self::Offline | Self::Error => StateGroup::NotReadable,
            Self::System => StateGroup::System,
            Self::NotReported => StateGroup::NotReported,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Read => "leída",
            Self::NoPermission => "sin permiso",
            Self::Offline => "fuera de línea",
            Self::System => "de sistema",
            Self::Error => "con error",
            Self::NotReported => "sin informar",
        }
    }

    pub(super) fn guidance(self) -> &'static str {
        match self {
            Self::Read => "",
            Self::NoPermission => "El agente no puede entrar en esta base. Ejecuta en el servidor el script de permisos generado (Instancias → Scripts → agent-permissions) y después pulsa «Leer bases ahora».",
            Self::Offline => "La base está fuera de línea en SQL Server. Cuando vuelva a estar en línea, pulsa «Leer bases ahora».",
            Self::System => "Base de sistema de SQL Server: no se inventaría. No hay que hacer nada.",
            Self::Error => "El agente no pudo leerla. Mira la causa en Registros de agentes y después pulsa «Leer bases ahora».",
            Self::NotReported => "El agente es antiguo y no informa del estado de las bases. Actualízalo en la vista Agentes.",
        }
    }

    /// Whether reading the databases again can change this state.
    pub(super) fn offers_read(self) -> bool {
        matches!(self, Self::NoPermission | Self::Offline | Self::Error)
    }
}

impl StateGroup {
    const ALL: [StateGroup; 4] = [
        StateGroup::Read,
        StateGroup::NotReadable,
        StateGroup::System,
        StateGroup::NotReported,
    ];

    fn chip(self) -> &'static str {
        match self {
            Self::Read => "Leídas",
            Self::NotReadable => "No legibles",
            Self::System => "Sistema",
            Self::NotReported => "Sin informar",
        }
    }

    /// The next filter of the `e` key: all, each group, all again.
    fn next(current: Option<Self>) -> Option<Self> {
        match current {
            None => Some(Self::ALL[0]),
            Some(group) => Self::ALL
                .iter()
                .skip_while(|candidate| **candidate != group)
                .nth(1)
                .copied(),
        }
    }
}

impl DatabaseRow {
    pub(super) fn state(&self) -> Option<DatabaseState> {
        DatabaseState::from_status(&self.status)
    }

    /// A database never read and not readable has no tables to open.
    pub(super) fn opens_tables(&self) -> bool {
        self.updated_at.is_some()
            || !self
                .state()
                .is_some_and(|state| state.offers_read() || state == DatabaseState::System)
    }

    fn in_group(&self, group: StateGroup) -> bool {
        self.state().is_some_and(|state| state.group() == group)
    }
}

/// Header counts by state; `None` when no row carries one (older server).
pub(super) fn state_summary(rows: &[DatabaseRow]) -> Option<String> {
    rows.iter().find_map(DatabaseRow::state)?;
    let count = |group| rows.iter().filter(|row| row.in_group(group)).count();
    let mut summary = format!(
        "{} bases · {} leídas · {} no legibles · {} de sistema",
        rows.len(),
        count(StateGroup::Read),
        count(StateGroup::NotReadable),
        count(StateGroup::System),
    );
    let unreported = count(StateGroup::NotReported);
    if unreported > 0 {
        summary.push_str(&format!(" · {unreported} sin informar"));
    }
    Some(summary)
}

const W_DATABASE_STATE: f32 = 96.0;

fn state_color(state: DatabaseState) -> u32 {
    match state {
        DatabaseState::Read => theme().success,
        DatabaseState::NoPermission | DatabaseState::Error => theme().danger,
        DatabaseState::Offline => theme().warn,
        DatabaseState::System | DatabaseState::NotReported => theme().muted,
    }
}

fn matches_filter(haystack: &str, needle: &str) -> bool {
    let needle = needle.trim();
    if needle.is_empty() {
        return true;
    }
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

pub(super) fn merge_database_rows(
    inventory: &[InventoryDatabase],
    event_databases: &[Database],
) -> Vec<DatabaseRow> {
    let mut merged: BTreeMap<(String, String), DatabaseRow> = BTreeMap::new();
    for database in inventory {
        merged.insert(
            (database.instance_id.clone(), database.database_name.clone()),
            DatabaseRow {
                instance_id: database.instance_id.clone(),
                database_name: database.database_name.clone(),
                tables: Some(database.tables),
                columns: Some(database.columns),
                updated_at: (!database.updated_at.is_empty()).then(|| database.updated_at.clone()),
                event_count: 0,
                last_event_at: None,
                // A listed database that was never read has no counts.
                in_inventory: database.status.is_empty() || !database.updated_at.is_empty(),
                status: database.status.clone(),
                reported_at: database.reported_at.clone(),
            },
        );
    }
    for database in event_databases {
        let key = (database.instance_id.clone(), database.database_name.clone());
        let row = merged.entry(key).or_insert_with(|| DatabaseRow {
            instance_id: database.instance_id.clone(),
            database_name: database.database_name.clone(),
            tables: None,
            columns: None,
            updated_at: None,
            event_count: 0,
            last_event_at: None,
            in_inventory: false,
            status: String::new(),
            reported_at: None,
        });
        row.event_count = database.event_count;
        row.last_event_at = database.last_event_at.clone();
    }
    merged.into_values().collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TableCoverage {
    NotFollowed,
    Covered,
    Pending,
}

impl TableCoverage {
    pub(super) fn label(self) -> &'static str {
        match self {
            TableCoverage::NotFollowed => "no seguida",
            TableCoverage::Covered => "seguida-cubierta",
            TableCoverage::Pending => "seguida-pendiente",
        }
    }
}

pub(super) fn table_coverage(followed: Option<&FollowedSummary>) -> TableCoverage {
    match followed {
        None => TableCoverage::NotFollowed,
        Some(followed) if followed.status.eq_ignore_ascii_case("covered") => TableCoverage::Covered,
        Some(_) => TableCoverage::Pending,
    }
}

fn coverage_color(coverage: TableCoverage) -> u32 {
    match coverage {
        TableCoverage::NotFollowed => theme().faint,
        TableCoverage::Covered => theme().success,
        TableCoverage::Pending => theme().warn,
    }
}

pub(super) fn table_key(table: &InventoryTable) -> String {
    format!("{}.{}", table.schema_name, table.table_name)
}

/// Unique native sensitivity labels present on the table's columns.
pub(super) fn native_classification_summary(columns: &[InventoryColumn]) -> String {
    let mut labels: Vec<&str> = Vec::new();
    for column in columns {
        let label = column.sensitivity_label.trim();
        if !label.is_empty() && !labels.contains(&label) {
            labels.push(label);
        }
    }
    if labels.is_empty() {
        "—".to_string()
    } else {
        labels.join(", ")
    }
}

/// Label, information type and rank of one native classification.
pub(super) fn native_classification_detail(column: &InventoryColumn) -> String {
    let parts: Vec<&str> = [
        column.sensitivity_label.trim(),
        column.sensitivity_information_type.trim(),
        column.sensitivity_rank.trim(),
    ]
    .into_iter()
    .filter(|part| !part.is_empty())
    .collect();
    if parts.is_empty() {
        "—".to_string()
    } else {
        parts.join(" · ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FollowKey {
    Ignored,
    Changed,
    Submit,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FollowForm {
    pub instance_id: String,
    pub database_name: String,
    pub schema_name: String,
    pub table_name: String,
    pub toggles: [bool; 4],
    pub label: String,
    pub label_edit: EditState,
    pub active: usize,
    pub editing: bool,
    pub submitting: bool,
    pub error: Option<String>,
}

impl FollowForm {
    pub(super) fn new(
        instance_id: &str,
        database_name: &str,
        schema_name: &str,
        table_name: &str,
        followed: Option<&FollowedSummary>,
    ) -> Self {
        let toggles = match followed {
            Some(followed) => std::array::from_fn(|index| {
                let action = FOLLOW_ACTIONS[index];
                followed
                    .actions
                    .iter()
                    .any(|candidate| candidate.eq_ignore_ascii_case(action))
            }),
            None => [true; 4],
        };
        Self {
            instance_id: instance_id.to_string(),
            database_name: database_name.to_string(),
            schema_name: schema_name.to_string(),
            table_name: table_name.to_string(),
            toggles,
            label: followed.map(|row| row.label.clone()).unwrap_or_default(),
            label_edit: EditState::default(),
            active: 0,
            editing: followed.is_some(),
            submitting: false,
            error: None,
        }
    }

    pub(super) fn label_active(&self) -> bool {
        self.active == FOLLOW_LABEL_FIELD
    }

    pub(super) fn label_counter(&self) -> String {
        format!(
            "{}/{}",
            self.label.chars().count(),
            api::MAX_FOLLOWED_LABEL_RUNES
        )
    }

    pub(super) fn toggle(&mut self, index: usize) {
        if let Some(toggle) = self.toggles.get_mut(index) {
            *toggle = !*toggle;
            self.error = None;
        }
    }

    pub(super) fn selected_actions(&self) -> Vec<&'static str> {
        FOLLOW_ACTIONS
            .iter()
            .zip(self.toggles)
            .filter_map(|(action, on)| on.then_some(*action))
            .collect()
    }

    pub(super) fn body(&self) -> Result<Value, String> {
        let actions = self.selected_actions();
        api::followed_table_body(
            &self.instance_id,
            &self.database_name,
            &self.schema_name,
            &self.table_name,
            &actions,
            &self.label,
        )
    }

    fn move_active(&mut self, delta: isize) {
        let len = FOLLOW_ACTIONS.len() + 1;
        let current = self.active.min(len - 1) as isize;
        self.active = (((current + delta) % len as isize + len as isize) % len as isize) as usize;
    }

    /// Keys that are not text editing of the label field. Printable characters
    /// of the label arrive through the shared text input; while the form is
    /// open `TablesKeyScope::FollowForm` keeps global shortcuts out.
    pub(super) fn handle_key(
        &mut self,
        key: &str,
        shift: bool,
        primary: bool,
        alt: bool,
        held: bool,
    ) -> FollowKey {
        if self.submitting {
            return FollowKey::Ignored;
        }
        if held && matches!(key, "enter" | "escape") {
            return FollowKey::Ignored;
        }
        match key {
            "escape" => FollowKey::Cancel,
            "enter" => FollowKey::Submit,
            "tab" => {
                self.move_active(if shift { -1 } else { 1 });
                FollowKey::Changed
            }
            "up" | "down" if !primary && !alt => {
                self.move_active(if key == "up" { -1 } else { 1 });
                FollowKey::Changed
            }
            "space" if !primary && !alt && self.active < FOLLOW_ACTIONS.len() => {
                self.toggle(self.active);
                FollowKey::Changed
            }
            _ => FollowKey::Ignored,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SummaryTarget {
    pub instance_id: String,
    pub database_name: String,
    pub schema_name: String,
    pub table_name: String,
    pub range: TableRange,
}

#[derive(Debug, Clone, Default)]
pub(super) struct TablesState {
    pub inventory_databases: Option<Vec<InventoryDatabase>>,
    pub inventory_loading: bool,
    pub inventory_error: Option<String>,
    pub inventory_generation: u64,

    pub database_filter: String,
    pub database_filter_edit: EditState,
    pub database_search_focused: bool,
    pub selected_database: usize,
    pub state_filter: Option<StateGroup>,

    pub open_database: Option<OpenDatabase>,
    pub tables: Option<Vec<InventoryTable>>,
    pub tables_loading: bool,
    pub tables_error: Option<String>,
    pub tables_generation: u64,
    pub table_filter: String,
    pub table_filter_edit: EditState,
    pub table_search_focused: bool,
    pub selected_table: usize,
    pub expanded_table: Option<String>,
    pub confirm_unfollow: Option<String>,

    pub follow_form: Option<FollowForm>,

    pub summary_range: TableRange,
    pub summary: Option<TableSummary>,
    pub summary_loading: bool,
    pub summary_error: Option<String>,
    pub summary_generation: u64,
    pub summary_target: Option<SummaryTarget>,
}

impl TablesState {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn reset_view(&mut self) {
        *self = Self::default();
    }

    pub(super) fn blur_search(&mut self) {
        self.database_search_focused = false;
        self.table_search_focused = false;
    }

    pub(super) fn search_is_focused(&self) -> bool {
        self.database_search_focused || self.table_search_focused
    }

    pub(super) fn key_scope(&self) -> TablesKeyScope {
        if self.follow_form.is_some() {
            return TablesKeyScope::FollowForm;
        }
        if self.open_database.is_none() {
            if self.database_search_focused {
                TablesKeyScope::DatabaseSearch
            } else {
                TablesKeyScope::DatabaseList
            }
        } else if self.table_search_focused {
            TablesKeyScope::TableSearch
        } else {
            TablesKeyScope::TableList
        }
    }

    pub(super) fn begin_open_database(&mut self, instance_id: String, database_name: String) {
        self.open_database = Some(OpenDatabase {
            instance_id,
            database_name,
        });
        self.tables = None;
        self.tables_loading = false;
        self.tables_error = None;
        self.tables_generation = self.tables_generation.wrapping_add(1);
        self.table_filter.clear();
        self.table_filter_edit.reset();
        self.table_search_focused = false;
        self.database_search_focused = false;
        self.selected_table = 0;
        self.expanded_table = None;
        self.confirm_unfollow = None;
        self.follow_form = None;
        self.invalidate_summary();
    }

    pub(super) fn close_database(&mut self) {
        self.open_database = None;
        self.tables = None;
        self.tables_loading = false;
        self.tables_error = None;
        self.tables_generation = self.tables_generation.wrapping_add(1);
        self.table_filter.clear();
        self.table_filter_edit.reset();
        self.table_search_focused = false;
        self.selected_table = 0;
        self.expanded_table = None;
        self.confirm_unfollow = None;
        self.follow_form = None;
        self.invalidate_summary();
    }

    pub(super) fn invalidate_summary(&mut self) {
        self.summary_generation = self.summary_generation.wrapping_add(1);
        self.summary = None;
        self.summary_loading = false;
        self.summary_error = None;
        self.summary_target = None;
    }

    /// Rows matching the search and the state filter.
    pub(super) fn visible_database_rows(&self, event_databases: &[Database]) -> Vec<DatabaseRow> {
        let mut rows = self.searched_database_rows(event_databases);
        if let Some(group) = self.state_filter {
            rows.retain(|row| row.in_group(group));
        }
        rows
    }

    /// Rows matching the search, before the state filter: what is counted.
    fn searched_database_rows(&self, event_databases: &[Database]) -> Vec<DatabaseRow> {
        let rows = merge_database_rows(
            self.inventory_databases.as_deref().unwrap_or(&[]),
            event_databases,
        );
        if self.database_filter.trim().is_empty() {
            rows
        } else {
            rows.into_iter()
                .filter(|row| row.matches(&self.database_filter))
                .collect()
        }
    }

    pub(super) fn selected_database_row(
        &self,
        event_databases: &[Database],
    ) -> Option<DatabaseRow> {
        let rows = self.visible_database_rows(event_databases);
        if rows.is_empty() {
            None
        } else {
            Some(rows[self.selected_database.min(rows.len() - 1)].clone())
        }
    }

    pub(super) fn visible_tables(&self) -> Vec<&InventoryTable> {
        let Some(tables) = self.tables.as_deref() else {
            return Vec::new();
        };
        if self.table_filter.trim().is_empty() {
            return tables.iter().collect();
        }
        let needle = self.table_filter.trim().to_lowercase();
        tables
            .iter()
            .filter(|table| table_key(table).to_lowercase().contains(&needle))
            .collect()
    }

    pub(super) fn selected_table(&self) -> Option<&InventoryTable> {
        let tables = self.visible_tables();
        if tables.is_empty() {
            None
        } else {
            tables
                .get(self.selected_table.min(tables.len() - 1))
                .copied()
        }
    }

    pub(super) fn apply_tables(&mut self, items: Vec<InventoryTable>) {
        let previous_key = self.selected_table().map(table_key);
        self.tables = Some(items);
        self.tables_loading = false;
        self.tables_error = None;
        let len = self.visible_tables().len();
        if len == 0 {
            self.selected_table = 0;
            self.expanded_table = None;
        } else if let Some(key) = previous_key {
            self.selected_table = self
                .visible_tables()
                .iter()
                .position(|table| table_key(table) == key)
                .unwrap_or(0)
                .min(len - 1);
        } else {
            self.selected_table = self.selected_table.min(len - 1);
        }
        if self.expanded_table.as_ref().is_some_and(|key| {
            !self
                .tables
                .as_ref()
                .is_some_and(|tables| tables.iter().any(|table| &table_key(table) == key))
        }) {
            self.expanded_table = None;
        }
        if self.confirm_unfollow.as_ref().is_some_and(|key| {
            !self.tables.as_ref().is_some_and(|tables| {
                tables
                    .iter()
                    .any(|table| table.followed.is_some() && table_key(table) == *key)
            })
        }) {
            self.confirm_unfollow = None;
        }
    }

    pub(super) fn select_table(&mut self, index: usize) -> bool {
        let len = self.visible_tables().len();
        if index >= len {
            return false;
        }
        let changed = self.selected_table.min(len - 1) != index;
        self.selected_table = index;
        if changed {
            self.confirm_unfollow = None;
        }
        changed
    }

    pub(super) fn move_table_selection(&mut self, delta: isize) -> bool {
        let len = self.visible_tables().len();
        if len == 0 {
            return false;
        }
        let current = self.selected_table.min(len - 1);
        let next = if delta < 0 {
            current.saturating_sub(1)
        } else {
            (current + 1).min(len - 1)
        };
        if next == current {
            return false;
        }
        self.selected_table = next;
        self.confirm_unfollow = None;
        true
    }

    pub(super) fn toggle_expanded_selected(&mut self) -> bool {
        let Some(key) = self.selected_table().map(table_key) else {
            return false;
        };
        if self.expanded_table.as_deref() == Some(key.as_str()) {
            self.expanded_table = None;
        } else {
            self.expanded_table = Some(key);
        }
        true
    }

    pub(super) fn open_follow_form(&mut self) -> bool {
        let Some(table) = self.selected_table().cloned() else {
            return false;
        };
        let Some(database) = self.open_database.clone() else {
            return false;
        };
        self.follow_form = Some(FollowForm::new(
            &database.instance_id,
            &database.database_name,
            &table.schema_name,
            &table.table_name,
            table.followed.as_ref(),
        ));
        self.database_search_focused = false;
        self.table_search_focused = false;
        self.confirm_unfollow = None;
        true
    }

    pub(super) fn on_database_filter_edited(&mut self) {
        self.selected_database = 0;
    }

    pub(super) fn on_table_filter_edited(&mut self) {
        self.selected_table = 0;
        self.expanded_table = None;
        self.confirm_unfollow = None;
    }

    pub(super) fn summary_target_for_selected(&self) -> Option<SummaryTarget> {
        let database = self.open_database.as_ref()?;
        let table = self.selected_table()?;
        if table.schema_name.is_empty() || table.table_name.is_empty() {
            return None;
        }
        Some(SummaryTarget {
            instance_id: database.instance_id.clone(),
            database_name: database.database_name.clone(),
            schema_name: table.schema_name.clone(),
            table_name: table.table_name.clone(),
            range: self.summary_range,
        })
    }

    pub(super) fn visible_row_count(&self, event_databases: &[Database]) -> usize {
        if self.follow_form.is_some() {
            return 0;
        }
        if self.open_database.is_some() {
            self.visible_tables().len()
        } else {
            self.visible_database_rows(event_databases).len()
        }
    }

    pub(super) fn selected_visible_index(&self, event_databases: &[Database]) -> usize {
        if self.open_database.is_some() {
            let len = self.visible_tables().len();
            if len == 0 {
                0
            } else {
                self.selected_table.min(len - 1)
            }
        } else {
            let len = self.visible_database_rows(event_databases).len();
            if len == 0 {
                0
            } else {
                self.selected_database.min(len - 1)
            }
        }
    }

    pub(super) fn status_line(&self, event_databases: &[Database]) -> String {
        if let Some(database) = &self.open_database {
            format!(
                "vista: bases de datos · tablas de {} / {} · {} visibles · resumen: {}",
                database.instance_id,
                database.database_name,
                self.visible_tables().len(),
                self.summary_range.key()
            )
        } else {
            format!(
                "vista: bases de datos · {} bases · rango resumen: {}",
                self.visible_database_rows(event_databases).len(),
                self.summary_range.key()
            )
        }
    }
}

pub(super) fn summary_headline(summary: &TableSummary, now: DateTime<Utc>) -> String {
    let last = summary
        .last_event_at
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| format::format_relative(value, now))
        .unwrap_or_else(|| "—".to_string());
    format!(
        "{} eventos · último evento {}",
        format::format_count(summary.events),
        last
    )
}

fn action_count_rows(summary: &TableSummary) -> Vec<(String, i64)> {
    summary
        .by_action
        .iter()
        .map(|row| (row.action.clone(), row.count))
        .collect()
}

fn principal_count_rows(summary: &TableSummary) -> Vec<(String, i64)> {
    summary
        .by_principal
        .iter()
        .map(|row| (row.principal.clone(), row.count))
        .collect()
}

impl ControlPlane {
    pub(super) fn refresh_databases_view(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() {
            return;
        }
        self.fetch_inventory_databases(cx);
        if self.tables.open_database.is_some() {
            self.fetch_inventory_tables(cx);
            self.ensure_selected_table_summary(cx);
        }
    }

    fn fetch_inventory_databases(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.tables.inventory_generation = self.tables.inventory_generation.wrapping_add(1);
        let generation = self.tables.inventory_generation;
        self.tables.inventory_loading = true;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_inventory_databases(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.tables.inventory_generation != generation {
                    return;
                }
                this.tables.inventory_loading = false;
                match result {
                    Ok(databases) => {
                        this.tables.inventory_databases = Some(databases);
                        this.tables.inventory_error = None;
                    }
                    Err(api::FetchError::Unauthorized) => this.on_unauthorized(),
                    Err(api::FetchError::Other(message)) => {
                        this.tables.inventory_error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn fetch_inventory_tables(&mut self, cx: &mut Context<Self>) {
        let Some(database) = self.tables.open_database.clone() else {
            return;
        };
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.tables.tables_generation = self.tables.tables_generation.wrapping_add(1);
        let generation = self.tables.tables_generation;
        self.tables.tables_loading = true;
        self.tables.tables_error = None;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::fetch_inventory_tables(
                        &api_base,
                        &token,
                        &tls,
                        &database.instance_id,
                        &database.database_name,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.tables.tables_generation != generation {
                    return;
                }
                match result {
                    Ok(tables) => this.tables.apply_tables(tables),
                    Err(api::FetchError::Unauthorized) => {
                        this.tables.tables_loading = false;
                        this.on_unauthorized();
                    }
                    Err(api::FetchError::Other(message)) => {
                        this.tables.tables_loading = false;
                        this.tables.tables_error = Some(message);
                    }
                }
                if this.tables.tables_error.is_none() && !this.unauthorized {
                    this.ensure_selected_table_summary(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn ensure_selected_table_summary(&mut self, cx: &mut Context<Self>) {
        let target = self.tables.summary_target_for_selected();
        match target {
            None => {
                let had = self.tables.summary_target.is_some()
                    || self.tables.summary.is_some()
                    || self.tables.summary_loading
                    || self.tables.summary_error.is_some();
                if had {
                    self.tables.invalidate_summary();
                    cx.notify();
                }
            }
            Some(target) => {
                if self.tables.summary_target.as_ref() == Some(&target) {
                    return;
                }
                self.start_table_summary_fetch(target, cx);
            }
        }
    }

    fn start_table_summary_fetch(&mut self, target: SummaryTarget, cx: &mut Context<Self>) {
        self.tables.summary_generation = self.tables.summary_generation.wrapping_add(1);
        let generation = self.tables.summary_generation;
        self.tables.summary_target = Some(target.clone());
        self.tables.summary = None;
        self.tables.summary_error = None;
        self.tables.summary_loading = true;
        let Some(token) = self.token.clone() else {
            self.tables.summary_loading = false;
            self.tables.summary_error = Some(api::UNAUTHORIZED_MESSAGE.to_string());
            cx.notify();
            return;
        };
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::fetch_table_summary(
                        &api_base,
                        &token,
                        &tls,
                        &target.instance_id,
                        &target.database_name,
                        &target.schema_name,
                        &target.table_name,
                        target.range,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.tables.summary_generation != generation {
                    return;
                }
                this.tables.summary_loading = false;
                match result {
                    Ok(summary) => {
                        this.tables.summary = Some(summary);
                        this.tables.summary_error = None;
                    }
                    Err(api::FetchError::Unauthorized) => this.on_unauthorized(),
                    Err(api::FetchError::Other(message)) => {
                        this.tables.summary = None;
                        this.tables.summary_error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_summary_range(&mut self, range: TableRange, cx: &mut Context<Self>) {
        if self.tables.summary_range == range {
            cx.notify();
            return;
        }
        self.tables.summary_range = range;
        self.tables.invalidate_summary();
        self.ensure_selected_table_summary(cx);
        cx.notify();
    }

    fn cycle_summary_range(&mut self, cx: &mut Context<Self>) {
        let next = self.tables.summary_range.next();
        self.set_summary_range(next, cx);
    }

    fn move_database_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = {
            let event_databases = self
                .snapshot
                .as_ref()
                .map(|snapshot| snapshot.databases.as_slice())
                .unwrap_or(&[]);
            self.tables.visible_database_rows(event_databases).len()
        };
        if len == 0 {
            return;
        }
        let current = self.tables.selected_database.min(len - 1);
        let next = if delta < 0 {
            current.saturating_sub(1)
        } else {
            (current + 1).min(len - 1)
        };
        if next != current {
            self.tables.selected_database = next;
            self.scroll[View::Databases.index()].scroll_to_item(next);
            cx.notify();
        }
    }

    fn open_selected_database(&mut self, cx: &mut Context<Self>) {
        let row = {
            let event_databases = self
                .snapshot
                .as_ref()
                .map(|snapshot| snapshot.databases.as_slice())
                .unwrap_or(&[]);
            self.tables.selected_database_row(event_databases)
        };
        let Some(row) = row else {
            return;
        };
        // Its state and what to do are already on screen.
        if !row.opens_tables() {
            return;
        }
        self.open_database_pane(row.instance_id, row.database_name, cx);
    }

    fn set_state_filter(&mut self, filter: Option<StateGroup>, cx: &mut Context<Self>) {
        self.tables.state_filter = filter;
        self.tables.selected_database = 0;
        cx.notify();
    }

    /// "Leer bases ahora" for the agent of the selected database, offered when
    /// reading again can change its state.
    fn read_selected_database(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self
            .snapshot
            .as_ref()
            .and_then(|snapshot| self.tables.selected_database_row(&snapshot.databases))
        else {
            return;
        };
        if row.state().is_some_and(DatabaseState::offers_read) {
            self.open_read_databases(&row.instance_id, cx);
        }
    }

    pub(super) fn open_database_pane(
        &mut self,
        instance_id: String,
        database_name: String,
        cx: &mut Context<Self>,
    ) {
        if self.tables.open_database.as_ref().is_some_and(|database| {
            database.instance_id == instance_id && database.database_name == database_name
        }) {
            return;
        }
        self.tables.begin_open_database(instance_id, database_name);
        self.dropdown.close();
        self.notice = None;
        self.confirm_delete = None;
        self.fetch_inventory_tables(cx);
        cx.notify();
    }

    pub(super) fn back_to_databases(&mut self, cx: &mut Context<Self>) {
        self.tables.close_database();
        self.notice = None;
        self.dropdown.close();
        cx.notify();
    }

    fn focus_database_search(&mut self, cx: &mut Context<Self>) {
        self.tables.table_search_focused = false;
        self.tables.database_search_focused = true;
        self.search_focused = false;
        self.dropdown.close();
        cx.notify();
    }

    fn focus_table_search(&mut self, cx: &mut Context<Self>) {
        self.tables.database_search_focused = false;
        self.tables.table_search_focused = true;
        self.search_focused = false;
        self.dropdown.close();
        cx.notify();
    }

    fn select_table(&mut self, index: usize, cx: &mut Context<Self>) {
        let changed = self.tables.select_table(index);
        if changed {
            self.scroll[View::Databases.index()].scroll_to_item(self.table_child_index(index));
        }
        self.ensure_selected_table_summary(cx);
        cx.notify();
    }

    fn move_table_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.tables.move_table_selection(delta) {
            let index = self.tables.selected_table;
            self.scroll[View::Databases.index()].scroll_to_item(self.table_child_index(index));
            self.ensure_selected_table_summary(cx);
            cx.notify();
        }
    }

    fn table_child_index(&self, row_index: usize) -> usize {
        let expanded_row = self.tables.expanded_table.as_ref().and_then(|key| {
            self.tables
                .visible_tables()
                .iter()
                .position(|table| &table_key(table) == key)
        });
        match expanded_row {
            Some(expanded) if expanded < row_index => row_index + 1,
            _ => row_index,
        }
    }

    fn toggle_expanded_table(&mut self, cx: &mut Context<Self>) {
        if self.tables.toggle_expanded_selected() {
            cx.notify();
        }
    }

    pub(super) fn open_follow_form(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        if !self.tables.open_follow_form() {
            self.transient_notice("Selecciona una tabla", theme().warn, cx);
            return;
        }
        self.notice = None;
        self.dropdown.close();
        cx.notify();
    }

    fn cancel_follow_form(&mut self, cx: &mut Context<Self>) {
        if self
            .tables
            .follow_form
            .as_ref()
            .is_some_and(|form| !form.submitting)
        {
            self.tables.follow_form = None;
            self.dropdown.close();
            cx.notify();
        }
    }

    fn click_follow_toggle(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(form) = self.tables.follow_form.as_mut() {
            if form.submitting || index >= FOLLOW_ACTIONS.len() {
                return;
            }
            form.active = index;
            form.toggle(index);
            cx.notify();
        }
    }

    fn click_follow_label(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.tables.follow_form.as_mut() {
            if form.submitting {
                return;
            }
            form.active = FOLLOW_LABEL_FIELD;
            form.error = None;
            cx.notify();
        }
    }

    pub(super) fn follow_form_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let pressed = event.keystroke.key.as_str();
        let shift = event.keystroke.modifiers.shift;
        let (primary, alt) = key_modifiers(&event.keystroke);
        let action = match self.tables.follow_form.as_mut() {
            Some(form) => form.handle_key(pressed, shift, primary, alt, event.is_held),
            None => return,
        };
        match action {
            FollowKey::Ignored => {}
            FollowKey::Changed => cx.notify(),
            FollowKey::Cancel => {
                self.tables.follow_form = None;
                cx.notify();
            }
            FollowKey::Submit => self.save_follow_form(cx),
        }
    }

    pub(super) fn tables_search_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let pressed = event.keystroke.key.as_str();
        let (primary, alt) = key_modifiers(&event.keystroke);
        if primary || alt {
            return;
        }
        if event.is_held && matches!(pressed, "enter" | "escape") {
            return;
        }
        match self.tables.key_scope() {
            TablesKeyScope::DatabaseSearch => match pressed {
                "escape" => {
                    self.tables.database_search_focused = false;
                    cx.notify();
                }
                "enter" => {
                    self.tables.database_search_focused = false;
                    self.open_selected_database(cx);
                }
                "down" => self.move_database_selection(1, cx),
                "up" => self.move_database_selection(-1, cx),
                _ => {}
            },
            TablesKeyScope::TableSearch => match pressed {
                "escape" => {
                    self.tables.table_search_focused = false;
                    cx.notify();
                }
                "enter" => {
                    self.tables.table_search_focused = false;
                    cx.notify();
                }
                "down" => self.move_table_selection(1, cx),
                "up" => self.move_table_selection(-1, cx),
                _ => {}
            },
            _ => {}
        }
    }

    /// Normal keys of the Bases de datos view (no form nor search field owns
    /// the keyboard). Returns whether the key was consumed; unhandled keys
    /// fall through to the global shortcuts.
    pub(super) fn tables_key(&mut self, pressed: &str, cx: &mut Context<Self>) -> bool {
        if self.tables.open_database.is_none() {
            return match pressed {
                "/" => {
                    self.focus_database_search(cx);
                    true
                }
                "j" | "down" => {
                    self.move_database_selection(1, cx);
                    true
                }
                "k" | "up" => {
                    self.move_database_selection(-1, cx);
                    true
                }
                "enter" => {
                    self.open_selected_database(cx);
                    true
                }
                // An older server reports no states: nothing to filter by.
                "e" if self
                    .tables
                    .inventory_databases
                    .iter()
                    .flatten()
                    .any(|database| !database.status.is_empty()) =>
                {
                    self.set_state_filter(StateGroup::next(self.tables.state_filter), cx);
                    true
                }
                "l" => {
                    self.read_selected_database(cx);
                    true
                }
                "escape" if !self.tables.database_filter.trim().is_empty() => {
                    self.tables.database_filter.clear();
                    self.tables.database_filter_edit.reset();
                    self.tables.selected_database = 0;
                    cx.notify();
                    true
                }
                "escape" => false,
                _ => false,
            };
        }
        if let Some(pending) = self.tables.confirm_unfollow.clone() {
            if matches!(pressed, "enter" | "d") {
                if self.tables.confirm_unfollow.as_deref() == Some(pending.as_str()) {
                    self.tables.confirm_unfollow = None;
                    self.perform_unfollow(cx);
                }
                return true;
            }
            self.tables.confirm_unfollow = None;
            self.notice = None;
            cx.notify();
            if pressed == "escape" {
                return true;
            }
        }
        match pressed {
            "/" => {
                self.focus_table_search(cx);
                true
            }
            "j" | "down" => {
                self.move_table_selection(1, cx);
                true
            }
            "k" | "up" => {
                self.move_table_selection(-1, cx);
                true
            }
            "enter" | "space" => {
                self.toggle_expanded_table(cx);
                true
            }
            "f" => {
                self.open_follow_form(cx);
                true
            }
            "d" => {
                self.request_unfollow(cx);
                true
            }
            "t" => {
                self.cycle_summary_range(cx);
                true
            }
            "v" => {
                self.open_table_events(cx);
                true
            }
            "s" => {
                self.download_table_script(cx);
                true
            }
            "escape" => {
                self.back_to_databases(cx);
                true
            }
            _ => false,
        }
    }

    fn save_follow_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.tables.follow_form.as_ref() else {
            return;
        };
        if form.submitting {
            return;
        }
        let body = match form.body() {
            Ok(body) => body,
            Err(message) => {
                if let Some(form) = self.tables.follow_form.as_mut() {
                    form.error = Some(message);
                }
                cx.notify();
                return;
            }
        };
        let Some(token) = self.token.clone() else {
            if let Some(form) = self.tables.follow_form.as_mut() {
                form.submitting = false;
                form.error = Some(api::UNAUTHORIZED_MESSAGE.to_string());
            }
            cx.notify();
            return;
        };
        let schema_name = form.schema_name.clone();
        let table_name = form.table_name.clone();
        if let Some(form) = self.tables.follow_form.as_mut() {
            form.submitting = true;
            form.error = None;
        }
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::save_followed_table(&api_base, &token, &tls, &body) })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    this.tables.follow_form = None;
                    this.set_notice(
                        format!("Seguimiento guardado para {schema_name}.{table_name}"),
                        theme().success,
                        cx,
                    );
                    this.refresh_databases_view(cx);
                }
                Err(message) if message == api::UNAUTHORIZED_MESSAGE => {
                    this.tables.follow_form = None;
                    this.on_unauthorized();
                }
                Err(message) => {
                    if let Some(form) = this.tables.follow_form.as_mut() {
                        form.submitting = false;
                        form.error = Some(message);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn request_unfollow(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(table) = self.tables.selected_table().cloned() else {
            return;
        };
        let key = table_key(&table);
        if table.followed.is_none() {
            self.transient_notice(format!("La tabla {key} no está seguida"), theme().warn, cx);
            return;
        }
        if self.tables.confirm_unfollow.as_deref() != Some(key.as_str()) {
            self.tables.confirm_unfollow = Some(key.clone());
            self.set_notice(
                format!(
                    "Pulsa d o Enter de nuevo, o haz clic en Dejar de seguir otra vez, para dejar de seguir {key} · cualquier otra tecla cancela"
                ),
                theme().warn,
                cx,
            );
            return;
        }
        self.tables.confirm_unfollow = None;
        self.perform_unfollow(cx);
    }

    fn perform_unfollow(&mut self, cx: &mut Context<Self>) {
        let Some(database) = self.tables.open_database.clone() else {
            return;
        };
        let Some(table) = self.tables.selected_table().cloned() else {
            return;
        };
        let schema_name = table.schema_name.clone();
        let table_name = table.table_name.clone();
        let instance_id = database.instance_id.clone();
        let database_name = database.database_name.clone();
        self.run_action(
            format!("Dejando de seguir {schema_name}.{table_name}…"),
            move |base, token, tls| {
                api::delete_followed_table(
                    base,
                    token,
                    tls,
                    &instance_id,
                    &database_name,
                    &schema_name,
                    &table_name,
                )
                .map(|_| format!("Dejado de seguir {schema_name}.{table_name}"))
            },
            cx,
        );
    }

    pub(super) fn open_table_events(&mut self, cx: &mut Context<Self>) {
        let Some(database) = self.tables.open_database.clone() else {
            return;
        };
        let Some(table) = self.tables.selected_table().cloned() else {
            return;
        };
        let mut filters = Filters::cleared();
        filters.instance = Some(database.instance_id);
        filters.database = Some(database.database_name);
        filters.object = Some(format!("{}.{}", table.schema_name, table.table_name));
        self.tables.blur_search();
        self.open_audit(filters, None, cx);
    }

    fn download_table_script(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(database) = self.tables.open_database.clone() else {
            return;
        };
        let Some(token) = self.token.clone() else {
            self.set_notice(api::UNAUTHORIZED_MESSAGE, theme().danger, cx);
            return;
        };
        let instance_id = database.instance_id.clone();
        let database_name = database.database_name.clone();
        let fetch_database = database_name.clone();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        self.set_notice("Generando script para el DBA…", theme().accent, cx);
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::fetch_followed_tables_script(
                        &api_base,
                        &token,
                        &tls,
                        &instance_id,
                        &fetch_database,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(text) => {
                    let filename = api::table_script_filename(&database_name);
                    this.open_save_chooser(filename, PendingSave::Script { text }, cx);
                }
                Err(message) if message == api::UNAUTHORIZED_MESSAGE => this.on_unauthorized(),
                Err(message) => this.set_notice(message, theme().danger, cx),
            });
        })
        .detach();
    }

    // ---- rendering -----------------------------------------------------

    pub(super) fn render_table_tracking(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.tables.follow_form.is_some() {
            return self.render_follow_form(cx);
        }
        if self.tables.open_database.is_some() {
            self.render_tables_pane(now, cx)
        } else {
            self.render_databases_pane(snapshot, now, cx)
        }
    }

    fn render_table_search_box(&self, table_mode: bool, cx: &mut Context<Self>) -> AnyElement {
        let focused = if table_mode {
            self.tables.table_search_focused && self.tables.open_database.is_some()
        } else {
            self.tables.database_search_focused && self.tables.open_database.is_none()
        };
        let field_id = if table_mode {
            FieldId::TableSearch
        } else {
            FieldId::DatabaseSearch
        };
        let placeholder = if table_mode {
            "filtrar esquema.tabla…"
        } else {
            "buscar instancia o base de datos…"
        };
        let id = if table_mode {
            "tables-search"
        } else {
            "databases-search"
        };
        let field = self.text_field(field_id, placeholder, cx);
        input_box(id, "/", focused, field)
            .w(px(320.0))
            .on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle, cx);
                this.search_focused = false;
                if table_mode {
                    this.tables.database_search_focused = false;
                    this.tables.table_search_focused = true;
                } else {
                    this.tables.table_search_focused = false;
                    this.tables.database_search_focused = true;
                }
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_databases_pane(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let rows = self.tables.visible_database_rows(&snapshot.databases);
        let with_inventory = rows.iter().filter(|row| row.in_inventory).count();
        let all = self.tables.searched_database_rows(&snapshot.databases);
        let states = state_summary(&all);
        let has_states = states.is_some();
        let subtitle = match states {
            Some(summary) => summary,
            None if self.tables.inventory_loading => {
                format!("{with_inventory} con inventario · actualizando…")
            }
            None => format!("{} bases · {with_inventory} con inventario", rows.len()),
        };
        let header = view_header(
            "BASES DE DATOS",
            subtitle,
            if has_states {
                "j/k seleccionar · Enter tablas · / buscar · e estado · l leer bases"
            } else {
                "j/k seleccionar · Enter abrir tablas · / buscar · r actualizar · F2 tema"
            },
        );
        let search_row = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .py(px(6.0))
            .flex_wrap()
            .child(self.render_table_search_box(false, cx))
            .children(has_states.then(|| self.render_state_chips(&all, cx)));
        // Narrower with the state column, so the names still fit at 900 wide.
        let (tables_w, columns_w, updated_w, events_w, last_w) = if has_states {
            (64.0, 64.0, 84.0, 60.0, 88.0)
        } else {
            (120.0, 80.0, 110.0, 80.0, 110.0)
        };
        let mut head = vec![("INSTANCIA", None), ("BASE DE DATOS", None)];
        if has_states {
            head.push(("ESTADO", Some(W_DATABASE_STATE)));
        }
        head.extend([
            ("TABLAS", Some(tables_w)),
            ("COLUMNAS", Some(columns_w)),
            ("ACTUALIZADO", Some(updated_w)),
            ("EVENTOS", Some(events_w)),
            ("ÚLTIMO EVENTO", Some(last_w)),
        ]);
        let table_head = table_head(&head);
        let selected = if rows.is_empty() {
            0
        } else {
            self.tables.selected_database.min(rows.len() - 1)
        };
        let mut children: Vec<AnyElement> = Vec::new();
        if let Some(error) = &self.tables.inventory_error {
            children.push(
                div()
                    .py(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(format!("No se pudo cargar el inventario: {error}"))
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            let (title, detail) = if self.tables.state_filter.is_some() {
                (
                    "Ninguna base de datos en ese estado",
                    "Pulsa e para cambiar el filtro de estado.",
                )
            } else if !self.tables.database_filter.trim().is_empty() {
                (
                    "Ninguna base de datos coincide con la búsqueda",
                    "Borra el filtro o pulsa Esc.",
                )
            } else if self.tables.inventory_loading {
                (
                    "Cargando bases de datos…",
                    "Consultando el inventario de tablas de los agentes.",
                )
            } else {
                (
                    "Aún no hay bases de datos",
                    "Las bases aparecen cuando los agentes informan eventos o inventario de tablas.",
                )
            };
            children.push(empty_state(title, detail).into_any_element());
        } else {
            for (index, row) in rows.iter().enumerate() {
                let is_selected = index == selected;
                let instance_id = row.instance_id.clone();
                let database_name = row.database_name.clone();
                let tables_cell = if row.in_inventory {
                    cell_text(
                        &format::format_count(row.tables.unwrap_or(0)),
                        theme().text,
                        Some(tables_w),
                        false,
                        11.0,
                    )
                } else if row.state().is_some() {
                    cell_text("—", theme().faint, Some(tables_w), false, 11.0)
                } else {
                    cell_text("sin inventario", theme().warn, Some(tables_w), false, 10.5)
                };
                let columns_cell = if row.in_inventory {
                    cell_text(
                        &format::format_count(row.columns.unwrap_or(0)),
                        theme().muted,
                        Some(columns_w),
                        false,
                        11.0,
                    )
                } else {
                    cell_text("—", theme().faint, Some(columns_w), false, 11.0)
                };
                // Data kept from before the database stopped being readable
                // shows its date, not an age.
                let stale = row.state().is_some_and(DatabaseState::offers_read);
                let updated = match row.updated_at.as_deref().filter(|value| !value.is_empty()) {
                    Some(value) if stale => {
                        format!(
                            "del {}",
                            format::format_exact(value).get(..10).unwrap_or(value)
                        )
                    }
                    value => relative_or_dash(value, now),
                };
                let updated_cell = cell_text(
                    &updated,
                    if stale { theme().warn } else { theme().muted },
                    Some(updated_w),
                    false,
                    11.0,
                );
                let state_cell = has_states.then(|| {
                    let state = row.state();
                    cell_text(
                        state.map_or("—", DatabaseState::label),
                        state.map_or(theme().faint, state_color),
                        Some(W_DATABASE_STATE),
                        false,
                        10.5,
                    )
                });
                let opens = row.opens_tables();
                children.push(
                    selectable_row(
                        format!("database-row-{}-{}", row.instance_id, row.database_name),
                        is_selected,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if opens {
                            this.open_database_pane(instance_id.clone(), database_name.clone(), cx);
                        } else {
                            this.tables.selected_database = index;
                            cx.notify();
                        }
                    }))
                    .child(row_bar(is_selected))
                    .child(row_gutter(is_selected))
                    .child(cell_text(&row.instance_id, theme().text, None, true, 11.0))
                    .child(cell_text(
                        &row.database_name,
                        theme().text,
                        None,
                        false,
                        11.0,
                    ))
                    .children(state_cell)
                    .child(tables_cell)
                    .child(columns_cell)
                    .child(updated_cell)
                    .child(cell_text(
                        &format::format_count(row.event_count),
                        theme().faint,
                        Some(events_w),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &relative_or_dash(row.last_event_at.as_deref(), now),
                        theme().muted,
                        Some(last_w),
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
            .children(children);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .child(search_row)
            .child(table_head)
            .child(scroll)
            .children(
                rows.get(selected)
                    .and_then(|row| self.render_database_help(row, cx)),
            )
    }

    fn render_state_chips(&self, rows: &[DatabaseRow], cx: &mut Context<Self>) -> Div {
        let mut chips = div().flex().flex_wrap().items_center().gap(px(4.0));
        let groups = std::iter::once(None).chain(StateGroup::ALL.into_iter().map(Some));
        for (index, group) in groups.enumerate() {
            let count = group.map_or(rows.len(), |group| {
                rows.iter().filter(|row| row.in_group(group)).count()
            });
            if group == Some(StateGroup::NotReported) && count == 0 {
                continue;
            }
            let label = format!("{} {count}", group.map_or("Todas", StateGroup::chip));
            let color = if self.tables.state_filter == group {
                theme().accent
            } else {
                theme().muted
            };
            let mut chip = action_button(format!("database-state-{index}"), label, color);
            if self.tables.state_filter == group {
                chip = chip.border_color(rgb(theme().sel_bar));
            }
            chips = chips.child(
                chip.on_click(cx.listener(move |this, _, _, cx| this.set_state_filter(group, cx))),
            );
        }
        chips
    }

    /// What the selected database's state means and what to do about it.
    fn render_database_help(&self, row: &DatabaseRow, cx: &mut Context<Self>) -> Option<Div> {
        let state = row.state().filter(|state| !state.guidance().is_empty())?;
        let mut text = format!(
            "{} — {}. {}",
            row.database_name,
            state.label(),
            state.guidance()
        );
        if let Some(reported) = row.reported_at.as_deref() {
            text.push_str(&format!(" (informado: {})", format::format_exact(reported)));
        }
        let offer = state.offers_read() && self.can_mutate();
        let instance_id = row.instance_id.clone();
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .py(px(5.0))
                .border_t_1()
                .border_color(rgb(theme().line2))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_size(px(11.0))
                        .text_color(rgb(state_color(state)))
                        .child(text),
                )
                .children(offer.then(|| {
                    action_button("database-read-now", "Leer bases ahora (l)", theme().text)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_read_databases(&instance_id, cx)
                        }))
                })),
        )
    }

    fn render_tables_pane(&self, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let Some(database) = self.tables.open_database.as_ref() else {
            return div();
        };
        let all_tables = self.tables.tables.as_deref().unwrap_or(&[]);
        let visible = self.tables.visible_tables();
        let pending_unfollow = self.tables.confirm_unfollow.is_some();
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .pb(px(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .min_w_0()
                    .child(
                        action_button("tables-back", "← Bases de datos (Esc)", theme().muted)
                            .on_click(cx.listener(|this, _, _, cx| this.back_to_databases(cx))),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme().text))
                            .child("TABLAS"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().muted))
                            .truncate()
                            .child(format!(
                                "{} / {} · {} tablas",
                                database.instance_id,
                                database.database_name,
                                all_tables.len()
                            )),
                    ),
            )
            .child(
                gated_button(
                    self.can_mutate(),
                    "tables-download-script",
                    "Descargar script para el DBA",
                    theme().accent,
                )
                .on_click(cx.listener(|this, _, _, cx| this.download_table_script(cx))),
            );
        let kept = self
            .tables
            .inventory_databases
            .iter()
            .flatten()
            .find(|item| {
                item.instance_id == database.instance_id
                    && item.database_name == database.database_name
            })
            .and_then(|item| {
                let state =
                    DatabaseState::from_status(&item.status).filter(|state| state.offers_read())?;
                Some(format!(
                    "Inventario del {}: la base está ahora {}.",
                    format::format_exact(&item.updated_at),
                    state.label()
                ))
            })
            .map(|text| {
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().warn))
                    .whitespace_normal()
                    .child(text)
            });
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .py(px(6.0))
            .child(self.render_table_search_box(true, cx))
            .child(
                gated_button(
                    self.can_mutate(),
                    "tables-follow",
                    "Seguir/Editar",
                    theme().text,
                )
                .on_click(cx.listener(|this, _, _, cx| this.open_follow_form(cx))),
            )
            .child(
                gated_button(
                    self.can_mutate(),
                    "tables-unfollow",
                    if pending_unfollow {
                        "Confirmar dejar de seguir"
                    } else {
                        "Dejar de seguir"
                    },
                    if pending_unfollow {
                        theme().warn
                    } else {
                        theme().danger
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| this.request_unfollow(cx))),
            )
            .child(
                action_button("tables-columns", "Columnas", theme().text)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_expanded_table(cx))),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .truncate()
                    .child("f seguir/editar · d dejar de seguir · t rango · v eventos · s script"),
            );
        let list_head = table_head(&[
            ("ESQUEMA.TABLA", None),
            ("COLUMNAS", Some(80.0)),
            ("CLASIFICACIÓN NATIVA", Some(190.0)),
            ("ESTADO", Some(160.0)),
        ]);
        let selected = if visible.is_empty() {
            0
        } else {
            self.tables.selected_table.min(visible.len() - 1)
        };
        let mut children: Vec<AnyElement> = Vec::new();
        if let Some(error) = &self.tables.tables_error {
            children.push(
                div()
                    .py(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(format!(
                        "No se pudo cargar el inventario de tablas: {error}"
                    ))
                    .into_any_element(),
            );
        }
        if visible.is_empty() {
            let (title, detail) = if !self.tables.table_filter.trim().is_empty() {
                (
                    "Ninguna tabla coincide con el filtro",
                    "Borra el filtro o pulsa Esc.",
                )
            } else if self.tables.tables_loading {
                (
                    "Cargando tablas…",
                    "Consultando el inventario de esta base de datos.",
                )
            } else {
                (
                    "Sin tablas en esta base de datos",
                    "El agente aún no ha enviado inventario para esta base de datos.",
                )
            };
            children.push(empty_state(title, detail).into_any_element());
        } else {
            for (index, table) in visible.iter().enumerate() {
                let is_selected = index == selected;
                let key = table_key(table);
                let expanded = self.tables.expanded_table.as_deref() == Some(key.as_str());
                let coverage = table_coverage(table.followed.as_ref());
                let native = native_classification_summary(&table.columns);
                let marker = if expanded { "▾" } else { "▸" };
                children.push(
                    selectable_row(format!("table-row-{key}"), is_selected)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_table(index, cx);
                        }))
                        .child(row_bar(is_selected))
                        .child(row_gutter(is_selected))
                        .child(cell_text(
                            &format!("{marker} {}", key),
                            theme().text,
                            None,
                            true,
                            11.0,
                        ))
                        .child(cell_text(
                            &format::format_count(table.columns.len() as i64),
                            theme().muted,
                            Some(80.0),
                            false,
                            11.0,
                        ))
                        .child(cell_text(
                            &native,
                            if native == "—" {
                                theme().faint
                            } else {
                                theme().accent
                            },
                            Some(190.0),
                            false,
                            10.5,
                        ))
                        .child(status_cell(
                            coverage.label(),
                            coverage_color(coverage),
                            Some(160.0),
                        ))
                        .into_any_element(),
                );
                if expanded {
                    children.push(render_column_expansion(table).into_any_element());
                }
            }
        }
        let list = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(list_head)
            .child(
                div()
                    .id("tables-list-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll[View::Databases.index()])
                    .children(children),
            );
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(header)
            .children(kept)
            .child(toolbar)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .gap(px(10.0))
                    .child(list)
                    .child(self.render_table_panel(now, cx)),
            )
    }

    fn render_table_panel(&self, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let Some(table) = self.tables.selected_table() else {
            return dash_section(
                "TABLA SELECCIONADA",
                "selecciona una tabla para ver su resumen".to_string(),
            )
            .flex_none()
            .w(px(340.0))
            .child(
                div()
                    .py(px(8.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().faint))
                    .whitespace_normal()
                    .child("Ninguna tabla seleccionada."),
            );
        };
        let key = table_key(table);
        let coverage = table_coverage(table.followed.as_ref());
        let mut content = div().flex().flex_col().gap(px(6.0)).flex_1().min_h_0();
        content = content.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme().text))
                        .child(key),
                )
                .child(status_cell(
                    coverage.label(),
                    coverage_color(coverage),
                    None,
                )),
        );
        if let Some(followed) = &table.followed {
            if !followed.label.trim().is_empty() {
                content = content.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme().muted))
                        .whitespace_normal()
                        .child(format!("Etiqueta: {}", followed.label)),
                );
            }
            if !followed.actions.is_empty() {
                content = content.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme().faint))
                        .truncate()
                        .child(format!("Acciones: {}", followed.actions.join(", "))),
                );
            }
            if coverage == TableCoverage::Pending {
                content = content.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme().warn))
                        .whitespace_normal()
                        .child(PENDING_HINT),
                );
            }
        }
        let mut ranges = div().flex().flex_wrap().items_center().gap(px(4.0));
        for range in TableRange::ALL {
            let active = self.tables.summary_range == range;
            ranges = ranges.child(
                div()
                    .id(SharedString::from(format!(
                        "table-summary-range-{}",
                        range.key()
                    )))
                    .flex()
                    .items_center()
                    .h(px(20.0))
                    .px(px(7.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(if active {
                        theme().sel_bar
                    } else {
                        theme().line2
                    }))
                    .bg(rgb(if active {
                        theme().selection
                    } else {
                        theme().bg3
                    }))
                    .cursor_pointer()
                    .text_size(px(10.0))
                    .text_color(rgb(if active { theme().text } else { theme().muted }))
                    .child(range.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_summary_range(range, cx);
                    }))
                    .hover(|style| {
                        style
                            .bg(rgb(theme().selection))
                            .border_color(rgb(theme().sel_bar))
                    }),
            );
        }
        content = content.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme().faint))
                        .child("RESUMEN"),
                )
                .child(ranges),
        );
        content = content.child(
            div()
                .text_size(px(9.5))
                .text_color(rgb(theme().faint))
                .child("t cambia el rango · resumen desde el seguimiento"),
        );
        if let Some(error) = &self.tables.summary_error {
            content = content.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(format!("No se pudo cargar el resumen: {error}")),
            );
        } else if self.tables.summary_loading {
            content = content.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .child("Cargando resumen…"),
            );
        } else if let Some(summary) = &self.tables.summary {
            content = content
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme().text))
                        .whitespace_normal()
                        .child(summary_headline(summary, now)),
                )
                .child(summary_list("POR ACCIÓN", action_count_rows(summary)))
                .child(summary_list("POR PRINCIPAL", principal_count_rows(summary)));
        } else {
            content = content.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .child("Sin resumen para esta tabla."),
            );
        }
        content = content.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    action_button("table-panel-events", "Ver eventos", theme().accent)
                        .on_click(cx.listener(|this, _, _, cx| this.open_table_events(cx))),
                )
                .child(
                    div()
                        .text_size(px(9.5))
                        .text_color(rgb(theme().faint))
                        .child("v · filtra el registro por objeto"),
                ),
        );
        dash_section(
            "TABLA SELECCIONADA",
            format!("{} · {}", table_key(table), coverage.label()),
        )
        .flex_none()
        .w(px(340.0))
        .min_h_0()
        .child(
            div()
                .id("table-panel-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(content),
        )
    }

    fn render_follow_form(&self, cx: &mut Context<Self>) -> Div {
        let Some(form) = self.tables.follow_form.as_ref() else {
            return div();
        };
        let title = if form.editing {
            "EDITAR SEGUIMIENTO"
        } else {
            "SEGUIR TABLA"
        };
        let header = view_header(
            title,
            format!(
                "{} / {} · {}.{}",
                form.instance_id, form.database_name, form.schema_name, form.table_name
            ),
            "Espacio/clic alterna acciones · Tab/↑↓ campo · Enter guardar · Esc cancelar",
        );
        let mut rows: Vec<AnyElement> = Vec::new();
        for (index, action) in FOLLOW_ACTIONS.iter().enumerate() {
            let active = form.active == index;
            let on = form.toggles[index];
            rows.push(
                div()
                    .id(SharedString::from(format!("follow-action-{index}")))
                    .flex()
                    .items_center()
                    .h(px(32.0))
                    .border_b_1()
                    .border_color(rgb(theme().line))
                    .bg(rgb(if active {
                        theme().selection
                    } else {
                        theme().bg
                    }))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.click_follow_toggle(index, cx);
                    }))
                    .child(
                        div()
                            .flex_none()
                            .w(px(W_BAR))
                            .h(px(31.0))
                            .bg(rgb(if active { theme().sel_bar } else { theme().bg })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(180.0))
                            .px(px(10.0))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(if active { theme().text } else { theme().muted }))
                            .child(*action),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.0))
                            .text_color(rgb(if on { theme().success } else { theme().muted }))
                            .child(if on { "[x] Sí" } else { "[ ] No" }),
                    )
                    .into_any_element(),
            );
        }
        let label_active = form.label_active();
        rows.push(
            div()
                .id("follow-label-row")
                .flex()
                .items_center()
                .gap(px(8.0))
                .py(px(8.0))
                .child(
                    div()
                        .flex_none()
                        .w(px(180.0))
                        .text_size(px(11.5))
                        .text_color(rgb(if label_active {
                            theme().text
                        } else {
                            theme().muted
                        }))
                        .child("Etiqueta (opcional)"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .id("follow-label-box")
                                .flex()
                                .items_center()
                                .h(px(30.0))
                                .flex_1()
                                .min_w_0()
                                .px(px(8.0))
                                .border_1()
                                .border_color(rgb(if label_active {
                                    theme().sel_bar
                                } else {
                                    theme().line2
                                }))
                                .rounded_sm()
                                .bg(rgb(if label_active {
                                    theme().selection
                                } else {
                                    theme().bg2
                                }))
                                .cursor_pointer()
                                .text_size(px(12.0))
                                .text_color(rgb(theme().text))
                                .child(self.text_field(
                                    FieldId::FollowLabel,
                                    "etiqueta opcional…",
                                    cx,
                                ))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    window.focus(&this.focus_handle, cx);
                                    this.click_follow_label(cx);
                                })),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(10.5))
                                .text_color(rgb(theme().faint))
                                .child(form.label_counter()),
                        ),
                )
                .into_any_element(),
        );
        let status = if form.submitting {
            Some(("Guardando…".to_string(), theme().accent))
        } else {
            form.error.clone().map(|error| (error, theme().danger))
        };
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pt(px(10.0))
            .child(
                action_button("follow-save", "Guardar", theme().success)
                    .on_click(cx.listener(|this, _, _, cx| this.save_follow_form(cx))),
            )
            .child(
                action_button("follow-cancel", "Cancelar", theme().muted)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_follow_form(cx))),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .child("Enter guardar · Esc cancelar · etiqueta máx. 64 caracteres"),
            );
        let mut view = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .max_w(px(820.0))
            .child(header)
            .child(div().flex().flex_col().children(rows));
        if let Some((text, color)) = status {
            view = view.child(
                div()
                    .pt(px(6.0))
                    .text_size(px(11.0))
                    .text_color(rgb(color))
                    .whitespace_normal()
                    .child(text),
            );
        }
        view.child(buttons)
    }
}

fn render_column_expansion(table: &InventoryTable) -> Div {
    let mut rows: Vec<AnyElement> = Vec::new();
    rows.push(
        div()
            .flex()
            .items_center()
            .h(px(22.0))
            .px(px(14.0))
            .text_size(px(9.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(theme().faint))
            .child(div().flex_1().min_w_0().child("COLUMNA"))
            .child(div().flex_none().w(px(130.0)).child("TIPO"))
            .child(div().flex_none().w(px(56.0)).child("NULO"))
            .child(div().flex_none().w(px(76.0)).child("COMPUTADA"))
            .child(div().flex_1().min_w_0().child("CLASIFICACIÓN NATIVA"))
            .into_any_element(),
    );
    if table.columns.is_empty() {
        rows.push(
            div()
                .px(px(14.0))
                .py(px(8.0))
                .text_size(px(11.0))
                .text_color(rgb(theme().faint))
                .child("Sin columnas en el inventario.")
                .into_any_element(),
        );
    } else {
        for column in &table.columns {
            let native = native_classification_detail(column);
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .h(px(22.0))
                    .px(px(14.0))
                    .border_t_1()
                    .border_color(rgb(theme().line))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(10.5))
                            .text_color(rgb(theme().text))
                            .child(format!("{} ({})", column.name, column.ordinal)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(130.0))
                            .truncate()
                            .text_size(px(10.5))
                            .text_color(rgb(theme().muted))
                            .child(column.data_type.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(56.0))
                            .text_size(px(10.5))
                            .text_color(rgb(theme().muted))
                            .child(if column.nullable { "sí" } else { "no" }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(76.0))
                            .text_size(px(10.5))
                            .text_color(rgb(theme().muted))
                            .child(if column.is_computed { "sí" } else { "no" }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(10.5))
                            .text_color(rgb(if native == "—" {
                                theme().faint
                            } else {
                                theme().accent
                            }))
                            .child(native),
                    )
                    .into_any_element(),
            );
        }
    }
    div()
        .flex()
        .flex_col()
        .bg(rgb(theme().bg2))
        .border_b_1()
        .border_color(rgb(theme().line2))
        .children(rows)
}

fn summary_list(title: &str, rows: Vec<(String, i64)>) -> Div {
    let mut section = div().flex().flex_col().gap(px(2.0)).child(
        div()
            .text_size(px(9.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(theme().faint))
            .child(title.to_string()),
    );
    if rows.is_empty() {
        section = section.child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme().faint))
                .child("Sin eventos en este rango."),
        );
    } else {
        for (name, count) in rows {
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(18.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(10.5))
                            .text_color(rgb(theme().text))
                            .child(if name.is_empty() {
                                "—".to_string()
                            } else {
                                name
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(10.5))
                            .text_color(rgb(theme().muted))
                            .child(format::format_count(count)),
                    ),
            );
        }
    }
    section
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(
        schema: &str,
        name: &str,
        followed: Option<FollowedSummary>,
        columns: Vec<InventoryColumn>,
    ) -> InventoryTable {
        InventoryTable {
            schema_name: schema.to_string(),
            table_name: name.to_string(),
            columns,
            followed,
        }
    }

    fn column(name: &str, label: &str) -> InventoryColumn {
        InventoryColumn {
            name: name.to_string(),
            data_type: "nvarchar".to_string(),
            nullable: true,
            sensitivity_label: label.to_string(),
            ..InventoryColumn::default()
        }
    }

    fn followed(status: &str, actions: &[&str], label: &str) -> FollowedSummary {
        FollowedSummary {
            actions: actions.iter().map(|action| action.to_string()).collect(),
            label: label.to_string(),
            status: status.to_string(),
            ..FollowedSummary::default()
        }
    }

    fn listed(name: &str, status: &str, updated_at: &str) -> InventoryDatabase {
        InventoryDatabase {
            instance_id: "a".into(),
            database_name: name.into(),
            updated_at: updated_at.into(),
            status: status.into(),
            ..InventoryDatabase::default()
        }
    }

    #[test]
    fn every_status_has_plain_words_a_group_and_what_to_do() {
        use DatabaseState as S;
        for (status, state, group, label, help, read) in [
            ("read", S::Read, StateGroup::Read, "leída", "", false),
            (
                "no_permission",
                S::NoPermission,
                StateGroup::NotReadable,
                "sin permiso",
                "agent-permissions",
                true,
            ),
            (
                "offline",
                S::Offline,
                StateGroup::NotReadable,
                "fuera de línea",
                "en línea",
                true,
            ),
            (
                "system",
                S::System,
                StateGroup::System,
                "de sistema",
                "No hay que hacer nada",
                false,
            ),
            (
                "error",
                S::Error,
                StateGroup::NotReadable,
                "con error",
                "Registros de agentes",
                true,
            ),
            (
                "unknown",
                S::NotReported,
                StateGroup::NotReported,
                "sin informar",
                "Actualízalo",
                false,
            ),
        ] {
            assert_eq!(S::from_status(status), Some(state), "{status}");
            assert_eq!(state.group(), group, "{status}");
            assert_eq!(state.label(), label);
            assert!(state.guidance().contains(help), "{status}");
            assert_eq!(state.offers_read(), read, "{status}");
        }
        assert!(S::NoPermission.guidance().contains("Leer bases ahora"));
        assert_eq!(S::from_status("new_reason"), Some(S::Error));
        assert_eq!(S::from_status(""), None);
    }

    #[test]
    fn counts_separate_read_not_readable_and_system_and_the_filter_keeps_one_group() {
        let mut state = TablesState::new();
        state.inventory_databases = Some(vec![
            listed("hr", "no_permission", ""),
            listed("master", "system", ""),
            listed("old", "offline", "2026-01-01T00:00:00Z"),
            listed("sales", "read", "2026-05-01T00:00:00Z"),
        ]);
        let rows = state.visible_database_rows(&[]);
        assert_eq!(
            state_summary(&rows).as_deref(),
            Some("4 bases · 1 leídas · 2 no legibles · 1 de sistema")
        );
        state.state_filter = Some(StateGroup::NotReadable);
        let names: Vec<String> = state
            .visible_database_rows(&[])
            .into_iter()
            .map(|row| row.database_name)
            .collect();
        assert_eq!(names, ["hr", "old"]);
        state.state_filter = None;
        // Never read and not readable has nothing to open; old data does.
        assert!(!rows[0].opens_tables());
        assert!(rows[2].opens_tables());
        assert!(rows[3].opens_tables());
    }

    #[test]
    fn an_older_server_shows_no_states() {
        let rows = merge_database_rows(&[listed("hr", "", "2026-05-01T00:00:00Z")], &[]);
        assert_eq!(state_summary(&rows), None);
        assert!(rows[0].opens_tables());
    }

    #[test]
    fn merged_database_rows_keep_inventory_and_mark_event_only_as_sin_inventario() {
        let inventory = vec![InventoryDatabase {
            status: String::new(),
            reported_at: None,
            instance_id: "sql-01".to_string(),
            database_name: "Sales".to_string(),
            tables: 4,
            columns: 20,
            updated_at: "2026-03-05T14:00:00Z".to_string(),
        }];
        let events = vec![
            Database {
                instance_id: "sql-01".to_string(),
                database_name: "Sales".to_string(),
                event_count: 5,
                last_event_at: Some("2026-03-05T14:30:00Z".to_string()),
            },
            Database {
                instance_id: "sql-01".to_string(),
                database_name: "Legacy".to_string(),
                event_count: 2,
                last_event_at: None,
            },
        ];
        let rows = merge_database_rows(&inventory, &events);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].database_name, "Legacy");
        assert!(!rows[0].in_inventory);
        assert_eq!(rows[0].tables, None);
        assert_eq!(rows[0].event_count, 2);
        assert_eq!(rows[1].database_name, "Sales");
        assert!(rows[1].in_inventory);
        assert_eq!(rows[1].tables, Some(4));
        assert_eq!(rows[1].columns, Some(20));
        assert_eq!(rows[1].event_count, 5);
        assert_eq!(rows[1].updated_at.as_deref(), Some("2026-03-05T14:00:00Z"));

        let mut state = TablesState::new();
        state.inventory_databases = Some(inventory);
        state.database_filter = "sin inventario".to_string();
        let filtered = state.visible_database_rows(&events);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].database_name, "Legacy");
        assert_eq!(
            state.selected_database_row(&events).unwrap().database_name,
            "Legacy"
        );
    }

    #[test]
    fn native_classification_summary_and_detail_use_column_labels() {
        assert_eq!(native_classification_summary(&[]), "—");
        assert_eq!(
            native_classification_summary(&[
                column("a", "Alto"),
                column("b", ""),
                column("c", "Alto"),
                column("d", "Medio"),
            ]),
            "Alto, Medio"
        );
        let full = InventoryColumn {
            name: "email".to_string(),
            sensitivity_label: "Alto".to_string(),
            sensitivity_information_type: "Contacto".to_string(),
            sensitivity_rank: "3".to_string(),
            ..InventoryColumn::default()
        };
        assert_eq!(native_classification_detail(&full), "Alto · Contacto · 3");
        let empty = InventoryColumn::default();
        assert_eq!(native_classification_detail(&empty), "—");
    }

    #[test]
    fn follow_form_prefills_toggles_label_counter_and_validates_body() {
        let mut fresh = FollowForm::new("sql-01", "Sales", "dbo", "Clientes", None);
        assert!(!fresh.editing);
        assert_eq!(
            fresh.selected_actions(),
            vec!["SELECT", "INSERT", "UPDATE", "DELETE"]
        );
        assert_eq!(
            fresh.body().unwrap(),
            serde_json::json!({
                "instance_id": "sql-01",
                "database_name": "Sales",
                "schema_name": "dbo",
                "table_name": "Clientes",
                "actions": ["DELETE", "INSERT", "SELECT", "UPDATE"],
                "label": "",
            })
        );
        fresh.toggle(1); // INSERT off
        fresh.label = format!("  {}  ", "ñ".repeat(65));
        assert_eq!(fresh.label_counter(), "69/64");
        assert_eq!(
            fresh.body().unwrap_err(),
            "La etiqueta debe tener como máximo 64 caracteres"
        );
        fresh.label = format!("  {}  ", "ñ".repeat(60));
        let body = fresh.body().unwrap();
        assert_eq!(
            body["actions"],
            serde_json::json!(["DELETE", "SELECT", "UPDATE"])
        );
        assert_eq!(body["label"], "ñ".repeat(60));

        for toggle in &mut fresh.toggles {
            *toggle = false;
        }
        assert_eq!(fresh.body().unwrap_err(), "Selecciona al menos una acción");

        let existing = followed("pending", &["DELETE", "SELECT"], "CRM");
        let edit = FollowForm::new("sql-01", "Sales", "dbo", "Clientes", Some(&existing));
        assert!(edit.editing);
        assert_eq!(edit.toggles, [true, false, false, true]);
        assert_eq!(edit.label, "CRM");
        assert_eq!(edit.label_counter(), "3/64");
    }

    #[test]
    fn follow_form_keys_toggle_only_toggles_and_ignore_label_typing() {
        let mut form = FollowForm::new("sql-01", "Sales", "dbo", "Clientes", None);
        assert_eq!(
            form.handle_key("space", false, false, false, false),
            FollowKey::Changed
        );
        assert!(!form.toggles[0]);
        assert_eq!(
            form.handle_key("enter", false, false, false, true),
            FollowKey::Ignored
        );
        assert_eq!(
            form.handle_key("escape", false, false, false, false),
            FollowKey::Cancel
        );
        // Move to the label field: printable keys and global shortcuts are
        // ignored here (the shared text input owns typing; the view consumes
        // the key event so shortcuts never fire).
        for _ in 0..FOLLOW_LABEL_FIELD {
            assert_eq!(
                form.handle_key("tab", false, false, false, false),
                FollowKey::Changed
            );
        }
        assert!(form.label_active());
        for key in ["space", "f", "1", "t", "r", "d", "v", "s"] {
            assert_eq!(
                form.handle_key(key, false, false, false, false),
                FollowKey::Ignored,
                "{key}"
            );
        }
        assert!(form.label.is_empty());
        assert!(form.selected_actions().len() == 3);
        assert_eq!(
            form.handle_key("enter", false, false, false, false),
            FollowKey::Submit
        );
        form.submitting = true;
        assert_eq!(
            form.handle_key("escape", false, false, false, false),
            FollowKey::Ignored
        );
    }

    #[test]
    fn state_transitions_select_database_load_tables_open_follow_form_and_save() {
        let mut state = TablesState::new();
        assert_eq!(state.key_scope(), TablesKeyScope::DatabaseList);
        state.begin_open_database("sql-01".into(), "Sales".into());
        assert_eq!(state.key_scope(), TablesKeyScope::TableList);
        assert_eq!(state.open_database.as_ref().unwrap().database_name, "Sales");
        assert!(state.tables.is_none());

        state.apply_tables(vec![
            table("dbo", "Clientes", None, vec![column("id", "")]),
            table("dbo", "Pedidos", None, vec![]),
        ]);
        assert_eq!(state.selected_table().unwrap().table_name, "Clientes");
        assert_eq!(
            state.summary_target_for_selected().unwrap(),
            SummaryTarget {
                instance_id: "sql-01".into(),
                database_name: "Sales".into(),
                schema_name: "dbo".into(),
                table_name: "Clientes".into(),
                range: TableRange::Last24h,
            }
        );
        assert!(state.open_follow_form());
        assert_eq!(state.key_scope(), TablesKeyScope::FollowForm);
        let mut form = state.follow_form.take().unwrap();
        assert!(!form.editing);
        form.toggle(2); // UPDATE off
        form.label = "PII".into();
        let body = form.body().unwrap();
        assert_eq!(body["schema_name"], "dbo");
        assert_eq!(body["table_name"], "Clientes");
        assert_eq!(
            body["actions"],
            serde_json::json!(["DELETE", "INSERT", "SELECT"])
        );
        assert_eq!(body["label"], "PII");

        // Save succeeded: server returns the row followed and pending; the
        // next table load preserves the selected table and exposes coverage.
        state.apply_tables(vec![
            table("dbo", "Clientes", None, vec![column("id", "")]),
            table(
                "dbo",
                "Pedidos",
                Some(followed("pending", &["SELECT"], "PII")),
                vec![],
            ),
        ]);
        assert_eq!(state.selected_table().unwrap().table_name, "Clientes");
        assert_eq!(state.key_scope(), TablesKeyScope::TableList);
        state.select_table(1);
        assert_eq!(state.selected_table().unwrap().table_name, "Pedidos");
        assert_eq!(
            table_coverage(state.selected_table().unwrap().followed.as_ref()),
            TableCoverage::Pending
        );
        assert_eq!(
            table_coverage(state.selected_table().unwrap().followed.as_ref()).label(),
            "seguida-pendiente"
        );
        state.open_follow_form();
        assert!(state.follow_form.as_ref().unwrap().editing);
        state.follow_form = None;

        state.table_filter = "client".into();
        assert_eq!(state.visible_tables().len(), 1);
        assert_eq!(state.visible_tables()[0].table_name, "Clientes");
        state.table_filter.clear();
        assert_eq!(state.visible_tables().len(), 2);

        state.close_database();
        assert!(state.open_database.is_none());
        assert!(state.tables.is_none());
        assert_eq!(state.key_scope(), TablesKeyScope::DatabaseList);
    }

    #[test]
    fn key_scope_marks_search_and_follow_form_so_shortcuts_are_gated() {
        let mut state = TablesState::new();
        assert_eq!(state.key_scope(), TablesKeyScope::DatabaseList);
        state.database_search_focused = true;
        assert_eq!(state.key_scope(), TablesKeyScope::DatabaseSearch);
        state.blur_search();
        state.begin_open_database("sql-01".into(), "Sales".into());
        assert_eq!(state.key_scope(), TablesKeyScope::TableList);
        state.table_search_focused = true;
        assert_eq!(state.key_scope(), TablesKeyScope::TableSearch);
        state.apply_tables(vec![table("dbo", "Clientes", None, vec![])]);
        assert!(state.open_follow_form());
        state.table_search_focused = true;
        state.database_search_focused = true;
        assert_eq!(
            state.key_scope(),
            TablesKeyScope::FollowForm,
            "an open follow form owns the keyboard even if a search flag was stale"
        );
        state.reset_view();
        assert_eq!(state.key_scope(), TablesKeyScope::DatabaseList);
        assert!(!state.search_is_focused());
    }

    #[test]
    fn summary_formatting_uses_spanish_counts_and_last_event() {
        let now = format::parse_time("2026-03-05T14:35:00Z").unwrap();
        let summary = TableSummary {
            range: "24h".into(),
            events: 3,
            last_event_at: Some("2026-03-05T14:30:00Z".into()),
            by_action: vec![
                api::TableActionCount {
                    action: "SELECT".into(),
                    count: 2,
                },
                api::TableActionCount {
                    action: "UPDATE".into(),
                    count: 1,
                },
            ],
            by_principal: vec![
                api::TablePrincipalCount {
                    principal: "sa".into(),
                    count: 2,
                },
                api::TablePrincipalCount {
                    principal: "app".into(),
                    count: 1,
                },
            ],
        };
        assert_eq!(
            summary_headline(&summary, now),
            "3 eventos · último evento hace 5 min"
        );
        assert_eq!(
            action_count_rows(&summary),
            vec![("SELECT".to_string(), 2), ("UPDATE".to_string(), 1)]
        );
        assert_eq!(
            principal_count_rows(&summary),
            vec![("sa".to_string(), 2), ("app".to_string(), 1)]
        );
        let empty = TableSummary::default();
        assert_eq!(summary_headline(&empty, now), "0 eventos · último evento —");
        assert!(action_count_rows(&empty).is_empty());
        assert!(principal_count_rows(&empty).is_empty());
        assert_eq!(
            PENDING_HINT,
            "Aplique el script para el DBA y espere eventos"
        );
    }
}
