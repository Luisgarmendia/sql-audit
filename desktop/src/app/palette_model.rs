//! Command palette: pure command catalog, filtering, selection and action
//! mapping shared by the console and its tests. No GPUI types live here.

use crate::api::{Filters, RangePreset};
use crate::i18n;
use crate::text_edit::EditState;

use super::View;

/// Views offered by the palette, in the web console's navigation order.
pub(super) const PALETTE_VIEWS: [View; 12] = [
    View::Dashboard,
    View::Audit,
    View::Timeline,
    View::Instances,
    View::Databases,
    View::Agents,
    View::Logs,
    View::Alarms,
    View::Noise,
    View::Settings,
    View::Reports,
    View::Integridad,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PaletteAction {
    SetView(View),
    AddServer,
    EditInstance,
    OpenScripts,
    NewRule,
    FocusSearch,
    SetRange(RangePreset),
    ClearFilters,
    ToggleAutoRefresh,
    Refresh,
    ShowFailed,
    ShowLogin,
    ShowDdl,
    ToggleLanguage,
    ToggleTheme,
    Lock,
    NextEvent,
    PrevEvent,
    ToggleDetails,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PaletteCommand {
    pub id: String,
    pub label: String,
    pub desc: String,
    pub shortcut: String,
    pub action: PaletteAction,
    pub enabled: bool,
}

/// State the palette uses to build its commands and descriptions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PaletteContext {
    pub view: View,
    pub selected_instance: Option<String>,
    pub auto_refresh: bool,
    pub can_mutate: bool,
}

impl Default for PaletteContext {
    fn default() -> Self {
        Self {
            view: View::Dashboard,
            selected_instance: None,
            auto_refresh: false,
            can_mutate: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct PaletteState {
    pub open: bool,
    pub query: String,
    pub query_edit: EditState,
    /// `None` means the input owns the keyboard; `Some(i)` an item of the
    /// filtered list.
    pub selected: Option<usize>,
}

impl PaletteState {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn input_focused(&self) -> bool {
        self.open && self.selected.is_none()
    }

    pub fn open(&mut self) {
        if self.open {
            return;
        }
        self.open = true;
        self.query.clear();
        self.query_edit = EditState::default();
        self.selected = None;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.query_edit = EditState::default();
        self.selected = None;
    }

    pub fn edited(&mut self) {
        self.selected = None;
    }

    pub fn move_down(&mut self, len: usize) {
        if !self.open || len == 0 {
            return;
        }
        self.selected = Some(match self.selected {
            None => 0,
            Some(index) => (index.min(len - 1) + 1) % len,
        });
    }

    pub fn move_up(&mut self, len: usize) {
        if !self.open || len == 0 {
            return;
        }
        self.selected = match self.selected {
            None => Some(len - 1),
            Some(index) => {
                let index = index.min(len - 1);
                if index == 0 {
                    None
                } else {
                    Some(index - 1)
                }
            }
        };
    }

    pub fn enter_target(&self, len: usize) -> Option<usize> {
        if len == 0 {
            return None;
        }
        Some(match self.selected {
            None => 0,
            Some(index) => index.min(len - 1),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PaletteKey {
    Toggle,
    Close,
    MoveDown,
    MoveUp,
    Run,
    Ignore,
}

pub(super) fn palette_shortcut(key: &str, held: bool, primary: bool, alt: bool) -> bool {
    !held && primary && !alt && key.eq_ignore_ascii_case("k")
}

pub(super) fn palette_key_action(
    key: &str,
    held: bool,
    primary: bool,
    alt: bool,
) -> PaletteKey {
    if palette_shortcut(key, held, primary, alt) {
        return PaletteKey::Toggle;
    }
    if alt {
        return PaletteKey::Ignore;
    }
    match key {
        "escape" => PaletteKey::Close,
        "down" => PaletteKey::MoveDown,
        "up" => PaletteKey::MoveUp,
        "enter" if !held => PaletteKey::Run,
        _ => PaletteKey::Ignore,
    }
}

pub(super) fn view_id(view: View) -> &'static str {
    match view {
        View::Dashboard => "dashboard",
        View::Audit => "audit",
        View::Timeline => "timeline",
        View::Instances => "instances",
        View::Databases => "databases",
        View::Agents => "agents",
        View::Logs => "logs",
        View::Alarms => "alarms",
        View::Noise => "noise",
        View::Settings => "settings",
        View::Reports => "reports",
        View::Integridad => "integrity",
    }
}

pub(super) fn catalog(ctx: &PaletteContext) -> Vec<PaletteCommand> {
    let mut commands = Vec::new();
    for view in PALETTE_VIEWS {
        let id = view_id(view);
        let current = view == ctx.view;
        commands.push(PaletteCommand {
            id: format!("view-{id}"),
            label: i18n::t_fmt("palette.switchTo", &[("label", view.label())]),
            desc: if current {
                i18n::t("palette.currentView").to_string()
            } else {
                format!("view={id}")
            },
            shortcut: format!("view={id}"),
            action: PaletteAction::SetView(view),
            enabled: true,
        });
    }

    let instance_command_desc = |with_instance: &str| match ctx.selected_instance.as_deref() {
        Some(id) => i18n::t_fmt(with_instance, &[("id", id)]),
        None => i18n::t("palette.noInstance").to_string(),
    };
    commands.push(PaletteCommand {
        id: "add-server".to_string(),
        label: i18n::t("palette.addServer").to_string(),
        desc: i18n::t("palette.addServerDesc").to_string(),
        shortcut: "n".to_string(),
        action: PaletteAction::AddServer,
        enabled: ctx.can_mutate,
    });
    commands.push(PaletteCommand {
        id: "edit-instance".to_string(),
        label: i18n::t("palette.editInstance").to_string(),
        desc: instance_command_desc("palette.editInstanceDesc"),
        shortcut: "e".to_string(),
        action: PaletteAction::EditInstance,
        enabled: ctx.can_mutate && ctx.selected_instance.is_some(),
    });
    commands.push(PaletteCommand {
        id: "open-scripts".to_string(),
        label: i18n::t("palette.openScripts").to_string(),
        desc: instance_command_desc("palette.openScriptsDesc"),
        shortcut: "sql".to_string(),
        action: PaletteAction::OpenScripts,
        enabled: ctx.selected_instance.is_some(),
    });
    commands.push(PaletteCommand {
        id: "new-rule".to_string(),
        label: i18n::t("palette.newRule").to_string(),
        desc: i18n::t("palette.newRuleDesc").to_string(),
        shortcut: "n".to_string(),
        action: PaletteAction::NewRule,
        enabled: ctx.can_mutate,
    });
    commands.push(PaletteCommand {
        id: "focus-search".to_string(),
        label: i18n::t("palette.focusSearch").to_string(),
        desc: i18n::t("palette.focusSearchDesc").to_string(),
        shortcut: "/".to_string(),
        action: PaletteAction::FocusSearch,
        enabled: true,
    });

    for range in RangePreset::ALL {
        commands.push(PaletteCommand {
            id: format!("range-{}", range.key()),
            label: i18n::t_fmt("palette.setRange", &[("label", range.label())]),
            desc: i18n::t("palette.windowFilter").to_string(),
            shortcut: format!("range={}", range.key()),
            action: PaletteAction::SetRange(range),
            enabled: true,
        });
    }

    commands.push(PaletteCommand {
        id: "clear-filters".to_string(),
        label: i18n::t("palette.clearFilters").to_string(),
        desc: i18n::t("palette.showAllEvents").to_string(),
        shortcut: "all".to_string(),
        action: PaletteAction::ClearFilters,
        enabled: true,
    });
    commands.push(PaletteCommand {
        id: "toggle-auto-refresh".to_string(),
        label: i18n::t("palette.toggleAuto").to_string(),
        desc: if ctx.auto_refresh {
            i18n::t("palette.autoOn").to_string()
        } else {
            i18n::t("palette.autoPaused").to_string()
        },
        shortcut: "auto".to_string(),
        action: PaletteAction::ToggleAutoRefresh,
        enabled: true,
    });
    commands.push(PaletteCommand {
        id: "refresh".to_string(),
        label: i18n::t("palette.refreshNow").to_string(),
        desc: i18n::t("palette.reloadData").to_string(),
        shortcut: "r".to_string(),
        action: PaletteAction::Refresh,
        enabled: true,
    });
    commands.push(PaletteCommand {
        id: "show-failed".to_string(),
        label: i18n::t("palette.showFailed").to_string(),
        desc: "outcome=failed".to_string(),
        shortcut: "outcome=failed".to_string(),
        action: PaletteAction::ShowFailed,
        enabled: true,
    });
    commands.push(PaletteCommand {
        id: "show-login".to_string(),
        label: i18n::t("palette.showLogin").to_string(),
        desc: "category=login".to_string(),
        shortcut: "cat=login".to_string(),
        action: PaletteAction::ShowLogin,
        enabled: true,
    });
    commands.push(PaletteCommand {
        id: "show-ddl".to_string(),
        label: i18n::t("palette.showDdl").to_string(),
        desc: "category=ddl".to_string(),
        shortcut: "cat=ddl".to_string(),
        action: PaletteAction::ShowDdl,
        enabled: true,
    });
    commands.push(PaletteCommand {
        id: "language".to_string(),
        label: i18n::t("palette.language").to_string(),
        desc: i18n::t("palette.languageDesc").to_string(),
        shortcut: "lang".to_string(),
        action: PaletteAction::ToggleLanguage,
        enabled: true,
    });
    commands.push(PaletteCommand {
        id: "theme".to_string(),
        label: i18n::t("palette.theme").to_string(),
        desc: i18n::t("palette.themeDesc").to_string(),
        shortcut: "theme".to_string(),
        action: PaletteAction::ToggleTheme,
        enabled: true,
    });
    commands.push(PaletteCommand {
        id: "lock".to_string(),
        label: i18n::t("palette.lock").to_string(),
        desc: i18n::t("palette.lockDesc").to_string(),
        shortcut: "lock".to_string(),
        action: PaletteAction::Lock,
        enabled: true,
    });

    if ctx.view == View::Audit {
        commands.push(PaletteCommand {
            id: "next-event".to_string(),
            label: i18n::t("palette.nextEvent").to_string(),
            desc: i18n::t("palette.nextEventDesc").to_string(),
            shortcut: "j".to_string(),
            action: PaletteAction::NextEvent,
            enabled: true,
        });
        commands.push(PaletteCommand {
            id: "prev-event".to_string(),
            label: i18n::t("palette.prevEvent").to_string(),
            desc: i18n::t("palette.prevEventDesc").to_string(),
            shortcut: "k".to_string(),
            action: PaletteAction::PrevEvent,
            enabled: true,
        });
        commands.push(PaletteCommand {
            id: "toggle-details".to_string(),
            label: i18n::t("palette.toggleDetails").to_string(),
            desc: i18n::t("palette.toggleDetailsDesc").to_string(),
            shortcut: "⏎".to_string(),
            action: PaletteAction::ToggleDetails,
            enabled: true,
        });
    }

    commands
}

pub(super) fn matches_query(query: &str, cmd: &PaletteCommand) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    format!("{} {} {}", cmd.label, cmd.desc, cmd.shortcut)
        .to_lowercase()
        .contains(&query)
}

pub(super) fn filter_commands<'a>(
    commands: &'a [PaletteCommand],
    query: &str,
) -> Vec<&'a PaletteCommand> {
    commands
        .iter()
        .filter(|cmd| matches_query(query, cmd))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QuickFilter {
    Failed,
    Login,
    Ddl,
}

pub(super) fn apply_range_filter(filters: &mut Filters, range: RangePreset) {
    filters.range = range;
    filters.window = None;
}

pub(super) fn apply_quick_filter(filters: &mut Filters, kind: QuickFilter) {
    *filters = Filters::cleared();
    match kind {
        QuickFilter::Failed => filters.success = Some(false),
        QuickFilter::Login => filters.category = Some("login".to_string()),
        QuickFilter::Ddl => filters.category = Some("ddl".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Filters;

    fn context() -> PaletteContext {
        PaletteContext {
            view: View::Dashboard,
            selected_instance: Some("sql-01".to_string()),
            auto_refresh: true,
            can_mutate: true,
        }
    }

    fn command<'a>(commands: &'a [PaletteCommand], id: &str) -> &'a PaletteCommand {
        commands
            .iter()
            .find(|cmd| cmd.id == id)
            .unwrap_or_else(|| panic!("missing command {id}"))
    }

    fn copy(table: &'static [(&'static str, &'static str)], key: &str) -> &'static str {
        table
            .iter()
            .find(|(entry_key, _)| *entry_key == key)
            .map(|(_, value)| *value)
            .unwrap_or_else(|| panic!("missing palette copy {key}"))
    }

    #[test]
    fn catalog_offers_every_view_and_web_command_in_navigation_order() {
        let commands = catalog(&context());
        let ids: Vec<&str> = commands.iter().map(|cmd| cmd.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "view-dashboard",
                "view-audit",
                "view-timeline",
                "view-instances",
                "view-databases",
                "view-agents",
                "view-logs",
                "view-alarms",
                "view-noise",
                "view-settings",
                "view-reports",
                "view-integrity",
                "add-server",
                "edit-instance",
                "open-scripts",
                "new-rule",
                "focus-search",
                "range-all",
                "range-15m",
                "range-1h",
                "range-24h",
                "range-7d",
                "range-30d",
                "clear-filters",
                "toggle-auto-refresh",
                "refresh",
                "show-failed",
                "show-login",
                "show-ddl",
                "language",
                "theme",
                "lock",
            ]
        );
        assert_eq!(commands.len(), 32);
    }

    #[test]
    fn audit_view_adds_the_three_audit_only_commands_at_the_end() {
        let mut ctx = context();
        ctx.view = View::Audit;
        let commands = catalog(&ctx);
        let tail: Vec<(&str, &str, PaletteAction)> = commands[32..]
            .iter()
            .map(|cmd| {
                (
                    cmd.id.as_str(),
                    cmd.shortcut.as_str(),
                    cmd.action,
                )
            })
            .collect();
        assert_eq!(
            tail,
            vec![
                ("next-event", "j", PaletteAction::NextEvent),
                ("prev-event", "k", PaletteAction::PrevEvent),
                ("toggle-details", "⏎", PaletteAction::ToggleDetails),
            ]
        );
        assert_eq!(commands.len(), 35);
    }

    #[test]
    fn view_commands_carry_dynamic_descriptions_and_shortcuts() {
        let commands = catalog(&context());
        let dashboard = command(&commands, "view-dashboard");
        assert_eq!(
            dashboard.label,
            i18n::t_fmt("palette.switchTo", &[("label", View::Dashboard.label())])
        );
        assert_eq!(dashboard.desc, i18n::t("palette.currentView"));
        assert_eq!(dashboard.shortcut, "view=dashboard");
        assert_eq!(dashboard.action, PaletteAction::SetView(View::Dashboard));
        assert!(dashboard.enabled);

        let audit = command(&commands, "view-audit");
        assert_eq!(
            audit.label,
            i18n::t_fmt("palette.switchTo", &[("label", View::Audit.label())])
        );
        assert_eq!(audit.desc, "view=audit");
        assert_eq!(audit.shortcut, "view=audit");
        assert_eq!(audit.action, PaletteAction::SetView(View::Audit));

        let integrity = command(&commands, "view-integrity");
        assert_eq!(integrity.desc, "view=integrity");
        assert_eq!(
            integrity.action,
            PaletteAction::SetView(View::Integridad)
        );
    }

    #[test]
    fn command_labels_descriptions_and_shortcuts_map_the_web_action_set() {
        let commands = catalog(&context());
        let expected = [
            (
                "add-server",
                i18n::t("palette.addServer").to_string(),
                i18n::t("palette.addServerDesc").to_string(),
                "n",
                PaletteAction::AddServer,
            ),
            (
                "edit-instance",
                i18n::t("palette.editInstance").to_string(),
                i18n::t_fmt("palette.editInstanceDesc", &[("id", "sql-01")]),
                "e",
                PaletteAction::EditInstance,
            ),
            (
                "open-scripts",
                i18n::t("palette.openScripts").to_string(),
                i18n::t_fmt("palette.openScriptsDesc", &[("id", "sql-01")]),
                "sql",
                PaletteAction::OpenScripts,
            ),
            (
                "new-rule",
                i18n::t("palette.newRule").to_string(),
                i18n::t("palette.newRuleDesc").to_string(),
                "n",
                PaletteAction::NewRule,
            ),
            (
                "focus-search",
                i18n::t("palette.focusSearch").to_string(),
                i18n::t("palette.focusSearchDesc").to_string(),
                "/",
                PaletteAction::FocusSearch,
            ),
            (
                "clear-filters",
                i18n::t("palette.clearFilters").to_string(),
                i18n::t("palette.showAllEvents").to_string(),
                "all",
                PaletteAction::ClearFilters,
            ),
            (
                "toggle-auto-refresh",
                i18n::t("palette.toggleAuto").to_string(),
                i18n::t("palette.autoOn").to_string(),
                "auto",
                PaletteAction::ToggleAutoRefresh,
            ),
            (
                "refresh",
                i18n::t("palette.refreshNow").to_string(),
                i18n::t("palette.reloadData").to_string(),
                "r",
                PaletteAction::Refresh,
            ),
            (
                "show-failed",
                i18n::t("palette.showFailed").to_string(),
                "outcome=failed".to_string(),
                "outcome=failed",
                PaletteAction::ShowFailed,
            ),
            (
                "show-login",
                i18n::t("palette.showLogin").to_string(),
                "category=login".to_string(),
                "cat=login",
                PaletteAction::ShowLogin,
            ),
            (
                "show-ddl",
                i18n::t("palette.showDdl").to_string(),
                "category=ddl".to_string(),
                "cat=ddl",
                PaletteAction::ShowDdl,
            ),
            (
                "language",
                i18n::t("palette.language").to_string(),
                i18n::t("palette.languageDesc").to_string(),
                "lang",
                PaletteAction::ToggleLanguage,
            ),
            (
                "theme",
                i18n::t("palette.theme").to_string(),
                i18n::t("palette.themeDesc").to_string(),
                "theme",
                PaletteAction::ToggleTheme,
            ),
            (
                "lock",
                i18n::t("palette.lock").to_string(),
                i18n::t("palette.lockDesc").to_string(),
                "lock",
                PaletteAction::Lock,
            ),
        ];
        for (id, label, desc, shortcut, action) in expected {
            let cmd = command(&commands, id);
            assert_eq!(cmd.label, label, "{id} label");
            assert_eq!(cmd.desc, desc, "{id} desc");
            assert_eq!(cmd.shortcut, shortcut, "{id} shortcut");
            assert_eq!(cmd.action, action, "{id} action");
            assert!(cmd.enabled, "{id} enabled");
        }
    }

    #[test]
    fn range_commands_cover_all_named_ranges_but_never_custom() {
        let commands = catalog(&context());
        let ranges: Vec<_> = commands
            .iter()
            .filter(|cmd| cmd.id.starts_with("range-"))
            .collect();
        assert_eq!(ranges.len(), 6);
        for (cmd, range) in ranges.iter().zip([
            RangePreset::All,
            RangePreset::Last15m,
            RangePreset::Last1h,
            RangePreset::Last24h,
            RangePreset::Last7d,
            RangePreset::Last30d,
        ]) {
            assert_eq!(cmd.id, format!("range-{}", range.key()));
            assert_eq!(cmd.action, PaletteAction::SetRange(range));
            assert_eq!(cmd.shortcut, format!("range={}", range.key()));
            assert_eq!(cmd.desc, i18n::t("palette.windowFilter"));
            assert_eq!(
                cmd.label,
                i18n::t_fmt("palette.setRange", &[("label", range.label())])
            );
            assert!(cmd.enabled);
        }
        assert!(!commands.iter().any(|cmd| cmd.id == "range-custom"));
    }

    #[test]
    fn absent_instance_and_auto_refresh_state_change_copy_and_enabled() {
        let mut ctx = context();
        ctx.selected_instance = None;
        ctx.auto_refresh = false;
        ctx.can_mutate = false;
        let commands = catalog(&ctx);

        let edit = command(&commands, "edit-instance");
        assert_eq!(edit.desc, i18n::t("palette.noInstance"));
        assert!(!edit.enabled);

        let scripts = command(&commands, "open-scripts");
        assert_eq!(scripts.desc, i18n::t("palette.noInstance"));
        assert!(!scripts.enabled);

        assert!(!command(&commands, "add-server").enabled);
        assert!(!command(&commands, "new-rule").enabled);

        let auto = command(&commands, "toggle-auto-refresh");
        assert_eq!(auto.desc, i18n::t("palette.autoPaused"));
        assert!(auto.enabled);

        // A viewer cannot edit or add, but reading scripts does not mutate.
        ctx.selected_instance = Some("sql-02".to_string());
        let commands = catalog(&ctx);
        assert!(command(&commands, "open-scripts").enabled);
        assert_eq!(
            command(&commands, "open-scripts").desc,
            i18n::t_fmt("palette.openScriptsDesc", &[("id", "sql-02")])
        );
        assert!(!command(&commands, "edit-instance").enabled);
    }

    #[test]
    fn filtering_is_case_insensitive_over_label_desc_and_shortcut_and_trims() {
        let commands = catalog(&context());
        let ids = |query: &str| -> Vec<String> {
            filter_commands(&commands, query)
                .into_iter()
                .map(|cmd| cmd.id.clone())
                .collect()
        };

        assert_eq!(ids("").len(), commands.len());
        assert_eq!(ids("   ").len(), commands.len());
        assert!(ids("SQL").contains(&"open-scripts".to_string()));
        assert!(ids("sql").contains(&"open-scripts".to_string()));
        assert_eq!(ids("range=24h"), vec!["range-24h".to_string()]);
        assert_eq!(ids("RANGE=30D"), vec!["range-30d".to_string()]);
        assert_eq!(ids("cat=login"), vec!["show-login".to_string()]);
        assert_eq!(ids("  view=AUDIT  "), vec!["view-audit".to_string()]);
        assert_eq!(
            ids("generar t-sql"),
            vec!["open-scripts".to_string()]
        );
        assert_eq!(
            ids(&i18n::t("palette.currentView").to_uppercase()),
            vec!["view-dashboard".to_string()]
        );
        assert!(ids("no-such-command-anywhere").is_empty());
    }

    #[test]
    fn selection_moves_between_input_and_items_with_wrap_and_enter_runs_target() {
        let mut state = PaletteState::default();
        state.open();
        assert!(state.is_open());
        assert!(state.input_focused());
        assert_eq!(state.enter_target(3), Some(0));
        assert_eq!(state.enter_target(0), None);

        state.move_down(0);
        assert_eq!(state.selected, None);
        state.move_up(0);
        assert_eq!(state.selected, None);

        state.move_down(3);
        assert_eq!(state.selected, Some(0));
        assert!(!state.input_focused());
        state.move_down(3);
        assert_eq!(state.selected, Some(1));
        state.move_down(3);
        assert_eq!(state.selected, Some(2));
        state.move_down(3);
        assert_eq!(state.selected, Some(0), "down wraps to the first item");
        state.move_up(3);
        assert_eq!(state.selected, None, "up from the first item returns to input");
        state.move_up(3);
        assert_eq!(state.selected, Some(2), "up from input wraps to the last item");
        state.move_up(3);
        assert_eq!(state.selected, Some(1));
        state.move_up(3);
        assert_eq!(state.selected, Some(0));
        state.move_up(3);
        assert_eq!(state.selected, None);

        state.move_down(3);
        state.move_down(3);
        assert_eq!(state.selected, Some(1));
        assert_eq!(state.enter_target(3), Some(1));
        assert_eq!(state.enter_target(1), Some(0), "stale selection clamps");
    }

    #[test]
    fn editing_resets_item_selection_and_open_close_reset_query_and_caret() {
        let mut state = PaletteState::default();
        state.open();
        state.query = "abc".to_string();
        state.query_edit = EditState::default();
        state.selected = Some(2);
        state.edited();
        assert_eq!(state.selected, None);
        assert!(state.input_focused());
        assert_eq!(state.query, "abc");

        state.close();
        assert!(!state.is_open());
        assert_eq!(state.query, "");
        assert_eq!(state.selected, None);
        assert!(!state.input_focused());

        state.open();
        assert!(state.is_open());
        assert_eq!(state.query, "");
        assert_eq!(state.selected, None);
        assert!(state.input_focused());

        state.selected = Some(1);
        state.open();
        assert!(state.is_open());
        assert_eq!(state.selected, Some(1), "opening an open palette is a no-op");
    }

    #[test]
    fn key_routing_opens_with_ctrl_or_cmd_k_and_closes_or_moves_or_runs_in_palette() {
        assert!(palette_shortcut("k", false, true, false));
        assert!(palette_shortcut("K", false, true, false));
        assert!(!palette_shortcut("k", true, true, false), "held shortcut ignored");
        assert!(!palette_shortcut("k", false, false, false));
        assert!(!palette_shortcut("k", false, true, true));
        assert!(!palette_shortcut("j", false, true, false));

        assert_eq!(
            palette_key_action("escape", false, false, false),
            PaletteKey::Close
        );
        assert_eq!(
            palette_key_action("down", false, false, false),
            PaletteKey::MoveDown
        );
        assert_eq!(
            palette_key_action("down", true, false, false),
            PaletteKey::MoveDown
        );
        assert_eq!(
            palette_key_action("up", false, false, false),
            PaletteKey::MoveUp
        );
        assert_eq!(
            palette_key_action("enter", false, false, false),
            PaletteKey::Run
        );
        assert_eq!(
            palette_key_action("enter", true, false, false),
            PaletteKey::Ignore
        );
        assert_eq!(
            palette_key_action("k", false, true, false),
            PaletteKey::Toggle
        );
        assert_eq!(
            palette_key_action("a", false, false, false),
            PaletteKey::Ignore
        );
        assert_eq!(
            palette_key_action("escape", false, false, true),
            PaletteKey::Ignore
        );
    }

    #[test]
    fn range_and_quick_filter_helpers_mirror_the_web_filter_resets() {
        let mut filters = Filters::cleared();
        filters.instance = Some("sql-01".to_string());
        filters.category = Some("login".to_string());
        filters.q = "fail".to_string();
        filters.success = Some(true);
        filters.window = Some((
            "2026-01-01T00:00:00Z".to_string(),
            "2026-01-02T00:00:00Z".to_string(),
        ));
        apply_range_filter(&mut filters, RangePreset::Last24h);
        assert_eq!(filters.range, RangePreset::Last24h);
        assert_eq!(filters.window, None);
        assert_eq!(filters.instance.as_deref(), Some("sql-01"));
        assert_eq!(filters.category.as_deref(), Some("login"));
        assert_eq!(filters.q, "fail");
        assert_eq!(filters.success, Some(true));
        assert_eq!(
            filters.range.lower_bound_rfc3339(
                crate::format::parse_time("2026-05-01T12:00:00Z").unwrap()
            ),
            Some("2026-04-30T12:00:00Z".to_string())
        );

        let mut failed = filters.clone();
        apply_quick_filter(&mut failed, QuickFilter::Failed);
        assert_eq!(failed.success, Some(false));
        assert_eq!(failed.category, None);
        assert_eq!(failed.instance, None);
        assert_eq!(failed.q, "");
        assert_eq!(failed.range, RangePreset::All);
        assert_eq!(failed.window, None);

        let mut login = filters.clone();
        apply_quick_filter(&mut login, QuickFilter::Login);
        assert_eq!(login.category.as_deref(), Some("login"));
        assert_eq!(login.success, None);
        assert_eq!(login.instance, None);
        assert_eq!(login.q, "");

        let mut ddl = filters.clone();
        apply_quick_filter(&mut ddl, QuickFilter::Ddl);
        assert_eq!(ddl.category.as_deref(), Some("ddl"));
        assert_eq!(ddl.success, None);
        assert_eq!(ddl.instance, None);
        assert_eq!(ddl.window, None);
    }

    #[test]
    fn palette_copy_mirrors_the_web_wording_in_both_languages() {
        let check = |key: &str, es: &str, en: &str| {
            assert_eq!(copy(i18n::tables::palette::ES, key), es, "ES {key}");
            assert_eq!(copy(i18n::tables::palette::EN, key), en, "EN {key}");
        };
        check("palette.title", "Paleta de comandos", "Command palette");
        check("palette.placeholder", "escribe un comando…", "type a command…");
        check("palette.none", "ningún comando coincide", "no commands match");
        check(
            "palette.foot",
            "↑↓ mover · enter ejecutar · esc cerrar",
            "↑↓ move · enter run · esc close",
        );
        check("palette.switchTo", "cambiar a {label}", "switch to {label}");
        check("palette.currentView", "vista actual", "current view");
        check(
            "palette.addServer",
            "añadir servidor / preparar agente",
            "add server / prepare agent",
        );
        check(
            "palette.editInstanceDesc",
            "editar {id}",
            "edit {id}",
        );
        check(
            "palette.noInstance",
            "ninguna instancia registrada",
            "no instance registered",
        );
        check(
            "palette.openScriptsDesc",
            "generar T-SQL para {id}",
            "generate T-SQL for {id}",
        );
        check(
            "palette.newRuleDesc",
            "abrir el formulario de reglas de alarmas",
            "open the alarms rule form",
        );
        check(
            "palette.setRange",
            "cambiar rango de tiempo: {label}",
            "set time range: {label}",
        );
        check("palette.toggleAuto", "alternar autoactualización", "toggle auto-refresh");
        check("palette.autoOn", "activada · cada 15 s", "currently on · every 15s");
        check("palette.autoPaused", "pausada", "currently paused");
        check("palette.lock", "bloquear consola", "lock console");
        check(
            "palette.lockDesc",
            "limpiar token de administrador y cerrar sesión",
            "clear admin token and sign out",
        );
        check(
            "palette.language",
            "Idioma: Español / English",
            "Language: Español / English",
        );
        check("palette.theme", "Cambiar tema", "Toggle theme");
        check("palette.range_last_30d", "Últimos 30 días", "Last 30 days");
    }
}
