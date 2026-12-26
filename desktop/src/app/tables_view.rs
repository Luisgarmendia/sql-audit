//! Bases de datos / tablas view: inventory database list, tables of the open
//! database, follow forms and the per-table summary panel.

use super::*;
use crate::api::{
    Database, FollowedObject, FollowedSummary, InventoryColumn, InventoryDatabase, InventoryTable,
    RowCountDatabase, TableRange, TableSummary,
};
use crate::text_edit::EditState;
use std::collections::{BTreeMap, HashSet};

pub(super) fn pending_hint() -> &'static str {
    i18n::t("tables_view.pending_hint")
}
pub(super) const PROCEDURE_EVENTS_LIMIT: usize = 500;

pub(super) fn row_counts_toggle_label() -> &'static str {
    i18n::t("tables_view.row_counts_toggle")
}
pub(super) fn row_counts_cost_warning() -> &'static str {
    i18n::t("tables_view.row_counts_cost_warning")
}
pub(super) fn row_counts_disable_note() -> &'static str {
    i18n::t("tables_view.row_counts_disable_note")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowCountsStatus {
    Disabled,
    Pending,
    Active,
}

pub(super) fn row_counts_status(item: Option<&RowCountDatabase>) -> RowCountsStatus {
    match item {
        None => RowCountsStatus::Disabled,
        Some(item) if item.script_applied => RowCountsStatus::Active,
        Some(_) => RowCountsStatus::Pending,
    }
}

pub(super) fn row_counts_status_label(status: RowCountsStatus) -> &'static str {
    match status {
        RowCountsStatus::Disabled => i18n::t("tables_view.status_disabled"),
        RowCountsStatus::Pending => i18n::t("tables_view.status_pending"),
        RowCountsStatus::Active => i18n::t("tables_view.status_active"),
    }
}

pub(super) fn row_counts_status_color(status: RowCountsStatus) -> u32 {
    match status {
        RowCountsStatus::Disabled => theme().faint,
        RowCountsStatus::Pending => theme().warn,
        RowCountsStatus::Active => theme().success,
    }
}

pub(super) fn row_counts_last_batch_line(
    item: &RowCountDatabase,
    now: DateTime<Utc>,
) -> Option<String> {
    if !item.script_applied {
        return None;
    }
    let at = item.last_batch_at.as_deref()?;
    Some(i18n::t_fmt(
        "tables_view.last_batch",
        &[("time", &format::format_relative(at, now))],
    ))
}

pub(super) fn row_counts_save_error_text(error: &str) -> String {
    i18n::t_fmt("tables_view.save_error", &[("error", error)])
}

pub(super) fn row_count_for<'a>(
    rows: &'a [RowCountDatabase],
    instance_id: &str,
    database_name: &str,
) -> Option<&'a RowCountDatabase> {
    rows.iter()
        .find(|row| row.instance_id == instance_id && row.database_name == database_name)
}

pub(super) fn apply_row_count_toggle(
    rows: &mut Option<Vec<RowCountDatabase>>,
    item: RowCountDatabase,
) {
    let list = rows.get_or_insert_with(Vec::new);
    list.retain(|row| {
        !(row.instance_id == item.instance_id && row.database_name == item.database_name)
    });
    if item.enabled {
        list.push(item);
        list.sort_by(|a, b| {
            (a.instance_id.as_str(), a.database_name.as_str())
                .cmp(&(b.instance_id.as_str(), b.database_name.as_str()))
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TablesKeyScope {
    FollowForm,
    ProcedureForm,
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
                i18n::t("tables_view.inventory")
            } else {
                i18n::t("tables_view.no_inventory")
            }
        );
        matches_filter(&haystack, filter)
    }
}

/// One entry of the grouped Bases de datos list: an instance group header or
/// one of its database rows (only visible while the group is expanded).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DatabaseEntry {
    Group { instance_id: String, expanded: bool },
    Database(DatabaseRow),
}

/// Rows of one instance in the grouped list, expanded unless the operator
/// collapsed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DatabaseGroup {
    pub instance_id: String,
    pub expanded: bool,
    pub rows: Vec<DatabaseRow>,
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
            Self::Read => i18n::t("tables_view.state_read"),
            Self::NoPermission => i18n::t("tables_view.state_no_permission"),
            Self::Offline => i18n::t("tables_view.state_offline"),
            Self::System => i18n::t("tables_view.state_system"),
            Self::Error => i18n::t("tables_view.state_error"),
            Self::NotReported => i18n::t("tables_view.state_not_reported"),
        }
    }

    pub(super) fn guidance(self) -> &'static str {
        match self {
            Self::Read => "",
            Self::NoPermission => i18n::t("tables_view.guidance_no_permission"),
            Self::Offline => i18n::t("tables_view.guidance_offline"),
            Self::System => i18n::t("tables_view.guidance_system"),
            Self::Error => i18n::t("tables_view.guidance_error"),
            Self::NotReported => i18n::t("tables_view.guidance_not_reported"),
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
            Self::Read => i18n::t("tables_view.group_read"),
            Self::NotReadable => i18n::t("tables_view.group_not_readable"),
            Self::System => i18n::t("tables_view.group_system"),
            Self::NotReported => i18n::t("tables_view.group_not_reported"),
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

/// Groups merged database rows by instance; expanded by default.
pub(super) fn group_database_rows(
    rows: Vec<DatabaseRow>,
    collapsed: &HashSet<String>,
) -> Vec<DatabaseGroup> {
    let mut grouped: BTreeMap<String, Vec<DatabaseRow>> = BTreeMap::new();
    for row in rows {
        grouped
            .entry(row.instance_id.clone())
            .or_default()
            .push(row);
    }
    grouped
        .into_iter()
        .map(|(instance_id, rows)| {
            let expanded = !collapsed.contains(&instance_id);
            DatabaseGroup {
                instance_id,
                expanded,
                rows,
            }
        })
        .collect()
}

/// Notice naming the categories the instance lacks, because DML/EXECUTE come
/// from `dml` and DDL from `ddl` in the general audit.
pub(super) fn category_notice(categories: &[String]) -> Option<String> {
    let has = |name: &str| {
        categories
            .iter()
            .any(|category| category.eq_ignore_ascii_case(name))
    };
    match (has("dml"), has("ddl")) {
        (true, true) => None,
        (false, false) => Some(
            i18n::t("tables_view.missing_both_categories").to_string(),
        ),
        (false, true) => Some(
            i18n::t("tables_view.missing_dml_category").to_string(),
        ),
        (true, false) => Some(
            i18n::t("tables_view.missing_ddl_category").to_string(),
        ),
    }
}

/// Header counts by state; `None` when no row carries one (older server).
pub(super) fn state_summary(rows: &[DatabaseRow]) -> Option<String> {
    rows.iter().find_map(DatabaseRow::state)?;
    let count = |group| rows.iter().filter(|row| row.in_group(group)).count();
    let mut summary = i18n::t_fmt(
        "tables_view.state_summary",
        &[
            ("bases", &rows.len().to_string()),
            ("read", &count(StateGroup::Read).to_string()),
            ("unreadable", &count(StateGroup::NotReadable).to_string()),
            ("system", &count(StateGroup::System).to_string()),
        ],
    );
    let unreported = count(StateGroup::NotReported);
    if unreported > 0 {
        summary.push_str(&i18n::t_fmt(
            "tables_view.state_summary_unreported",
            &[("count", &unreported.to_string())],
        ));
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
            TableCoverage::NotFollowed => i18n::t("tables_view.coverage_not_followed"),
            TableCoverage::Covered => i18n::t("tables_view.coverage_covered"),
            TableCoverage::Pending => i18n::t("tables_view.coverage_pending"),
        }
    }
}

pub(super) fn coverage_from_status(status: &str) -> TableCoverage {
    if status.eq_ignore_ascii_case("covered") {
        TableCoverage::Covered
    } else {
        TableCoverage::Pending
    }
}

pub(super) fn table_coverage(followed: Option<&FollowedSummary>) -> TableCoverage {
    match followed {
        None => TableCoverage::NotFollowed,
        Some(followed) => coverage_from_status(&followed.status),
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

pub(super) fn procedure_key(procedure: &FollowedObject) -> String {
    procedure.object_key()
}

/// Followed stored procedures of one database, ordered by schema and name.
pub(super) fn followed_procedures_for(
    followed: &[FollowedObject],
    instance_id: &str,
    database_name: &str,
) -> Vec<FollowedObject> {
    let mut procedures: Vec<FollowedObject> = followed
        .iter()
        .filter(|object| {
            object.is_procedure()
                && object.instance_id == instance_id
                && object.database_name == database_name
        })
        .cloned()
        .collect();
    procedures.sort_by(|a, b| {
        a.schema_name
            .to_lowercase()
            .cmp(&b.schema_name.to_lowercase())
            .then_with(|| {
                a.table_name
                    .to_lowercase()
                    .cmp(&b.table_name.to_lowercase())
            })
    });
    procedures
}

/// Executions (`EXECUTE`) of a procedure summary in its range.
pub(super) fn procedure_execute_count(summary: &TableSummary) -> i64 {
    summary
        .by_action
        .iter()
        .find(|row| row.action.eq_ignore_ascii_case("EXECUTE"))
        .map_or(0, |row| row.count)
}

/// Distinct accounts (`by_principal`) of a procedure summary.
pub(super) fn procedure_account_count(summary: &TableSummary) -> usize {
    summary
        .by_principal
        .iter()
        .filter(|row| !row.principal.trim().is_empty())
        .count()
}

/// Latest executions of a procedure, newest first, capped to `limit`.
pub(super) fn latest_executions(events: &[Event], limit: usize) -> Vec<&Event> {
    let mut rows: Vec<&Event> = events.iter().collect();
    rows.sort_by(|a, b| b.occurred_at.cmp(&a.occurred_at));
    rows.truncate(limit);
    rows
}

/// Events query of a followed procedure's panel: only `EXECUTE` events of the
/// object in the last 24 h, up to 500 rows.
pub(super) fn procedure_events_filters(
    instance_id: &str,
    database_name: &str,
    object_key: &str,
) -> Filters {
    let mut filters = Filters::cleared();
    filters.instance = Some(instance_id.to_string());
    filters.database = Some(database_name.to_string());
    filters.object = Some(object_key.to_string());
    filters.action = Some("EXECUTE".to_string());
    filters.range = RangePreset::Last24h;
    filters.limit = Some(PROCEDURE_EVENTS_LIMIT);
    filters.grouped = false;
    filters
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
    Submit,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FollowForm {
    pub instance_id: String,
    pub database_name: String,
    pub schema_name: String,
    pub table_name: String,
    pub label: String,
    pub label_edit: EditState,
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
        Self {
            instance_id: instance_id.to_string(),
            database_name: database_name.to_string(),
            schema_name: schema_name.to_string(),
            table_name: table_name.to_string(),
            label: followed.map(|row| row.label.clone()).unwrap_or_default(),
            label_edit: EditState::default(),
            editing: followed.is_some(),
            submitting: false,
            error: None,
        }
    }

    pub(super) fn label_active(&self) -> bool {
        !self.submitting
    }

    pub(super) fn label_counter(&self) -> String {
        format!(
            "{}/{}",
            self.label.chars().count(),
            api::MAX_FOLLOWED_LABEL_RUNES
        )
    }

    pub(super) fn body(&self) -> Result<Value, String> {
        api::followed_table_body(
            &self.instance_id,
            &self.database_name,
            &self.schema_name,
            &self.table_name,
            &self.label,
        )
    }

    /// Keys that are not text editing of the label field. Printable characters
    /// of the label arrive through the shared text input; while the form is
    /// open `TablesKeyScope::FollowForm` keeps global shortcuts out.
    pub(super) fn handle_key(
        &mut self,
        key: &str,
        _shift: bool,
        _primary: bool,
        _alt: bool,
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
            _ => FollowKey::Ignored,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProcedureField {
    Schema,
    Name,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProcedureKey {
    Ignored,
    Changed,
    Submit,
    Blur,
}

/// Non-modal form of the open database pane: follow a stored procedure by
/// schema and name (default schema `dbo`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ProcedureForm {
    pub schema_name: String,
    pub schema_edit: EditState,
    pub procedure_name: String,
    pub name_edit: EditState,
    pub active: ProcedureField,
    pub focused: bool,
    pub submitting: bool,
    pub error: Option<String>,
}

impl Default for ProcedureForm {
    fn default() -> Self {
        Self {
            schema_name: "dbo".to_string(),
            schema_edit: EditState::default(),
            procedure_name: String::new(),
            name_edit: EditState::default(),
            active: ProcedureField::Name,
            focused: false,
            submitting: false,
            error: None,
        }
    }
}

impl ProcedureForm {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn body(&self, instance_id: &str, database_name: &str) -> Result<Value, String> {
        api::followed_procedure_body(
            instance_id,
            database_name,
            &self.schema_name,
            &self.procedure_name,
        )
    }

    pub(super) fn reset_after_save(&mut self) {
        *self = Self::default();
    }

    fn move_active(&mut self, _delta: isize) {
        self.active = match self.active {
            ProcedureField::Schema => ProcedureField::Name,
            ProcedureField::Name => ProcedureField::Schema,
        };
    }

    pub(super) fn handle_key(
        &mut self,
        key: &str,
        shift: bool,
        primary: bool,
        alt: bool,
        held: bool,
    ) -> ProcedureKey {
        if self.submitting {
            return ProcedureKey::Ignored;
        }
        if held && matches!(key, "enter" | "escape") {
            return ProcedureKey::Ignored;
        }
        match key {
            "escape" => ProcedureKey::Blur,
            "enter" => ProcedureKey::Submit,
            "tab" => {
                self.move_active(if shift { -1 } else { 1 });
                ProcedureKey::Changed
            }
            "up" | "down" if !primary && !alt => {
                self.move_active(if key == "up" { -1 } else { 1 });
                ProcedureKey::Changed
            }
            _ => ProcedureKey::Ignored,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct ProcedurePanelState {
    pub summary: Option<TableSummary>,
    pub events: Option<Vec<Event>>,
    pub loading: bool,
    pub error: Option<String>,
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
    pub selected_row: usize,
    pub collapsed_instances: HashSet<String>,
    pub state_filter: Option<StateGroup>,

    pub followed_objects: Option<Vec<FollowedObject>>,
    pub followed_loading: bool,
    pub followed_error: Option<String>,
    pub followed_generation: u64,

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

    pub procedure_form: ProcedureForm,
    pub procedure_panels: BTreeMap<String, ProcedurePanelState>,
    pub procedure_generation: u64,
    pub confirm_unfollow_procedure: Option<String>,

    pub summary_range: TableRange,
    pub summary: Option<TableSummary>,
    pub summary_loading: bool,
    pub summary_error: Option<String>,
    pub summary_generation: u64,
    pub summary_target: Option<SummaryTarget>,

    pub row_counts: Option<Vec<RowCountDatabase>>,
    pub row_counts_loading: bool,
    pub row_counts_error: Option<String>,
    pub row_counts_generation: u64,
    pub row_counts_saving: bool,
    pub row_counts_save_error: Option<String>,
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

    pub(super) fn procedure_form_focused(&self) -> bool {
        self.open_database.is_some() && self.procedure_form.focused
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
        } else if self.procedure_form.focused {
            TablesKeyScope::ProcedureForm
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
        self.reset_procedure_state();
        self.invalidate_summary();
        self.row_counts_saving = false;
        self.row_counts_save_error = None;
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
        self.reset_procedure_state();
        self.invalidate_summary();
        self.row_counts_saving = false;
        self.row_counts_save_error = None;
    }

    pub(super) fn reset_procedure_state(&mut self) {
        self.procedure_form = ProcedureForm::new();
        self.procedure_panels.clear();
        self.procedure_generation = self.procedure_generation.wrapping_add(1);
        self.confirm_unfollow_procedure = None;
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

    pub(super) fn visible_database_groups(
        &self,
        event_databases: &[Database],
    ) -> Vec<DatabaseGroup> {
        group_database_rows(
            self.visible_database_rows(event_databases),
            &self.collapsed_instances,
        )
    }

    pub(super) fn visible_database_entries(
        &self,
        event_databases: &[Database],
    ) -> Vec<DatabaseEntry> {
        let mut entries = Vec::new();
        for group in self.visible_database_groups(event_databases) {
            entries.push(DatabaseEntry::Group {
                instance_id: group.instance_id,
                expanded: group.expanded,
            });
            if group.expanded {
                entries.extend(group.rows.into_iter().map(DatabaseEntry::Database));
            }
        }
        entries
    }

    pub(super) fn toggle_instance_group(&mut self, instance_id: &str) -> bool {
        if self.collapsed_instances.remove(instance_id) {
            true
        } else {
            self.collapsed_instances.insert(instance_id.to_string());
            false
        }
    }

    pub(super) fn followed_procedures_for_open_database(&self) -> Vec<FollowedObject> {
        let Some(database) = &self.open_database else {
            return Vec::new();
        };
        followed_procedures_for(
            self.followed_objects.as_deref().unwrap_or(&[]),
            &database.instance_id,
            &database.database_name,
        )
    }

    pub(super) fn followed_count_for_instance(&self, instance_id: &str) -> usize {
        self.followed_objects
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .filter(|object| object.instance_id == instance_id)
            .count()
    }

    pub(super) fn selected_entry(&self, event_databases: &[Database]) -> Option<DatabaseEntry> {
        let entries = self.visible_database_entries(event_databases);
        if entries.is_empty() {
            None
        } else {
            Some(entries[self.selected_row.min(entries.len() - 1)].clone())
        }
    }

    pub(super) fn selected_database_row(
        &self,
        event_databases: &[Database],
    ) -> Option<DatabaseRow> {
        match self.selected_entry(event_databases)? {
            DatabaseEntry::Database(row) => Some(row),
            DatabaseEntry::Group { .. } => None,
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
        self.selected_row = 0;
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
            self.visible_database_entries(event_databases).len()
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
            let len = self.visible_database_entries(event_databases).len();
            if len == 0 {
                0
            } else {
                self.selected_row.min(len - 1)
            }
        }
    }

    pub(super) fn status_line(&self, event_databases: &[Database]) -> String {
        if let Some(database) = &self.open_database {
            i18n::t_fmt(
                "tables_view.status_line_tables",
                &[
                    ("instance", &database.instance_id),
                    ("database", &database.database_name),
                    ("visible", &self.visible_tables().len().to_string()),
                    ("range", self.summary_range.key()),
                ],
            )
        } else {
            let groups = self.visible_database_groups(event_databases);
            let bases: usize = groups.iter().map(|group| group.rows.len()).sum();
            i18n::t_fmt(
                "tables_view.status_line_databases",
                &[
                    ("bases", &bases.to_string()),
                    ("instances", &groups.len().to_string()),
                    ("range", self.summary_range.key()),
                ],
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
    i18n::t_fmt(
        "tables_view.summary_headline",
        &[
            ("events", &format::format_count(summary.events)),
            ("last", &last),
        ],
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
        self.fetch_followed_objects(cx);
        self.fetch_row_counts(cx);
        if self.tables.open_database.is_some() {
            self.fetch_inventory_tables(cx);
            self.ensure_selected_table_summary(cx);
            self.ensure_procedure_panels(cx);
        }
    }

    fn fetch_followed_objects(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.tables.followed_generation = self.tables.followed_generation.wrapping_add(1);
        let generation = self.tables.followed_generation;
        self.tables.followed_loading = true;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_followed_tables(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.tables.followed_generation != generation {
                    return;
                }
                this.tables.followed_loading = false;
                match result {
                    Ok(objects) => {
                        this.tables.followed_objects = Some(objects);
                        this.tables.followed_error = None;
                        if this.tables.open_database.is_some() {
                            this.tables.procedure_generation =
                                this.tables.procedure_generation.wrapping_add(1);
                            this.tables.procedure_panels.clear();
                            this.ensure_procedure_panels(cx);
                        }
                    }
                    Err(api::FetchError::Unauthorized) => this.on_unauthorized(),
                    Err(api::FetchError::Other(message)) => {
                        this.tables.followed_error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ensure_procedure_panels(&mut self, cx: &mut Context<Self>) {
        let procedures = self.tables.followed_procedures_for_open_database();
        let keys: Vec<String> = procedures.iter().map(procedure_key).collect();
        self.tables
            .procedure_panels
            .retain(|key, _| keys.contains(key));
        for procedure in procedures {
            let key = procedure_key(&procedure);
            if self.tables.procedure_panels.contains_key(&key) {
                continue;
            }
            self.tables.procedure_panels.insert(
                key.clone(),
                ProcedurePanelState {
                    loading: true,
                    ..ProcedurePanelState::default()
                },
            );
            self.start_procedure_panel_fetch(procedure, key, cx);
        }
    }

    fn start_procedure_panel_fetch(
        &mut self,
        procedure: FollowedObject,
        key: String,
        cx: &mut Context<Self>,
    ) {
        let Some(database) = self.tables.open_database.clone() else {
            return;
        };
        let generation = self.tables.procedure_generation;
        let Some(token) = self.token.clone() else {
            if let Some(panel) = self.tables.procedure_panels.get_mut(&key) {
                panel.loading = false;
                panel.error = Some(api::unauthorized_message().to_string());
            }
            cx.notify();
            return;
        };
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        let schema_name = procedure.schema_name.clone();
        let procedure_name = procedure.table_name.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let (summary, events) = executor
                .spawn(async move {
                    let summary = api::fetch_table_summary(
                        &api_base,
                        &token,
                        &tls,
                        &database.instance_id,
                        &database.database_name,
                        &schema_name,
                        &procedure_name,
                        TableRange::Last24h,
                    );
                    let filters = procedure_events_filters(
                        &database.instance_id,
                        &database.database_name,
                        &format!("{schema_name}.{procedure_name}"),
                    );
                    let events = api::fetch_events(&api_base, &token, &filters, 0, &tls);
                    (summary, events)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.tables.procedure_generation != generation {
                    return;
                }
                let mut unauthorized = false;
                if let Some(panel) = this.tables.procedure_panels.get_mut(&key) {
                    panel.loading = false;
                    panel.error = None;
                    match summary {
                        Ok(summary) => panel.summary = Some(summary),
                        Err(api::FetchError::Unauthorized) => unauthorized = true,
                        Err(api::FetchError::Other(message)) => panel.error = Some(message),
                    }
                    match events {
                        Ok(events) => panel.events = Some(events.items),
                        Err(api::FetchError::Unauthorized) => unauthorized = true,
                        Err(api::FetchError::Other(message)) => {
                            if panel.error.is_none() {
                                panel.error = Some(message);
                            }
                        }
                    }
                }
                if unauthorized {
                    this.on_unauthorized();
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn fetch_row_counts(&mut self, cx: &mut Context<Self>) {
        if self.startup_error.is_some() {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.tables.row_counts_generation = self.tables.row_counts_generation.wrapping_add(1);
        let generation = self.tables.row_counts_generation;
        self.tables.row_counts_loading = true;
        self.tables.row_counts_error = None;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_row_counts(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.tables.row_counts_generation != generation {
                    return;
                }
                this.tables.row_counts_loading = false;
                match result {
                    Ok(rows) => {
                        this.tables.row_counts = Some(rows);
                        this.tables.row_counts_error = None;
                    }
                    Err(message) if message == api::unauthorized_message() => {
                        this.on_unauthorized();
                    }
                    Err(message) => this.tables.row_counts_error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_row_counts_enabled(
        &mut self,
        instance_id: String,
        database_name: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(token) = self.token.clone() else {
            self.tables.row_counts_save_error = Some(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        if self.tables.row_counts_saving {
            return;
        }
        self.tables.row_counts_saving = true;
        self.tables.row_counts_save_error = None;
        self.set_notice(
            if enabled {
                i18n::t("tables_view.row_counts_enabling")
            } else {
                i18n::t("tables_view.row_counts_disabling")
            },
            theme().accent,
            cx,
        );
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let instance = instance_id.clone();
            let database = database_name.clone();
            let result = executor
                .spawn(async move {
                    api::set_row_counts(
                        &api_base,
                        &token,
                        &tls,
                        &instance,
                        &database,
                        enabled,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.tables.row_counts_saving = false;
                match result {
                    Ok(response) => {
                        apply_row_count_toggle(&mut this.tables.row_counts, response.item.clone());
                        if let Some(snapshot) = this.snapshot.as_mut() {
                            if let Some(instance) = snapshot
                                .instances
                                .iter_mut()
                                .find(|instance| instance.id == response.item.instance_id)
                            {
                                instance.categories = response.categories.clone();
                            }
                        }
                        this.tables.row_counts_save_error = None;
                        if response.item.enabled {
                            this.set_notice(
                                i18n::t_fmt(
                                    "tables_view.row_counts_enabled",
                                    &[("database", &response.item.database_name)],
                                ),
                                theme().success,
                                cx,
                            );
                        } else {
                            this.set_notice(
                                i18n::t_fmt(
                                    "tables_view.row_counts_disabled",
                                    &[("database", &response.item.database_name)],
                                ),
                                theme().warn,
                                cx,
                            );
                        }
                        this.fetch_row_counts(cx);
                    }
                    Err(message) if message == api::unauthorized_message() => {
                        this.on_unauthorized();
                    }
                    Err(message) => {
                        this.tables.row_counts_save_error = Some(message);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn download_row_counts_script(
        &mut self,
        instance_id: String,
        database_name: String,
        cx: &mut Context<Self>,
    ) {
        if self.deny_viewer(cx) {
            return;
        }
        let Some(token) = self.token.clone() else {
            self.set_notice(api::unauthorized_message(), theme().danger, cx);
            return;
        };
        let filename =
            crate::scripts::script_filename(&instance_id, &format!("row-counts-{database_name}"));
        self.set_notice(
            i18n::t_fmt(
                "tables_view.generating_script",
                &[("database", &database_name)],
            ),
            theme().accent,
            cx,
        );
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move {
                    api::fetch_row_counts_script(
                        &api_base,
                        &token,
                        &tls,
                        &instance_id,
                        &database_name,
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(text) => {
                    if this.save_dialog_open {
                        this.set_notice(
                            i18n::t("tables_view.save_dialog_open"),
                            theme().warn,
                            cx,
                        );
                    } else {
                        this.open_save_chooser(filename.clone(), PendingSave::Script { text }, cx);
                    }
                }
                Err(message) if message == api::unauthorized_message() => {
                    this.on_unauthorized();
                    cx.notify();
                }
                Err(message) => this.set_notice(
                    i18n::t_fmt(
                        "tables_view.script_error",
                        &[("message", &message)],
                    ),
                    theme().danger,
                    cx,
                ),
            });
        })
        .detach();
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
            self.tables.summary_error = Some(api::unauthorized_message().to_string());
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
            self.tables.visible_database_entries(event_databases).len()
        };
        if len == 0 {
            return;
        }
        let current = self.tables.selected_row.min(len - 1);
        let next = if delta < 0 {
            current.saturating_sub(1)
        } else {
            (current + 1).min(len - 1)
        };
        if next != current {
            self.tables.selected_row = next;
            self.scroll[View::Databases.index()].scroll_to_item(next);
            cx.notify();
        }
    }

    fn open_selected_database(&mut self, cx: &mut Context<Self>) {
        let entry = {
            let event_databases = self
                .snapshot
                .as_ref()
                .map(|snapshot| snapshot.databases.as_slice())
                .unwrap_or(&[]);
            self.tables.selected_entry(event_databases)
        };
        match entry {
            Some(DatabaseEntry::Group { instance_id, .. }) => {
                self.tables.toggle_instance_group(&instance_id);
                cx.notify();
            }
            Some(DatabaseEntry::Database(row)) => {
                // Its state and what to do are already on screen.
                if row.opens_tables() {
                    self.open_database_pane(row.instance_id, row.database_name, cx);
                }
            }
            None => {}
        }
    }

    fn set_state_filter(&mut self, filter: Option<StateGroup>, cx: &mut Context<Self>) {
        self.tables.state_filter = filter;
        self.tables.selected_row = 0;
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
        self.fetch_row_counts(cx);
        self.fetch_inventory_tables(cx);
        self.ensure_procedure_panels(cx);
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
        self.tables.procedure_form.focused = false;
        self.tables.database_search_focused = true;
        self.search_focused = false;
        self.dropdown.close();
        cx.notify();
    }

    fn focus_table_search(&mut self, cx: &mut Context<Self>) {
        self.tables.database_search_focused = false;
        self.tables.procedure_form.focused = false;
        self.tables.table_search_focused = true;
        self.search_focused = false;
        self.dropdown.close();
        cx.notify();
    }

    fn focus_procedure_form(&mut self, field: ProcedureField, cx: &mut Context<Self>) {
        self.tables.procedure_form.active = field;
        self.tables.procedure_form.focused = true;
        self.tables.database_search_focused = false;
        self.tables.table_search_focused = false;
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
            self.transient_notice(i18n::t("tables_view.select_table"), theme().warn, cx);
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

    fn click_follow_label(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.tables.follow_form.as_mut() {
            if form.submitting {
                return;
            }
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
            FollowKey::Cancel => {
                self.tables.follow_form = None;
                cx.notify();
            }
            FollowKey::Submit => self.save_follow_form(cx),
        }
    }

    pub(super) fn procedure_form_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let pressed = event.keystroke.key.as_str();
        let shift = event.keystroke.modifiers.shift;
        let (primary, alt) = key_modifiers(&event.keystroke);
        let action = if self.tables.open_database.is_some() {
            self.tables
                .procedure_form
                .handle_key(pressed, shift, primary, alt, event.is_held)
        } else {
            ProcedureKey::Ignored
        };
        match action {
            ProcedureKey::Ignored => {}
            ProcedureKey::Changed => cx.notify(),
            ProcedureKey::Blur => {
                self.tables.procedure_form.focused = false;
                cx.notify();
            }
            ProcedureKey::Submit => self.save_procedure_form(cx),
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
                "enter" | "space" => {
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
                    self.tables.selected_row = 0;
                    cx.notify();
                    true
                }
                "escape" => false,
                _ => false,
            };
        }
        if self.tables.confirm_unfollow_procedure.is_some() && pressed == "escape" {
            self.tables.confirm_unfollow_procedure = None;
            self.notice = None;
            cx.notify();
            return true;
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
            "p" => {
                self.focus_procedure_form(ProcedureField::Name, cx);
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
                form.error = Some(api::unauthorized_message().to_string());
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
                        i18n::t_fmt(
                            "tables_view.follow_saved",
                            &[("object", &format!("{schema_name}.{table_name}"))],
                        ),
                        theme().success,
                        cx,
                    );
                    this.refresh_databases_view(cx);
                }
                Err(message) if message == api::unauthorized_message() => {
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

    fn save_procedure_form(&mut self, cx: &mut Context<Self>) {
        if self.tables.procedure_form.submitting {
            return;
        }
        if self.deny_viewer(cx) {
            return;
        }
        let Some(database) = self.tables.open_database.clone() else {
            return;
        };
        let body = match self
            .tables
            .procedure_form
            .body(&database.instance_id, &database.database_name)
        {
            Ok(body) => body,
            Err(message) => {
                self.tables.procedure_form.error = Some(message);
                cx.notify();
                return;
            }
        };
        let Some(token) = self.token.clone() else {
            self.tables.procedure_form.error = Some(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        let schema_name = self.tables.procedure_form.schema_name.trim().to_string();
        let procedure_name = self.tables.procedure_form.procedure_name.trim().to_string();
        self.tables.procedure_form.submitting = true;
        self.tables.procedure_form.error = None;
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
                    this.tables.procedure_form.reset_after_save();
                    this.set_notice(
                        i18n::t_fmt(
                            "tables_view.follow_saved",
                            &[(
                                "object",
                                &format!("{schema_name}.{procedure_name}"),
                            )],
                        ),
                        theme().success,
                        cx,
                    );
                    this.refresh_databases_view(cx);
                }
                Err(message) if message == api::unauthorized_message() => {
                    this.tables.procedure_form.submitting = false;
                    this.on_unauthorized();
                }
                Err(message) => {
                    this.tables.procedure_form.submitting = false;
                    this.tables.procedure_form.error = Some(message);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn request_unfollow_procedure(&mut self, procedure: FollowedObject, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        let key = procedure.object_key();
        if self.tables.confirm_unfollow_procedure.as_deref() != Some(key.as_str()) {
            self.tables.confirm_unfollow_procedure = Some(key.clone());
            self.set_notice(
                i18n::t_fmt(
                    "tables_view.confirm_unfollow_procedure",
                    &[("key", &key)],
                ),
                theme().warn,
                cx,
            );
            return;
        }
        self.tables.confirm_unfollow_procedure = None;
        let Some(database) = self.tables.open_database.clone() else {
            return;
        };
        let instance_id = database.instance_id;
        let database_name = database.database_name;
        let schema_name = procedure.schema_name;
        let table_name = procedure.table_name;
        let object = format!("{schema_name}.{table_name}");
        self.run_action(
            i18n::t_fmt("tables_view.unfollowing", &[("object", &object)]),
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
                .map(|_| i18n::t_fmt("tables_view.unfollowed", &[("object", &object)]))
            },
            cx,
        );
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
            self.transient_notice(
                i18n::t_fmt("tables_view.table_not_followed", &[("key", &key)]),
                theme().warn,
                cx,
            );
            return;
        }
        if self.tables.confirm_unfollow.as_deref() != Some(key.as_str()) {
            self.tables.confirm_unfollow = Some(key.clone());
            self.set_notice(
                i18n::t_fmt(
                    "tables_view.confirm_unfollow_table",
                    &[("key", &key)],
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
        let object = format!("{schema_name}.{table_name}");
        self.run_action(
            i18n::t_fmt("tables_view.unfollowing", &[("object", &object)]),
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
                .map(|_| i18n::t_fmt("tables_view.unfollowed", &[("object", &object)]))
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
        self.tables.procedure_form.focused = false;
        self.open_audit(filters, None, cx);
    }

    fn open_procedure_events(&mut self, procedure: &FollowedObject, cx: &mut Context<Self>) {
        let Some(database) = self.tables.open_database.clone() else {
            return;
        };
        let mut filters = Filters::cleared();
        filters.instance = Some(database.instance_id);
        filters.database = Some(database.database_name);
        filters.object = Some(procedure.object_key());
        self.tables.blur_search();
        self.tables.procedure_form.focused = false;
        self.open_audit(filters, None, cx);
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
            self.render_tables_pane(snapshot, now, cx)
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
            i18n::t("tables_view.table_search_placeholder")
        } else {
            i18n::t("tables_view.database_search_placeholder")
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
                    this.tables.procedure_form.focused = false;
                    this.tables.table_search_focused = true;
                } else {
                    this.tables.table_search_focused = false;
                    this.tables.procedure_form.focused = false;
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
        let entries = self.tables.visible_database_entries(&snapshot.databases);
        let rows = self.tables.visible_database_rows(&snapshot.databases);
        let with_inventory = rows.iter().filter(|row| row.in_inventory).count();
        let all = self.tables.searched_database_rows(&snapshot.databases);
        let states = state_summary(&all);
        let has_states = states.is_some();
        let subtitle = match states {
            Some(summary) => summary,
            None if self.tables.inventory_loading => i18n::t_fmt(
                "tables_view.subtitle_loading",
                &[("with_inventory", &with_inventory.to_string())],
            ),
            None => i18n::t_fmt(
                "tables_view.subtitle",
                &[
                    ("bases", &rows.len().to_string()),
                    ("with_inventory", &with_inventory.to_string()),
                ],
            ),
        };
        let header = view_header(
            i18n::t("tables_view.title_databases"),
            subtitle,
            if has_states {
                i18n::t("tables_view.hint_databases_states")
            } else {
                i18n::t("tables_view.hint_databases")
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
        let mut head = vec![(i18n::t("tables_view.head_database"), None)];
        if has_states {
            head.push((i18n::t("tables_view.head_state"), Some(W_DATABASE_STATE)));
        }
        head.extend([
            (i18n::t("tables_view.head_tables"), Some(tables_w)),
            (i18n::t("tables_view.head_columns"), Some(columns_w)),
            (i18n::t("tables_view.head_updated"), Some(updated_w)),
            (i18n::t("tables_view.head_events"), Some(events_w)),
            (i18n::t("tables_view.head_last_event"), Some(last_w)),
        ]);
        let table_head = table_head(&head);
        let selected = if entries.is_empty() {
            0
        } else {
            self.tables.selected_row.min(entries.len() - 1)
        };
        let mut children: Vec<AnyElement> = Vec::new();
        if let Some(error) = &self.tables.inventory_error {
            children.push(
                div()
                    .py(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(i18n::t_fmt(
                        "tables_view.inventory_error",
                        &[("error", error)],
                    ))
                    .into_any_element(),
            );
        }
        if let Some(error) = &self.tables.followed_error {
            children.push(
                div()
                    .py(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(i18n::t_fmt(
                        "tables_view.followed_error",
                        &[("error", error)],
                    ))
                    .into_any_element(),
            );
        }
        if entries.is_empty() {
            let (title, detail) = if self.tables.state_filter.is_some() {
                (
                    i18n::t("tables_view.empty_state_filter_title"),
                    i18n::t("tables_view.empty_state_filter_detail"),
                )
            } else if !self.tables.database_filter.trim().is_empty() {
                (
                    i18n::t("tables_view.empty_search_title"),
                    i18n::t("tables_view.empty_search_detail"),
                )
            } else if self.tables.inventory_loading {
                (
                    i18n::t("tables_view.loading_databases"),
                    i18n::t("tables_view.loading_databases_detail"),
                )
            } else {
                (
                    i18n::t("tables_view.no_databases"),
                    i18n::t("tables_view.no_databases_detail"),
                )
            };
            children.push(empty_state(title, detail).into_any_element());
        } else {
            for (index, entry) in entries.iter().enumerate() {
                let is_selected = index == selected;
                match entry {
                    DatabaseEntry::Group {
                        instance_id,
                        expanded,
                    } => {
                        let bases = rows
                            .iter()
                            .filter(|row| &row.instance_id == instance_id)
                            .count();
                        let followed = self.tables.followed_count_for_instance(instance_id);
                        let instance = snapshot
                            .instances
                            .iter()
                            .find(|item| &item.id == instance_id);
                        let name = instance
                            .map(|item| item.name.clone())
                            .filter(|name| !name.is_empty())
                            .unwrap_or_else(|| instance_id.clone());
                        let marker = if *expanded { "▾" } else { "▸" };
                        let noun = if bases == 1 {
                            i18n::t("tables_view.database_one")
                        } else {
                            i18n::t("tables_view.database_many")
                        };
                        let info = i18n::t_fmt(
                            "tables_view.group_info",
                            &[
                                ("bases", &bases.to_string()),
                                ("noun", noun),
                                ("followed", &followed.to_string()),
                            ],
                        );
                        let agent_cell = match instance {
                            Some(instance) => instance_agent_cell(
                                instance,
                                agent_version_for_instance(&snapshot.agents, &instance.id),
                                now,
                                Some(132.0),
                            ),
                            None => status_cell(
                                i18n::t("tables_view.no_agent"),
                                theme().faint,
                                Some(132.0),
                            ),
                        };
                        let click_id = instance_id.clone();
                        children.push(
                            selectable_row(format!("instance-group-{instance_id}"), is_selected)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.tables.selected_row = index;
                                    this.tables.toggle_instance_group(&click_id);
                                    cx.notify();
                                }))
                                .child(row_bar(is_selected))
                                .child(row_gutter(is_selected))
                                .child(
                                    div()
                                        .flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .px(px(6.0))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.0))
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .flex_none()
                                                        .text_size(px(11.0))
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(theme().text))
                                                        .child(format!("{marker} {name}")),
                                                )
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(10.5))
                                                        .text_color(rgb(theme().muted))
                                                        .child(info),
                                                ),
                                        )
                                        .child(agent_cell),
                                )
                                .into_any_element(),
                        );
                    }
                    DatabaseEntry::Database(row) => {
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
                            cell_text(
                                i18n::t("tables_view.no_inventory"),
                                theme().warn,
                                Some(tables_w),
                                false,
                                10.5,
                            )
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
                        let updated =
                            match row.updated_at.as_deref().filter(|value| !value.is_empty()) {
                                Some(value) if stale => i18n::t_fmt(
                                    "tables_view.as_of",
                                    &[(
                                        "date",
                                        format::format_exact(value).get(..10).unwrap_or(value),
                                    )],
                                ),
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
                                this.tables.selected_row = index;
                                if opens {
                                    this.open_database_pane(
                                        instance_id.clone(),
                                        database_name.clone(),
                                        cx,
                                    );
                                } else {
                                    cx.notify();
                                }
                            }))
                            .child(row_bar(is_selected))
                            .child(row_gutter(is_selected))
                            .child(cell_text(
                                &format!("   {}", row.database_name),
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
            .children(entries.get(selected).and_then(|entry| match entry {
                DatabaseEntry::Database(row) => self.render_database_help(row, cx),
                DatabaseEntry::Group { .. } => None,
            }))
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
            let label = format!(
                "{} {count}",
                match group {
                    Some(group) => group.chip(),
                    None => i18n::t("tables_view.group_all"),
                }
            );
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
            text.push_str(&i18n::t_fmt(
                "tables_view.reported_suffix",
                &[("time", &format::format_exact(reported))],
            ));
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
                    action_button(
                        "database-read-now",
                        i18n::t("tables_view.read_now"),
                        theme().text,
                    )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_read_databases(&instance_id, cx)
                        }))
                })),
        )
    }

    fn render_tables_pane(
        &self,
        snapshot: &Snapshot,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(database) = self.tables.open_database.as_ref() else {
            return div();
        };
        let all_tables = self.tables.tables.as_deref().unwrap_or(&[]);
        let visible = self.tables.visible_tables();
        let pending_unfollow = self.tables.confirm_unfollow.is_some();
        let category_warning = snapshot
            .instances
            .iter()
            .find(|instance| instance.id == database.instance_id)
            .and_then(|instance| category_notice(&instance.categories));
        let procedure_count = self.tables.followed_procedures_for_open_database().len();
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
                        action_button(
                            "tables-back",
                            i18n::t("tables_view.back_databases"),
                            theme().muted,
                        )
                            .on_click(cx.listener(|this, _, _, cx| this.back_to_databases(cx))),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme().text))
                            .child(i18n::t("tables_view.title_tables")),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().muted))
                            .truncate()
                            .child(i18n::t_fmt(
                                "tables_view.tables_subtitle",
                                &[
                                    ("instance", &database.instance_id),
                                    ("database", &database.database_name),
                                    ("count", &all_tables.len().to_string()),
                                ],
                            )),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .child(i18n::t_fmt(
                        "tables_view.procedures_followed",
                        &[("count", &procedure_count.to_string())],
                    )),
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
                Some(i18n::t_fmt(
                    "tables_view.kept_inventory",
                    &[
                        ("time", &format::format_exact(&item.updated_at)),
                        ("state", state.label()),
                    ],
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
                    i18n::t("tables_view.follow_edit"),
                    theme().text,
                )
                .on_click(cx.listener(|this, _, _, cx| this.open_follow_form(cx))),
            )
            .child(
                gated_button(
                    self.can_mutate(),
                    "tables-unfollow",
                    if pending_unfollow {
                        i18n::t("tables_view.confirm_unfollow")
                    } else {
                        i18n::t("tables_view.unfollow")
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
                action_button(
                    "tables-columns",
                    i18n::t("tables_view.columns"),
                    theme().text,
                )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_expanded_table(cx))),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .truncate()
                    .child(i18n::t("tables_view.tables_hint")),
            );
        let list_head = table_head(&[
            (i18n::t("tables_view.head_schema_table"), None),
            (i18n::t("tables_view.head_columns"), Some(80.0)),
            (
                i18n::t("tables_view.head_native_classification"),
                Some(190.0),
            ),
            (i18n::t("tables_view.head_state"), Some(160.0)),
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
                    .child(i18n::t_fmt(
                        "tables_view.tables_inventory_error",
                        &[("error", error)],
                    ))
                    .into_any_element(),
            );
        }
        if visible.is_empty() {
            let (title, detail) = if !self.tables.table_filter.trim().is_empty() {
                (
                    i18n::t("tables_view.empty_tables_filter_title"),
                    i18n::t("tables_view.empty_search_detail"),
                )
            } else if self.tables.tables_loading {
                (
                    i18n::t("tables_view.loading_tables"),
                    i18n::t("tables_view.loading_tables_detail"),
                )
            } else {
                (
                    i18n::t("tables_view.no_tables"),
                    i18n::t("tables_view.no_tables_detail"),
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
            .children(category_warning.map(|text| {
                div()
                    .mb(px(6.0))
                    .px(px(8.0))
                    .py(px(5.0))
                    .border_1()
                    .border_color(rgb(theme().warn))
                    .rounded_sm()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().warn))
                    .whitespace_normal()
                    .child(text)
            }))
            .children(kept)
            .child(self.render_row_counts_section(database, now, cx))
            .child(toolbar)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .gap(px(10.0))
                    .child(list)
                    .child(self.render_side_panel(now, cx)),
            )
    }

    fn render_row_counts_section(
        &self,
        database: &OpenDatabase,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Div {
        let item =
            self.tables.row_counts.as_deref().and_then(|rows| {
                row_count_for(rows, &database.instance_id, &database.database_name)
            });
        let status = row_counts_status(item);
        let enabled = item.is_some();
        let color = row_counts_status_color(status);
        let mut header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme().accent))
                    .child(i18n::t("tables_view.rows_duration")),
            )
            .child(
                gated_button(
                    self.can_mutate(),
                    "row-counts-toggle",
                    row_counts_toggle_label(),
                    if enabled {
                        theme().accent
                    } else {
                        theme().text
                    },
                )
                .on_click(cx.listener({
                    let instance_id = database.instance_id.clone();
                    let database_name = database.database_name.clone();
                    let next = !enabled;
                    move |this, _, _, cx| {
                        this.set_row_counts_enabled(
                            instance_id.clone(),
                            database_name.clone(),
                            next,
                            cx,
                        );
                    }
                })),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(20.0))
                    .px(px(6.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(color))
                    .bg(rgb(theme().bg3))
                    .text_size(px(9.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(color))
                    .child(row_counts_status_label(status)),
            )
            .when(self.tables.row_counts_saving, |row| {
                row.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme().muted))
                        .child(i18n::t("tables_view.saving")),
                )
            })
            .when(enabled, |row| {
                let instance_id = database.instance_id.clone();
                let database_name = database.database_name.clone();
                row.child(
                    gated_button(
                        self.can_mutate(),
                        "row-counts-script",
                        i18n::t("tables_view.download_script"),
                        theme().accent,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.download_row_counts_script(
                            instance_id.clone(),
                            database_name.clone(),
                            cx,
                        );
                    })),
                )
            });
        if let Some(last) = item.and_then(|item| row_counts_last_batch_line(item, now)) {
            header = header.child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().muted))
                    .child(last),
            );
        }
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .mb(px(6.0))
            .p(px(8.0))
            .border_1()
            .border_color(rgb(theme().line))
            .rounded_sm()
            .bg(rgb(theme().bg2))
            .child(header)
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().muted))
                    .whitespace_normal()
                    .child(row_counts_cost_warning()),
            );
        if enabled {
            section = section.child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().faint))
                    .whitespace_normal()
                    .child(row_counts_disable_note()),
            );
        }
        if let Some(error) = &self.tables.row_counts_save_error {
            section = section.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(row_counts_save_error_text(error)),
            );
        }
        if let Some(error) = &self.tables.row_counts_error {
            section = section.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(i18n::t_fmt(
                        "tables_view.row_counts_error",
                        &[("error", error)],
                    )),
            );
        } else if self.tables.row_counts_loading && self.tables.row_counts.is_none() {
            section = section.child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(theme().muted))
                    .child(i18n::t("tables_view.row_counts_loading")),
            );
        }
        section
    }

    fn render_side_panel(&self, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(320.0))
            .min_h_0()
            .child(
                div()
                    .id("tables-side-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(10.0))
                    .overflow_y_scroll()
                    .child(self.render_table_panel(now, cx))
                    .child(self.render_procedures_section(now, cx))
                    .child(self.render_procedure_form(cx)),
            )
    }

    fn render_table_panel(&self, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let Some(table) = self.tables.selected_table() else {
            return dash_section(
                i18n::t("tables_view.selected_table"),
                i18n::t("tables_view.select_table_summary").to_string(),
            )
            .child(
                div()
                    .py(px(8.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().faint))
                    .whitespace_normal()
                    .child(i18n::t("tables_view.no_table_selected")),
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
                        .child(i18n::t_fmt(
                            "tables_view.label",
                            &[("label", &followed.label)],
                        )),
                );
            }
            if coverage == TableCoverage::Pending {
                content = content.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme().warn))
                        .whitespace_normal()
                        .child(pending_hint()),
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
                        .child(i18n::t("tables_view.summary")),
                )
                .child(ranges),
        );
        content = content.child(
            div()
                .text_size(px(9.5))
                .text_color(rgb(theme().faint))
                .child(i18n::t("tables_view.summary_hint")),
        );
        if let Some(error) = &self.tables.summary_error {
            content = content.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(i18n::t_fmt(
                        "tables_view.summary_error",
                        &[("error", error)],
                    )),
            );
        } else if self.tables.summary_loading {
            content = content.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .child(i18n::t("tables_view.summary_loading")),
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
                .child(summary_list(
                    i18n::t("tables_view.by_action"),
                    action_count_rows(summary),
                ))
                .child(summary_list(
                    i18n::t("tables_view.by_principal"),
                    principal_count_rows(summary),
                ));
        } else {
            content = content.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("tables_view.no_summary")),
            );
        }
        content = content.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    action_button(
                        "table-panel-events",
                        i18n::t("tables_view.view_events"),
                        theme().accent,
                    )
                        .on_click(cx.listener(|this, _, _, cx| this.open_table_events(cx))),
                )
                .child(
                    div()
                        .text_size(px(9.5))
                        .text_color(rgb(theme().faint))
                        .child(i18n::t("tables_view.events_hint")),
                ),
        );
        dash_section(
            i18n::t("tables_view.selected_table"),
            format!("{} · {}", table_key(table), coverage.label()),
        )
        .child(content)
    }

    fn render_procedures_section(&self, now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let procedures = self.tables.followed_procedures_for_open_database();
        let mut section = dash_section(
            i18n::t("tables_view.followed_procedures"),
            {
                let noun = if procedures.len() == 1 {
                    i18n::t("tables_view.procedure_followed_one")
                } else {
                    i18n::t("tables_view.procedure_followed_many")
                };
                i18n::t_fmt(
                    "tables_view.procedures_count",
                    &[
                        ("count", &procedures.len().to_string()),
                        ("noun", noun),
                    ],
                )
            },
        );
        if let Some(error) = &self.tables.followed_error {
            section = section.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(i18n::t_fmt(
                        "tables_view.followed_error",
                        &[("error", error)],
                    )),
            );
        }
        if procedures.is_empty() {
            return section.child(dash_empty(i18n::t("tables_view.no_procedures")));
        }
        for (index, procedure) in procedures.iter().enumerate() {
            let key = procedure_key(procedure);
            let coverage = coverage_from_status(&procedure.status);
            let pending = self.tables.confirm_unfollow_procedure.as_deref() == Some(key.as_str());
            let panel = self.tables.procedure_panels.get(&key);
            let mut card = div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(6.0))
                .border_1()
                .border_color(rgb(theme().line2))
                .rounded_sm();
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(MONO)
                            .text_size(px(11.0))
                            .text_color(rgb(theme().text))
                            .child(procedure.object_key()),
                    )
                    .child(status_cell(
                        coverage.label(),
                        coverage_color(coverage),
                        None,
                    )),
            );
            if !procedure.label.trim().is_empty() {
                card = card.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme().muted))
                        .whitespace_normal()
                        .child(i18n::t_fmt(
                            "tables_view.label",
                            &[("label", &procedure.label)],
                        )),
                );
            }
            if coverage == TableCoverage::Pending {
                card = card.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(theme().warn))
                        .whitespace_normal()
                        .child(pending_hint()),
                );
            }
            let summary = panel.and_then(|panel| panel.summary.as_ref());
            let executions = summary.map(procedure_execute_count);
            let last = summary
                .and_then(|summary| summary.last_event_at.as_deref())
                .or(procedure.last_event_at.as_deref());
            let accounts = summary.map(procedure_account_count);
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .py(px(2.0))
                    .border_t_1()
                    .border_b_1()
                    .border_color(rgb(theme().line))
                    .child(procedure_kpi(
                        executions
                            .map(format::format_count)
                            .unwrap_or_else(|| "—".to_string()),
                        i18n::t("tables_view.kpi_executions"),
                    ))
                    .child(procedure_kpi(
                        relative_or_dash(last, now),
                        i18n::t("tables_view.kpi_last_activity"),
                    ))
                    .child(procedure_kpi(
                        accounts
                            .map(|count| format::format_count(count as i64))
                            .unwrap_or_else(|| "—".to_string()),
                        i18n::t("tables_view.kpi_accounts"),
                    )),
            );
            if let Some(panel) = panel {
                if let Some(error) = &panel.error {
                    card = card.child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(theme().danger))
                            .whitespace_normal()
                            .child(i18n::t_fmt(
                                "tables_view.summary_error",
                                &[("error", error)],
                            )),
                    );
                } else if panel.loading && panel.summary.is_none() && panel.events.is_none() {
                    card = card.child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(theme().muted))
                            .child(i18n::t("tables_view.loading_executions")),
                    );
                }
                if let Some(events) = &panel.events {
                    let latest = latest_executions(events, 3);
                    if latest.is_empty() {
                        card = card.child(dash_empty(i18n::t("tables_view.no_executions")));
                    } else {
                        card = card.child(
                            div()
                                .text_size(px(9.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(theme().faint))
                                .child(i18n::t("tables_view.latest_executions")),
                        );
                        for event in latest {
                            card = card.child(procedure_event_row(event, now));
                        }
                    }
                }
            }
            let open_procedure = procedure.clone();
            let unfollow_procedure = procedure.clone();
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .flex_wrap()
                    .child(
                        action_button(
                            format!("procedure-events-{index}"),
                            i18n::t("tables_view.view_all_events"),
                            theme().accent,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_procedure_events(&open_procedure, cx)
                        })),
                    )
                    .child(
                        gated_button(
                            self.can_mutate(),
                            format!("procedure-unfollow-{index}"),
                            if pending {
                                i18n::t("tables_view.confirm_unfollow")
                            } else {
                                i18n::t("tables_view.unfollow")
                            },
                            if pending {
                                theme().warn
                            } else {
                                theme().danger
                            },
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.request_unfollow_procedure(unfollow_procedure.clone(), cx)
                        })),
                    ),
            );
            section = section.child(card);
        }
        section
    }

    fn render_procedure_form(&self, cx: &mut Context<Self>) -> Div {
        let Some(database) = self.tables.open_database.as_ref() else {
            return div();
        };
        let form = &self.tables.procedure_form;
        let schema_focused = form.focused && form.active == ProcedureField::Schema;
        let name_focused = form.focused && form.active == ProcedureField::Name;
        let schema_box = input_box(
            "procedure-schema",
            i18n::t("tables_view.schema_short"),
            schema_focused,
            self.text_field(FieldId::ProcedureSchema, "dbo", cx),
        )
        .on_click(cx.listener(|this, _, window, cx| {
            window.focus(&this.focus_handle, cx);
            this.focus_procedure_form(ProcedureField::Schema, cx);
        }));
        let name_box = input_box(
            "procedure-name",
            "proc",
            name_focused,
            self.text_field(FieldId::ProcedureName, "sp_CierraMes", cx),
        )
        .on_click(cx.listener(|this, _, window, cx| {
            window.focus(&this.focus_handle, cx);
            this.focus_procedure_form(ProcedureField::Name, cx);
        }));
        let mut section = dash_section(
            i18n::t("tables_view.follow_procedure"),
            format!("{} / {}", database.instance_id, database.database_name),
        );
        section = section.child(
            div()
                .flex()
                .items_end()
                .gap(px(6.0))
                .flex_wrap()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .w(px(92.0))
                        .child(
                            div()
                                .text_size(px(9.5))
                                .text_color(rgb(theme().muted))
                                .child(i18n::t("tables_view.schema")),
                        )
                        .child(schema_box),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .flex_1()
                        .min_w(px(110.0))
                        .child(
                            div()
                                .text_size(px(9.5))
                                .text_color(rgb(theme().muted))
                                .child(i18n::t("tables_view.procedure")),
                        )
                        .child(name_box),
                )
                .child(
                    gated_button(
                        self.can_mutate(),
                        "procedure-follow",
                        i18n::t("tables_view.follow"),
                        theme().accent,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.save_procedure_form(cx))),
                ),
        );
        if form.submitting {
            section = section.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().accent))
                    .child(i18n::t("tables_view.saving")),
            );
        } else if let Some(error) = &form.error {
            section = section.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().danger))
                    .whitespace_normal()
                    .child(error.clone()),
            );
        }
        section.child(
            div()
                .text_size(px(9.5))
                .text_color(rgb(theme().faint))
                .whitespace_normal()
                .child(i18n::t("tables_view.procedure_note")),
        )
    }

    fn render_follow_form(&self, cx: &mut Context<Self>) -> Div {
        let Some(form) = self.tables.follow_form.as_ref() else {
            return div();
        };
        let title = if form.editing {
            i18n::t("tables_view.edit_follow")
        } else {
            i18n::t("tables_view.follow_table")
        };
        let header = view_header(
            title,
            format!(
                "{} / {} · {}.{}",
                form.instance_id, form.database_name, form.schema_name, form.table_name
            ),
            i18n::t("tables_view.follow_hint"),
        );
        let mut rows: Vec<AnyElement> = Vec::new();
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
                        .child(i18n::t("tables_view.label_optional")),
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
                                    i18n::t("tables_view.label_placeholder"),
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
            Some((i18n::t("tables_view.saving").to_string(), theme().accent))
        } else {
            form.error.clone().map(|error| (error, theme().danger))
        };
        let buttons = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .pt(px(10.0))
            .child(
                action_button(
                    "follow-save",
                    i18n::t("tables_view.save"),
                    theme().success,
                )
                    .on_click(cx.listener(|this, _, _, cx| this.save_follow_form(cx))),
            )
            .child(
                action_button(
                    "follow-cancel",
                    i18n::t("tables_view.cancel"),
                    theme().muted,
                )
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_follow_form(cx))),
            )
            .child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("tables_view.follow_buttons_hint")),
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

fn procedure_kpi(value: String, label: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(1.0))
        .child(
            div()
                .truncate()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme().text))
                .child(value),
        )
        .child(
            div()
                .truncate()
                .text_size(px(9.5))
                .text_color(rgb(theme().faint))
                .child(label.to_string()),
        )
}

fn procedure_event_row(event: &Event, now: DateTime<Utc>) -> Div {
    let client = event
        .application_name
        .as_deref()
        .or(event.client_host.as_deref())
        .unwrap_or("—");
    let (outcome, color) = if event.success {
        (i18n::t("tables_view.outcome_success"), theme().success)
    } else {
        (i18n::t("tables_view.outcome_failed"), theme().danger)
    };
    div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .h(px(20.0))
        .child(
            div()
                .flex_none()
                .w(px(70.0))
                .truncate()
                .text_size(px(10.0))
                .text_color(rgb(theme().muted))
                .child(relative_or_dash(Some(&event.occurred_at), now)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(MONO)
                .text_size(px(10.0))
                .text_color(rgb(theme().text))
                .child(non_empty(&event.principal).to_string()),
        )
        .child(
            div()
                .flex_none()
                .w(px(70.0))
                .truncate()
                .text_size(px(10.0))
                .text_color(rgb(theme().muted))
                .child(client.to_string()),
        )
        .child(
            div()
                .flex_none()
                .w(px(42.0))
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(color))
                .child(outcome.to_string()),
        )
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
            .child(div().flex_1().min_w_0().child(i18n::t("tables_view.head_column")))
            .child(div().flex_none().w(px(130.0)).child(i18n::t("tables_view.head_type")))
            .child(div().flex_none().w(px(56.0)).child(i18n::t("tables_view.head_nullable")))
            .child(div().flex_none().w(px(76.0)).child(i18n::t("tables_view.head_computed")))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(i18n::t("tables_view.head_native_classification")),
            )
            .into_any_element(),
    );
    if table.columns.is_empty() {
        rows.push(
            div()
                .px(px(14.0))
                .py(px(8.0))
                .text_size(px(11.0))
                .text_color(rgb(theme().faint))
                .child(i18n::t("tables_view.no_columns"))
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
                            .child(if column.nullable {
                                i18n::t("tables_view.yes")
                            } else {
                                i18n::t("tables_view.no")
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(76.0))
                            .text_size(px(10.5))
                            .text_color(rgb(theme().muted))
                            .child(if column.is_computed {
                                i18n::t("tables_view.yes")
                            } else {
                                i18n::t("tables_view.no")
                            }),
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
                .child(i18n::t("tables_view.no_events")),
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
        listed_on("a", name, status, updated_at)
    }

    fn listed_on(
        instance_id: &str,
        name: &str,
        status: &str,
        updated_at: &str,
    ) -> InventoryDatabase {
        InventoryDatabase {
            instance_id: instance_id.into(),
            database_name: name.into(),
            updated_at: updated_at.into(),
            status: status.into(),
            ..InventoryDatabase::default()
        }
    }

    fn followed_object(
        instance: &str,
        database: &str,
        schema: &str,
        name: &str,
        kind: &str,
    ) -> FollowedObject {
        FollowedObject {
            instance_id: instance.into(),
            database_name: database.into(),
            schema_name: schema.into(),
            table_name: name.into(),
            object_type: kind.into(),
            ..FollowedObject::default()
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
        let entries = state.visible_database_entries(&events);
        assert_eq!(entries.len(), 2);
        state.selected_row = 1;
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
    fn follow_form_body_sends_object_type_table_without_actions_and_caps_label() {
        let mut fresh = FollowForm::new("sql-01", "Sales", "dbo", "Clientes", None);
        assert!(!fresh.editing);
        let body = fresh.body().unwrap();
        assert_eq!(
            body,
            serde_json::json!({
                "instance_id": "sql-01",
                "database_name": "Sales",
                "schema_name": "dbo",
                "table_name": "Clientes",
                "object_type": "table",
                "label": "",
            })
        );
        assert!(!body.as_object().unwrap().contains_key("actions"));
        fresh.label = format!("  {}  ", "ñ".repeat(65));
        assert_eq!(fresh.label_counter(), "69/64");
        assert_eq!(
            fresh.body().unwrap_err(),
            "La etiqueta debe tener como máximo 64 caracteres"
        );
        fresh.label = format!("  {}  ", "ñ".repeat(60));
        let body = fresh.body().unwrap();
        assert_eq!(body["object_type"], "table");
        assert_eq!(body["label"], "ñ".repeat(60));

        let existing = followed("pending", &["DELETE", "SELECT"], "CRM");
        let edit = FollowForm::new("sql-01", "Sales", "dbo", "Clientes", Some(&existing));
        assert!(edit.editing);
        assert_eq!(edit.label, "CRM");
        assert_eq!(edit.label_counter(), "3/64");
    }

    #[test]
    fn follow_form_keys_submit_and_cancel_and_ignore_label_typing() {
        let mut form = FollowForm::new("sql-01", "Sales", "dbo", "Clientes", None);
        assert_eq!(
            form.handle_key("enter", false, false, false, true),
            FollowKey::Ignored
        );
        assert_eq!(
            form.handle_key("escape", false, false, false, false),
            FollowKey::Cancel
        );
        assert!(form.label_active());
        for key in ["space", "f", "1", "t", "r", "d", "v"] {
            assert_eq!(
                form.handle_key(key, false, false, false, false),
                FollowKey::Ignored,
                "{key}"
            );
        }
        assert!(form.label.is_empty());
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
        form.label = "PII".into();
        let body = form.body().unwrap();
        assert_eq!(body["schema_name"], "dbo");
        assert_eq!(body["table_name"], "Clientes");
        assert_eq!(body["object_type"], "table");
        assert!(!body.as_object().unwrap().contains_key("actions"));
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
        state.procedure_form.focused = true;
        assert_eq!(state.key_scope(), TablesKeyScope::ProcedureForm);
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
    fn database_groups_start_expanded_and_toggle_by_instance() {
        let mut state = TablesState::new();
        state.inventory_databases = Some(vec![
            listed_on("a", "Sales", "read", "2026-05-01T00:00:00Z"),
            listed_on("a", "HR", "read", "2026-05-01T00:00:00Z"),
            listed_on("b", "master", "system", ""),
        ]);
        let entries = state.visible_database_entries(&[]);
        assert_eq!(entries.len(), 5);
        assert_eq!(
            entries[0],
            DatabaseEntry::Group {
                instance_id: "a".into(),
                expanded: true,
            }
        );
        assert!(matches!(&entries[1], DatabaseEntry::Database(row) if row.database_name == "HR"));
        assert!(
            matches!(&entries[2], DatabaseEntry::Database(row) if row.database_name == "Sales")
        );
        assert_eq!(
            entries[3],
            DatabaseEntry::Group {
                instance_id: "b".into(),
                expanded: true,
            }
        );
        assert!(!state.toggle_instance_group("a"));
        let collapsed = state.visible_database_entries(&[]);
        assert_eq!(collapsed.len(), 3);
        assert_eq!(
            collapsed[0],
            DatabaseEntry::Group {
                instance_id: "a".into(),
                expanded: false,
            }
        );
        assert!(!collapsed
            .iter()
            .any(|entry| matches!(entry, DatabaseEntry::Database(row) if row.instance_id == "a")));
        assert!(state.toggle_instance_group("a"));
        assert_eq!(state.visible_database_entries(&[]).len(), 5);
    }

    #[test]
    fn procedure_form_defaults_schema_validates_and_builds_body() {
        let mut form = ProcedureForm::new();
        assert_eq!(form.schema_name, "dbo");
        assert_eq!(form.active, ProcedureField::Name);
        assert!(!form.focused);
        assert!(form
            .body("sql-01", "Sales")
            .unwrap_err()
            .contains("procedimiento"));

        form.procedure_name = " sp_CierraMes ".into();
        form.schema_name = " dbo ".into();
        let body = form.body("sql-01", "Sales").unwrap();
        assert_eq!(
            body,
            serde_json::json!({
                "instance_id": "sql-01",
                "database_name": "Sales",
                "schema_name": "dbo",
                "table_name": "sp_CierraMes",
                "object_type": "procedure",
            })
        );
        assert!(!body.as_object().unwrap().contains_key("actions"));
        assert!(!body.as_object().unwrap().contains_key("label"));

        form.schema_name = " ".into();
        assert!(form
            .body("sql-01", "Sales")
            .unwrap_err()
            .contains("esquema"));
        form.schema_name = "dbo".into();
        form.procedure_name = "x".repeat(129);
        assert!(form.body("sql-01", "Sales").unwrap_err().contains("128"));
        form.procedure_name = "sp]X".into();
        assert!(form.body("sql-01", "Sales").unwrap_err().contains("]"));
        form.procedure_name = "sp\nX".into();
        assert!(form
            .body("sql-01", "Sales")
            .unwrap_err()
            .contains("control"));

        form.procedure_name = "sp_X".into();
        assert_eq!(
            form.handle_key("tab", false, false, false, false),
            ProcedureKey::Changed
        );
        assert_eq!(form.active, ProcedureField::Schema);
        assert_eq!(
            form.handle_key("escape", false, false, false, false),
            ProcedureKey::Blur
        );
        assert_eq!(
            form.handle_key("enter", false, false, false, false),
            ProcedureKey::Submit
        );
    }

    #[test]
    fn procedure_panel_helpers_use_execute_and_recent_executions() {
        let summary = TableSummary {
            range: "24h".into(),
            events: 9,
            last_event_at: Some("2026-03-05T14:30:00Z".into()),
            by_action: vec![
                api::TableActionCount {
                    action: "SELECT".into(),
                    count: 2,
                },
                api::TableActionCount {
                    action: "EXECUTE".into(),
                    count: 7,
                },
            ],
            by_principal: vec![
                api::TablePrincipalCount {
                    principal: "sa".into(),
                    count: 5,
                },
                api::TablePrincipalCount {
                    principal: "app".into(),
                    count: 4,
                },
            ],
        };
        assert_eq!(procedure_execute_count(&summary), 7);
        assert_eq!(procedure_account_count(&summary), 2);
        assert_eq!(procedure_execute_count(&TableSummary::default()), 0);
        assert_eq!(procedure_account_count(&TableSummary::default()), 0);

        let event = |id: &str, at: &str, success: bool| Event {
            id: id.into(),
            occurred_at: at.into(),
            received_at: at.into(),
            instance_id: "sql-01".into(),
            database_name: Some("Sales".into()),
            engine: "sqlserver".into(),
            category: "dml".into(),
            action: "EXECUTE".into(),
            principal: "sa".into(),
            client_host: Some("SSMS".into()),
            object_name: Some("dbo.sp_X".into()),
            application_name: Some("SSMS".into()),
            statement: None,
            success,
            severity: "info".into(),
            session_id: "s".into(),
            sequence_no: 1,
            raw: "{}".into(),
            query_rows: None,
            query_ms: None,
            query_unlinked: false,
        };
        let events = vec![
            event("old", "2026-03-05T14:00:00Z", true),
            event("new", "2026-03-05T14:30:00Z", false),
            event("mid", "2026-03-05T14:15:00Z", true),
            event("oldest", "2026-03-05T13:00:00Z", true),
        ];
        let latest = latest_executions(&events, 3);
        assert_eq!(
            latest.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["new", "mid", "old"]
        );
    }

    #[test]
    fn category_notice_names_missing_dml_and_ddl_categories() {
        let cats = |names: &[&str]| {
            names
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>()
        };
        assert!(category_notice(&cats(&["login", "dml", "ddl"])).is_none());
        let missing_dml = category_notice(&cats(&["login", "ddl"])).unwrap();
        assert!(missing_dml.contains("dml"), "{missing_dml}");
        let missing_ddl = category_notice(&cats(&["login", "dml"])).unwrap();
        assert!(missing_ddl.contains("ddl"), "{missing_ddl}");
        let missing_both = category_notice(&cats(&["login"])).unwrap();
        assert!(missing_both.contains("dml") && missing_both.contains("ddl"));
    }

    #[test]
    fn followed_procedures_filter_by_database_and_kind_and_count_by_instance() {
        let objects = vec![
            followed_object("sql-01", "Sales", "dbo", "Clientes", "table"),
            followed_object("sql-01", "Sales", "dbo", "sp_X", "procedure"),
            followed_object("sql-01", "HR", "dbo", "sp_Y", "procedure"),
            followed_object("sql-02", "Sales", "dbo", "sp_Z", "procedure"),
            followed_object("sql-01", "Sales", "dbo", "sp_Default", ""),
        ];
        let procedures = followed_procedures_for(&objects, "sql-01", "Sales");
        assert_eq!(procedures.len(), 1);
        assert_eq!(procedures[0].table_name, "sp_X");
        let mut state = TablesState::new();
        state.followed_objects = Some(objects);
        assert_eq!(state.followed_count_for_instance("sql-01"), 4);
        assert_eq!(state.followed_count_for_instance("sql-02"), 1);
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
        assert!(pending_hint().contains("auditoría general"), "{}", pending_hint());
        assert!(pending_hint().contains("dml") && pending_hint().contains("ddl"));
        assert!(!pending_hint().contains("script para el DBA"));
        assert!(!pending_hint().contains("otro objeto"), "{}", pending_hint());
        assert!(pending_hint().contains("sobre la tabla"), "{}", pending_hint());
        assert!(
            pending_hint().contains("falla antes de ejecutarse"),
            "{}",
            pending_hint()
        );
    }

    #[test]
    fn procedure_events_query_requests_execute_with_limit_500() {
        let filters = procedure_events_filters("sql-01", "Sales", "dbo.sp_X");
        assert_eq!(filters.instance.as_deref(), Some("sql-01"));
        assert_eq!(filters.database.as_deref(), Some("Sales"));
        assert_eq!(filters.object.as_deref(), Some("dbo.sp_X"));
        assert_eq!(filters.action.as_deref(), Some("EXECUTE"));
        assert_eq!(filters.limit, Some(500));
        assert_eq!(filters.range, RangePreset::Last24h);
        assert!(!filters.grouped);
        let path = api::events_path_for_bounds(&filters, None, None, 0);
        assert!(path.contains("action=EXECUTE"), "{path}");
        assert!(path.contains("grouped=0"), "{path}");
        assert!(path.contains("limit=500"), "{path}");
        let path = api::events_path(&filters, Utc::now(), 0);
        assert!(path.contains("action=EXECUTE"), "{path}");
        assert!(path.contains("limit=500"), "{path}");
    }

    #[test]
    fn row_counts_copy_names_the_cost_admin_dml_and_disable_note() {
        assert_eq!(row_counts_toggle_label(), "Registrar filas y duración");
        let warning = row_counts_cost_warning().to_lowercase();
        for needle in [
            "un evento",
            "lote",
            "sentencia completa",
            "valores literales",
            "solo sesiones",
            "conexión",
            "otras aplicaciones",
            "admin",
            "dml",
        ] {
            assert!(
                warning.contains(needle),
                "warning lacks {needle}: {warning}"
            );
        }
        assert!(row_counts_disable_note().contains("grupo SQL"));
        assert!(row_counts_disable_note().contains("DBA"));
        let pending = row_counts_save_error_text("dml category is required");
        assert!(pending.contains("dml category is required"), "{pending}");
    }

    #[test]
    fn row_counts_status_is_pending_active_or_disabled_with_last_batch() {
        let pending = RowCountDatabase {
            instance_id: "i1".into(),
            database_name: "App".into(),
            enabled: true,
            script_applied: false,
            ..Default::default()
        };
        assert_eq!(row_counts_status(Some(&pending)), RowCountsStatus::Pending);
        assert_eq!(
            row_counts_status_label(RowCountsStatus::Pending),
            "Pendiente de script (DBA)"
        );
        assert_eq!(
            row_counts_status_label(RowCountsStatus::Disabled),
            "Desactivado"
        );
        let active = RowCountDatabase {
            script_applied: true,
            last_batch_at: Some("2026-04-01T12:00:11Z".into()),
            ..pending.clone()
        };
        assert_eq!(row_counts_status(Some(&active)), RowCountsStatus::Active);
        assert_eq!(row_counts_status_label(RowCountsStatus::Active), "Activo");
        let now = format::parse_time("2026-04-01T12:01:11Z").unwrap();
        assert_eq!(
            row_counts_last_batch_line(&active, now).as_deref(),
            Some("Último lote: hace 1 min")
        );
        assert_eq!(row_counts_last_batch_line(&pending, now), None);
        assert_eq!(row_counts_status(None), RowCountsStatus::Disabled);
        let no_batch = RowCountDatabase {
            script_applied: true,
            last_batch_at: None,
            ..pending
        };
        assert_eq!(row_counts_last_batch_line(&no_batch, now), None);
    }

    #[test]
    fn row_counts_toggle_applies_upsert_and_disable_removes_only_that_row() {
        let mut rows = None;
        let sales = RowCountDatabase {
            instance_id: "i1".into(),
            database_name: "Sales".into(),
            enabled: true,
            ..Default::default()
        };
        apply_row_count_toggle(&mut rows, sales.clone());
        let app = RowCountDatabase {
            instance_id: "i1".into(),
            database_name: "App".into(),
            enabled: true,
            ..Default::default()
        };
        apply_row_count_toggle(&mut rows, app.clone());
        assert_eq!(rows, Some(vec![app.clone(), sales.clone()]));
        assert_eq!(
            row_count_for(rows.as_ref().unwrap(), "i1", "App"),
            Some(&app)
        );
        assert_eq!(row_count_for(rows.as_ref().unwrap(), "i2", "App"), None);
        let mut disabled = sales.clone();
        disabled.enabled = false;
        apply_row_count_toggle(&mut rows, disabled);
        assert_eq!(rows, Some(vec![app.clone()]));
        apply_row_count_toggle(
            &mut rows,
            RowCountDatabase {
                instance_id: "i1".into(),
                database_name: "Missing".into(),
                enabled: false,
                ..Default::default()
            },
        );
        assert_eq!(rows, Some(vec![app.clone()]));
        let other_instance = RowCountDatabase {
            instance_id: "i2".into(),
            database_name: "App".into(),
            enabled: true,
            ..Default::default()
        };
        apply_row_count_toggle(&mut rows, other_instance.clone());
        assert_eq!(
            rows,
            Some(vec![app, other_instance]),
            "sorted by instance and database"
        );
    }
}
