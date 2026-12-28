//! Grouped settings navigation model, rail rendering and shortcut help for
//! the desktop Ajustes view.

use gpui::rgba;

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum SettingsGroup {
    General,
    Data,
    Backups,
    AccessSecurity,
    Notifications,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum SettingsSection {
    Appearance,
    Server,
    StorageRetention,
    TimeZone,
    Archive,
    Logs,
    ManualBackup,
    ScheduledBackups,
    Ldap,
    Mfa,
    Tokens,
    Sessions,
    Audit,
    Smtp,
    Channels,
    Deliveries,
    HealthChannels,
    AdminOnly,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsPanePart {
    Theme,
    Language,
    ControlPlane,
    Storage,
    Retention,
    TimeZone,
    Archive,
    Logs,
    ManualBackup,
    ScheduledBackups,
    Ldap,
    Mfa,
    Tokens,
    Sessions,
    Audit,
    Smtp,
    Channels,
    Deliveries,
    HealthChannels,
    AdminOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SettingsAvailability {
    pub can_mutate: bool,
    pub zone: bool,
}

impl SettingsAvailability {
    pub(super) fn new(can_mutate: bool, zone: bool) -> Self {
        Self { can_mutate, zone }
    }

    pub(super) fn contains(self, section: SettingsSection) -> bool {
        match section {
            SettingsSection::Appearance
            | SettingsSection::Server
            | SettingsSection::StorageRetention
            | SettingsSection::Logs
            | SettingsSection::ScheduledBackups
            | SettingsSection::Mfa
            | SettingsSection::Tokens
            | SettingsSection::Sessions
            | SettingsSection::Audit => true,
            SettingsSection::TimeZone => self.zone,
            SettingsSection::Archive
            | SettingsSection::ManualBackup
            | SettingsSection::Ldap
            | SettingsSection::Smtp
            | SettingsSection::Channels
            | SettingsSection::Deliveries
            | SettingsSection::HealthChannels => self.can_mutate,
            SettingsSection::AdminOnly => !self.can_mutate,
        }
    }
}

pub(super) const SETTINGS_GROUPS: &[(SettingsGroup, &[SettingsSection])] = &[
    (
        SettingsGroup::General,
        &[SettingsSection::Appearance, SettingsSection::Server],
    ),
    (
        SettingsGroup::Data,
        &[
            SettingsSection::StorageRetention,
            SettingsSection::TimeZone,
            SettingsSection::Archive,
            SettingsSection::Logs,
        ],
    ),
    (
        SettingsGroup::Backups,
        &[
            SettingsSection::ManualBackup,
            SettingsSection::ScheduledBackups,
        ],
    ),
    (
        SettingsGroup::AccessSecurity,
        &[
            SettingsSection::Ldap,
            SettingsSection::Mfa,
            SettingsSection::Tokens,
            SettingsSection::Sessions,
            SettingsSection::Audit,
        ],
    ),
    (
        SettingsGroup::Notifications,
        &[
            SettingsSection::Smtp,
            SettingsSection::Channels,
            SettingsSection::Deliveries,
            SettingsSection::HealthChannels,
        ],
    ),
    (
        SettingsGroup::System,
        &[SettingsSection::AdminOnly],
    ),
];

pub(super) fn settings_groups(
    availability: SettingsAvailability,
) -> Vec<(SettingsGroup, Vec<SettingsSection>)> {
    SETTINGS_GROUPS
        .iter()
        .filter_map(|(group, sections)| {
            let items: Vec<SettingsSection> = sections
                .iter()
                .copied()
                .filter(|section| availability.contains(*section))
                .collect();
            (!items.is_empty()).then_some((*group, items))
        })
        .collect()
}

pub(super) fn available_sections(availability: SettingsAvailability) -> Vec<SettingsSection> {
    settings_groups(availability)
        .into_iter()
        .flat_map(|(_, sections)| sections)
        .collect()
}

pub(super) fn default_section(availability: SettingsAvailability) -> SettingsSection {
    available_sections(availability)
        .into_iter()
        .next()
        .unwrap_or(SettingsSection::Appearance)
}

pub(super) fn group_label_key(group: SettingsGroup) -> &'static str {
    match group {
        SettingsGroup::General => "app.settings.group.general",
        SettingsGroup::Data => "app.settings.group.data",
        SettingsGroup::Backups => "app.settings.group.backups",
        SettingsGroup::AccessSecurity => "app.settings.group.access",
        SettingsGroup::Notifications => "app.settings.group.notifications",
        SettingsGroup::System => "app.settings.group.system",
    }
}

pub(super) fn section_label_key(section: SettingsSection) -> &'static str {
    match section {
        SettingsSection::Appearance => "app.settings.nav.appearance",
        SettingsSection::Server => "app.settings.nav.server",
        SettingsSection::StorageRetention => "app.settings.nav.storage_retention",
        SettingsSection::TimeZone => "app.settings.nav.time_zone",
        SettingsSection::Archive => "app.settings.nav.archive",
        SettingsSection::Logs => "app.settings.nav.logs",
        SettingsSection::ManualBackup => "app.settings.nav.backup_manual",
        SettingsSection::ScheduledBackups => "app.settings.nav.backup_scheduled",
        SettingsSection::Ldap => "app.settings.nav.ldap",
        SettingsSection::Mfa => "app.settings.nav.mfa",
        SettingsSection::Tokens => "app.settings.nav.tokens",
        SettingsSection::Sessions => "app.settings.nav.sessions",
        SettingsSection::Audit => "app.settings.nav.audit",
        SettingsSection::Smtp => "app.settings.nav.smtp",
        SettingsSection::Channels => "app.settings.nav.channels",
        SettingsSection::Deliveries => "app.settings.nav.deliveries",
        SettingsSection::HealthChannels => "app.settings.nav.health_channels",
        SettingsSection::AdminOnly => "app.settings.nav.admin_only",
    }
}

pub(super) fn section_icon(section: SettingsSection) -> &'static str {
    match section {
        SettingsSection::Appearance => "icons/palette.svg",
        SettingsSection::Server => "icons/server.svg",
        SettingsSection::StorageRetention => "icons/database.svg",
        SettingsSection::TimeZone => "icons/clock.svg",
        SettingsSection::Archive => "icons/archive.svg",
        SettingsSection::Logs => "icons/file-text.svg",
        SettingsSection::ManualBackup => "icons/download.svg",
        SettingsSection::ScheduledBackups => "icons/calendar-clock.svg",
        SettingsSection::Ldap => "icons/users.svg",
        SettingsSection::Mfa => "icons/shield-check.svg",
        SettingsSection::Tokens => "icons/key-round.svg",
        SettingsSection::Sessions => "icons/monitor.svg",
        SettingsSection::Audit => "icons/scroll-text.svg",
        SettingsSection::Smtp => "icons/mail.svg",
        SettingsSection::Channels => "icons/webhook.svg",
        SettingsSection::Deliveries => "icons/send.svg",
        SettingsSection::HealthChannels => "icons/activity.svg",
        SettingsSection::AdminOnly => "icons/lock.svg",
    }
}

pub(super) fn section_id(section: SettingsSection) -> &'static str {
    match section {
        SettingsSection::Appearance => "appearance",
        SettingsSection::Server => "server",
        SettingsSection::StorageRetention => "storage-retention",
        SettingsSection::TimeZone => "time-zone",
        SettingsSection::Archive => "archive",
        SettingsSection::Logs => "logs",
        SettingsSection::ManualBackup => "backup-manual",
        SettingsSection::ScheduledBackups => "backup-scheduled",
        SettingsSection::Ldap => "ldap",
        SettingsSection::Mfa => "mfa",
        SettingsSection::Tokens => "tokens",
        SettingsSection::Sessions => "sessions",
        SettingsSection::Audit => "audit",
        SettingsSection::Smtp => "smtp",
        SettingsSection::Channels => "channels",
        SettingsSection::Deliveries => "deliveries",
        SettingsSection::HealthChannels => "health-channels",
        SettingsSection::AdminOnly => "admin-only",
    }
}

#[cfg(test)]
pub(super) fn pane_parts(section: SettingsSection) -> &'static [SettingsPanePart] {
    use SettingsPanePart as Part;
    match section {
        SettingsSection::Appearance => &[Part::Theme, Part::Language],
        SettingsSection::Server => &[Part::ControlPlane],
        SettingsSection::StorageRetention => &[Part::Storage, Part::Retention],
        SettingsSection::TimeZone => &[Part::TimeZone],
        SettingsSection::Archive => &[Part::Archive],
        SettingsSection::Logs => &[Part::Logs],
        SettingsSection::ManualBackup => &[Part::ManualBackup],
        SettingsSection::ScheduledBackups => &[Part::ScheduledBackups],
        SettingsSection::Ldap => &[Part::Ldap],
        SettingsSection::Mfa => &[Part::Mfa],
        SettingsSection::Tokens => &[Part::Tokens],
        SettingsSection::Sessions => &[Part::Sessions],
        SettingsSection::Audit => &[Part::Audit],
        SettingsSection::Smtp => &[Part::Smtp],
        SettingsSection::Channels => &[Part::Channels],
        SettingsSection::Deliveries => &[Part::Deliveries],
        SettingsSection::HealthChannels => &[Part::HealthChannels],
        SettingsSection::AdminOnly => &[Part::AdminOnly],
    }
}

/// Settings tab that a keyboard shortcut focuses before running its action.
pub(super) fn shortcut_target(key: &str) -> Option<SettingsSection> {
    match key {
        "e" | "s" => Some(SettingsSection::StorageRetention),
        "z" => Some(SettingsSection::TimeZone),
        "c" => Some(SettingsSection::Smtp),
        "l" => Some(SettingsSection::Ldap),
        "b" => Some(SettingsSection::ManualBackup),
        "g" | "o" => Some(SettingsSection::Logs),
        "f2" | "F2" => Some(SettingsSection::Appearance),
        _ => None,
    }
}

pub(super) fn shortcut_target_for(
    key: &str,
    availability: SettingsAvailability,
) -> Option<SettingsSection> {
    shortcut_target(key).filter(|section| availability.contains(*section))
}

pub(super) const SETTINGS_SHORTCUTS: &[(&str, &str)] = &[
    ("z", "app.settings.shortcuts.time_zone"),
    ("e", "app.settings.shortcuts.retention"),
    ("c", "app.settings.shortcuts.mail"),
    ("l", "app.settings.shortcuts.directory"),
    ("s", "app.settings.shortcuts.save_retention"),
    ("b", "app.settings.shortcuts.backup"),
    ("g", "app.settings.shortcuts.log_folder"),
    ("o", "app.settings.shortcuts.open_log"),
    ("F2", "app.settings.shortcuts.theme"),
    ("r", "app.settings.shortcuts.refresh"),
    ("1-9", "app.settings.shortcuts.views"),
    ("Ctrl+B", "app.settings.shortcuts.panel"),
    ("q", "app.settings.shortcuts.quit"),
];

pub(super) fn shortcuts_close_key(key: &str) -> bool {
    key == "escape"
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsNavAction {
    FocusRail,
    FocusNext,
    FocusPrevious,
    Activate,
    LeaveRail,
    None,
}

pub(super) fn nav_key_action(
    key: &str,
    shift: bool,
    held: bool,
    rail_focused: bool,
) -> SettingsNavAction {
    match key {
        "tab" if !held => {
            if rail_focused {
                if shift {
                    SettingsNavAction::FocusPrevious
                } else {
                    SettingsNavAction::FocusNext
                }
            } else {
                SettingsNavAction::FocusRail
            }
        }
        "up" | "k" if rail_focused => SettingsNavAction::FocusPrevious,
        "down" | "j" if rail_focused => SettingsNavAction::FocusNext,
        "enter" | "space" if rail_focused && !held => SettingsNavAction::Activate,
        "escape" if rail_focused && !held => SettingsNavAction::LeaveRail,
        _ => SettingsNavAction::None,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct SettingsNavState {
    selected: Option<SettingsSection>,
    focused: Option<SettingsSection>,
    shortcuts_open: bool,
}

impl SettingsNavState {
    pub(super) fn selected(&self, availability: SettingsAvailability) -> SettingsSection {
        self.selected
            .filter(|section| availability.contains(*section))
            .unwrap_or_else(|| default_section(availability))
    }

    pub(super) fn select(
        &mut self,
        section: SettingsSection,
        availability: SettingsAvailability,
    ) -> bool {
        if !availability.contains(section) {
            return false;
        }
        let changed = self.selected(availability) != section;
        self.selected = Some(section);
        changed
    }

    pub(super) fn focus(&mut self, section: SettingsSection) {
        self.focused = Some(section);
    }

    pub(super) fn blur_rail(&mut self) {
        self.focused = None;
    }

    pub(super) fn rail_focused(&self) -> Option<SettingsSection> {
        self.focused
    }

    pub(super) fn focus_selected(&mut self, availability: SettingsAvailability) {
        self.focused = Some(self.selected(availability));
    }

    pub(super) fn focus_next(&mut self, availability: SettingsAvailability) {
        let sections = available_sections(availability);
        if sections.is_empty() {
            return;
        }
        let current = self
            .focused
            .filter(|section| availability.contains(*section))
            .unwrap_or_else(|| self.selected(availability));
        let index = sections
            .iter()
            .position(|section| *section == current)
            .unwrap_or(0);
        self.focused = Some(sections[(index + 1) % sections.len()]);
    }

    pub(super) fn focus_previous(&mut self, availability: SettingsAvailability) {
        let sections = available_sections(availability);
        if sections.is_empty() {
            return;
        }
        let current = self
            .focused
            .filter(|section| availability.contains(*section))
            .unwrap_or_else(|| self.selected(availability));
        let index = sections
            .iter()
            .position(|section| *section == current)
            .unwrap_or(0);
        let previous = if index == 0 {
            sections.len() - 1
        } else {
            index - 1
        };
        self.focused = Some(sections[previous]);
    }

    pub(super) fn activate_focused(
        &mut self,
        availability: SettingsAvailability,
    ) -> Option<SettingsSection> {
        let section = self.focused?;
        if !availability.contains(section) {
            return None;
        }
        self.selected = Some(section);
        Some(section)
    }

    pub(super) fn shortcuts_open(&self) -> bool {
        self.shortcuts_open
    }

    pub(super) fn toggle_shortcuts(&mut self) {
        self.shortcuts_open = !self.shortcuts_open;
    }

    pub(super) fn close_shortcuts(&mut self) {
        self.shortcuts_open = false;
    }
}

pub(super) fn settings_rail_child_index(
    section: SettingsSection,
    availability: SettingsAvailability,
) -> Option<usize> {
    let mut index = 0;
    for (_, sections) in settings_groups(availability) {
        index += 1; // group heading
        for item in sections {
            if item == section {
                return Some(index);
            }
            index += 1;
        }
    }
    None
}

impl ControlPlane {
    pub(super) fn settings_availability(&self) -> SettingsAvailability {
        SettingsAvailability::new(self.can_mutate(), format::zone_name().is_some())
    }

    pub(super) fn settings_active(&self) -> (SettingsAvailability, SettingsSection) {
        let availability = self.settings_availability();
        let active = self.settings_nav.selected(availability);
        (availability, active)
    }

    pub(super) fn clear_settings_section_focus(&mut self) {
        self.desktop_log.blur();
        self.retention_focused = false;
        self.smtp.blur();
        self.ldap.blur();
        self.archive.blur();
        self.channels.focused = false;
        self.zone.focused = false;
        self.server.blur();
        self.portal_tls.blur();
        self.backup_schedule.blur();
        self.security.blur();
        self.security.clear_confirm();
        self.backup_form = None;
        self.dropdown.close();
    }

    fn reveal_settings_rail(
        &self,
        section: SettingsSection,
        availability: SettingsAvailability,
    ) {
        if let Some(index) = settings_rail_child_index(section, availability) {
            self.settings_rail_scroll.scroll_to_item(index);
        }
    }

    fn switch_settings_section(
        &mut self,
        section: SettingsSection,
        focus_rail: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let availability = self.settings_availability();
        if !availability.contains(section) {
            return false;
        }
        let changed = self.settings_nav.select(section, availability);
        if changed {
            self.clear_settings_section_focus();
            self.settings_pane_scroll
                .set_offset(point(px(0.0), px(0.0)));
        }
        if focus_rail {
            self.settings_nav.focus(section);
        } else {
            self.settings_nav.blur_rail();
        }
        if changed && section == SettingsSection::Logs {
            self.refresh_desktop_log(false, cx);
        }
        self.reveal_settings_rail(section, availability);
        cx.notify();
        changed
    }

    /// Rail click: selects the tab, focuses the rail item and resets the pane.
    pub(super) fn select_settings_section(
        &mut self,
        section: SettingsSection,
        cx: &mut Context<Self>,
    ) {
        self.switch_settings_section(section, true, cx);
    }

    /// Shortcut routing: switches to the section that hosts the target field
    /// before the shortcut performs its existing action.
    pub(super) fn route_settings_shortcut(
        &mut self,
        key: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let availability = self.settings_availability();
        let Some(section) = shortcut_target_for(key, availability) else {
            return false;
        };
        self.switch_settings_section(section, false, cx);
        self.clear_settings_section_focus();
        self.settings_pane_scroll
            .set_offset(point(px(0.0), px(0.0)));
        cx.notify();
        true
    }

    pub(super) fn settings_nav_key(
        &mut self,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.view != View::Settings {
            return false;
        }
        let pressed = event.keystroke.key.as_str();
        let shift = event.keystroke.modifiers.shift;
        let rail_focused = self.settings_nav.rail_focused().is_some();
        let action = nav_key_action(pressed, shift, event.is_held, rail_focused);
        if action == SettingsNavAction::None {
            return false;
        }
        let availability = self.settings_availability();
        match action {
            SettingsNavAction::FocusRail => {
                self.settings_nav.focus_selected(availability);
                if let Some(section) = self.settings_nav.rail_focused() {
                    self.reveal_settings_rail(section, availability);
                }
                cx.notify();
            }
            SettingsNavAction::FocusNext => {
                self.settings_nav.focus_next(availability);
                if let Some(section) = self.settings_nav.rail_focused() {
                    self.reveal_settings_rail(section, availability);
                }
                cx.notify();
            }
            SettingsNavAction::FocusPrevious => {
                self.settings_nav.focus_previous(availability);
                if let Some(section) = self.settings_nav.rail_focused() {
                    self.reveal_settings_rail(section, availability);
                }
                cx.notify();
            }
            SettingsNavAction::Activate => {
                let before = self.settings_nav.selected(availability);
                if let Some(section) = self.settings_nav.activate_focused(availability) {
                    if section != before {
                        self.clear_settings_section_focus();
                        self.settings_pane_scroll
                            .set_offset(point(px(0.0), px(0.0)));
                    }
                    self.settings_nav.focus(section);
                    self.reveal_settings_rail(section, availability);
                    cx.notify();
                }
            }
            SettingsNavAction::LeaveRail => {
                self.settings_nav.blur_rail();
                cx.notify();
            }
            SettingsNavAction::None => {}
        }
        true
    }

    pub(super) fn toggle_settings_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.settings_nav.toggle_shortcuts();
        cx.notify();
    }

    pub(super) fn close_settings_shortcuts(&mut self, cx: &mut Context<Self>) {
        if self.settings_nav.shortcuts_open() {
            self.settings_nav.close_shortcuts();
            cx.notify();
        }
    }

    pub(super) fn render_settings_nav(
        &self,
        availability: SettingsAvailability,
        active: SettingsSection,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let rail_focused = self.settings_nav.rail_focused();
        let mut rail = div()
            .id("settings-nav-scroll")
            .flex()
            .flex_col()
            .gap(px(2.0))
            .flex_shrink(1.0)
            .w(px(220.0))
            .min_w(px(132.0))
            .min_h_0()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.settings_rail_scroll)
            .pr(px(6.0))
            .border_r_1()
            .border_color(rgb(theme().line));
        for (group, sections) in settings_groups(availability) {
            rail = rail.child(
                div()
                    .flex_none()
                    .pt(px(8.0))
                    .pb(px(2.0))
                    .px(px(6.0))
                    .text_size(px(9.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme().faint))
                    .truncate()
                    .child(i18n::t(group_label_key(group)).to_uppercase()),
            );
            for section in sections {
                let active_item = section == active;
                let focused_item = rail_focused == Some(section);
                let label = i18n::t(section_label_key(section)).to_string();
                let tip_label = label.clone();
                rail = rail.child(
                    div()
                        .id(SharedString::from(format!(
                            "settings-nav-{}",
                            section_id(section)
                        )))
                        .flex()
                        .items_center()
                        .flex_none()
                        .w_full()
                        .min_w_0()
                        .h(px(30.0))
                        .pl(px(8.0))
                        .pr(px(6.0))
                        .gap(px(6.0))
                        .rounded_sm()
                        .border_1()
                        .border_color(rgb(if focused_item {
                            theme().accent
                        } else if active_item {
                            theme().line2
                        } else {
                            theme().bg
                        }))
                        .bg(rgb(if active_item {
                            theme().selection
                        } else {
                            theme().bg
                        }))
                        .cursor_pointer()
                        .hover(|style| {
                            style.bg(rgb(if active_item {
                                theme().selection
                            } else {
                                theme().hover
                            }))
                        })
                        .tooltip(super::sidebar::tooltip(tip_label))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.select_settings_section(section, cx);
                        }))
                        .child(
                            div()
                                .flex_none()
                                .w(px(2.0))
                                .h(px(18.0))
                                .rounded_full()
                                .bg(rgb(if active_item {
                                    theme().sel_bar
                                } else {
                                    theme().bg
                                })),
                        )
                        .child(super::sidebar::icon(
                            section_icon(section),
                            15.0,
                            if active_item {
                                theme().text
                            } else {
                                theme().muted
                            },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(11.0))
                                .font_weight(if active_item {
                                    FontWeight::MEDIUM
                                } else {
                                    FontWeight::NORMAL
                                })
                                .text_color(rgb(if active_item {
                                    theme().text
                                } else {
                                    theme().muted
                                }))
                                .child(label),
                        ),
                );
            }
        }
        rail
    }

    pub(super) fn render_settings_pane(&self, content: Div) -> Stateful<Div> {
        div()
            .id("settings-pane-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.settings_pane_scroll)
            .pr(px(4.0))
            .child(content)
    }

    pub(super) fn render_settings_shortcuts_dialog(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if self.view != View::Settings || !self.settings_nav.shortcuts_open() {
            return None;
        }
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(12.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(rgb(theme().line))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme().accent))
                    .child(i18n::t("app.settings.shortcuts_title")),
            )
            .child(
                action_button(
                    "settings-shortcuts-close",
                    i18n::t("app.settings.shortcuts_close"),
                    theme().muted,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    this.close_settings_shortcuts(cx);
                })),
            );
        let mut list = div().flex().flex_col().gap(px(4.0));
        for &(key, label_key) in SETTINGS_SHORTCUTS {
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .py(px(2.0))
                    .child(
                        div()
                            .flex_none()
                            .w(px(58.0))
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(theme().line2))
                            .bg(rgb(theme().bg3))
                            .text_size(px(10.0))
                            .text_color(rgb(theme().accent))
                            .child(key),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_size(px(11.0))
                            .text_color(rgb(theme().text))
                            .child(i18n::t(label_key)),
                    ),
            );
        }
        let body = div()
            .id("settings-shortcuts-body")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(10.0))
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().muted))
                    .whitespace_normal()
                    .child(i18n::t("app.settings.shortcuts_description")),
            )
            .child(list);
        let dialog = div()
            .id("settings-shortcuts-dialog")
            .flex()
            .flex_col()
            .w(px(420.0))
            .max_w_full()
            .max_h_full()
            .min_h_0()
            .rounded_sm()
            .border_1()
            .border_color(rgb(theme().line2))
            .bg(rgb(theme().bg2))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(header)
            .child(body);
        Some(
            div()
                .id("settings-shortcuts-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .flex_col()
                .items_center()
                .pt(px(72.0))
                .px(px(24.0))
                .bg(rgba((theme().bg << 8) | 0xcc))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.close_settings_shortcuts(cx);
                    }),
                )
                .child(dialog),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AssetSource as _;

    fn admin() -> SettingsAvailability {
        SettingsAvailability::new(true, true)
    }

    fn viewer() -> SettingsAvailability {
        SettingsAvailability::new(false, true)
    }

    #[test]
    fn every_section_maps_to_its_icon_asset() {
        let expected = [
            (SettingsSection::Appearance, "icons/palette.svg"),
            (SettingsSection::Server, "icons/server.svg"),
            (SettingsSection::StorageRetention, "icons/database.svg"),
            (SettingsSection::TimeZone, "icons/clock.svg"),
            (SettingsSection::Archive, "icons/archive.svg"),
            (SettingsSection::Logs, "icons/file-text.svg"),
            (SettingsSection::ManualBackup, "icons/download.svg"),
            (SettingsSection::ScheduledBackups, "icons/calendar-clock.svg"),
            (SettingsSection::Ldap, "icons/users.svg"),
            (SettingsSection::Mfa, "icons/shield-check.svg"),
            (SettingsSection::Tokens, "icons/key-round.svg"),
            (SettingsSection::Sessions, "icons/monitor.svg"),
            (SettingsSection::Audit, "icons/scroll-text.svg"),
            (SettingsSection::Smtp, "icons/mail.svg"),
            (SettingsSection::Channels, "icons/webhook.svg"),
            (SettingsSection::Deliveries, "icons/send.svg"),
            (SettingsSection::HealthChannels, "icons/activity.svg"),
            (SettingsSection::AdminOnly, "icons/lock.svg"),
        ];
        for (section, path) in expected {
            assert_eq!(section_icon(section), path, "icon of {section:?}");
        }
        let mut paths: Vec<&str> = expected.iter().map(|(_, path)| *path).collect();
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), expected.len(), "icons must differ per section");
    }

    #[test]
    fn every_section_icon_is_embedded_in_sidebar_assets() {
        for (_, sections) in settings_groups(SettingsAvailability::new(true, true))
            .into_iter()
            .chain(settings_groups(SettingsAvailability::new(false, true)))
        {
            for section in sections {
                let path = section_icon(section);
                let body = super::super::sidebar::Assets
                    .load(path)
                    .unwrap()
                    .unwrap_or_else(|| panic!("{path} is not embedded for {section:?}"));
                let body = String::from_utf8(body.into_owned()).unwrap();
                assert!(body.contains("<svg"), "{path} for {section:?}");
                assert!(
                    body.contains("stroke=\"currentColor\""),
                    "{path} must stroke with currentColor"
                );
            }
        }
    }

    #[test]
    fn groups_follow_the_desktop_spec_and_hide_unavailable_items() {
        let admin_groups = settings_groups(admin());
        assert_eq!(
            admin_groups
                .iter()
                .map(|(group, _)| *group)
                .collect::<Vec<_>>(),
            vec![
                SettingsGroup::General,
                SettingsGroup::Data,
                SettingsGroup::Backups,
                SettingsGroup::AccessSecurity,
                SettingsGroup::Notifications,
            ]
        );
        assert_eq!(
            available_sections(admin()),
            vec![
                SettingsSection::Appearance,
                SettingsSection::Server,
                SettingsSection::StorageRetention,
                SettingsSection::TimeZone,
                SettingsSection::Archive,
                SettingsSection::Logs,
                SettingsSection::ManualBackup,
                SettingsSection::ScheduledBackups,
                SettingsSection::Ldap,
                SettingsSection::Mfa,
                SettingsSection::Tokens,
                SettingsSection::Sessions,
                SettingsSection::Audit,
                SettingsSection::Smtp,
                SettingsSection::Channels,
                SettingsSection::Deliveries,
                SettingsSection::HealthChannels,
            ]
        );

        let viewer_groups = settings_groups(viewer());
        assert_eq!(
            viewer_groups
                .iter()
                .map(|(group, _)| *group)
                .collect::<Vec<_>>(),
            vec![
                SettingsGroup::General,
                SettingsGroup::Data,
                SettingsGroup::Backups,
                SettingsGroup::AccessSecurity,
                SettingsGroup::System,
            ]
        );
        assert_eq!(
            available_sections(viewer()),
            vec![
                SettingsSection::Appearance,
                SettingsSection::Server,
                SettingsSection::StorageRetention,
                SettingsSection::TimeZone,
                SettingsSection::Logs,
                SettingsSection::ScheduledBackups,
                SettingsSection::Mfa,
                SettingsSection::Tokens,
                SettingsSection::Sessions,
                SettingsSection::Audit,
                SettingsSection::AdminOnly,
            ]
        );
        assert!(!SettingsAvailability::new(true, false).contains(SettingsSection::TimeZone));
    }

    #[test]
    fn default_section_is_the_first_available_item() {
        assert_eq!(default_section(admin()), SettingsSection::Appearance);
        assert_eq!(default_section(viewer()), SettingsSection::Appearance);
        assert_eq!(
            default_section(SettingsAvailability::new(true, false)),
            SettingsSection::Appearance
        );
    }

    #[test]
    fn selection_falls_back_when_the_section_is_not_available() {
        let mut state = SettingsNavState::default();
        assert!(state.select(SettingsSection::ManualBackup, admin()));
        assert_eq!(state.selected(admin()), SettingsSection::ManualBackup);
        assert_eq!(state.selected(viewer()), SettingsSection::Appearance);
        let before = state.selected(viewer());
        assert!(!state.select(SettingsSection::Smtp, viewer()));
        assert_eq!(state.selected(viewer()), before);
        assert_eq!(
            SettingsNavState::default().selected(admin()),
            SettingsSection::Appearance
        );
    }

    #[test]
    fn rail_focus_moves_wraps_activates_and_leaves() {
        let mut state = SettingsNavState::default();
        state.focus_selected(admin());
        assert_eq!(state.rail_focused(), Some(SettingsSection::Appearance));
        state.focus_next(admin());
        assert_eq!(state.rail_focused(), Some(SettingsSection::Server));
        state.focus_previous(admin());
        assert_eq!(state.rail_focused(), Some(SettingsSection::Appearance));
        state.focus_previous(admin());
        assert_eq!(
            state.rail_focused(),
            Some(SettingsSection::HealthChannels)
        );
        assert_eq!(
            state.activate_focused(admin()),
            Some(SettingsSection::HealthChannels)
        );
        assert_eq!(state.selected(admin()), SettingsSection::HealthChannels);
        state.blur_rail();
        assert_eq!(state.rail_focused(), None);
        assert_eq!(state.activate_focused(admin()), None);

        state.focus_previous(viewer());
        assert_eq!(state.rail_focused(), Some(SettingsSection::AdminOnly));
    }

    #[test]
    fn each_section_pane_has_only_its_own_parts() {
        assert_eq!(
            pane_parts(SettingsSection::Appearance),
            &[SettingsPanePart::Theme, SettingsPanePart::Language]
        );
        assert_eq!(
            pane_parts(SettingsSection::StorageRetention),
            &[SettingsPanePart::Storage, SettingsPanePart::Retention]
        );
        assert_eq!(
            pane_parts(SettingsSection::Server),
            &[SettingsPanePart::ControlPlane]
        );
        assert_eq!(
            pane_parts(SettingsSection::Tokens),
            &[SettingsPanePart::Tokens]
        );
        assert_eq!(
            pane_parts(SettingsSection::Archive),
            &[SettingsPanePart::Archive]
        );
        assert_eq!(
            pane_parts(SettingsSection::ScheduledBackups),
            &[SettingsPanePart::ScheduledBackups]
        );
        assert_eq!(
            pane_parts(SettingsSection::HealthChannels),
            &[SettingsPanePart::HealthChannels]
        );
        assert_eq!(
            pane_parts(SettingsSection::AdminOnly),
            &[SettingsPanePart::AdminOnly]
        );
    }

    #[test]
    fn shortcuts_route_each_tab_to_the_section_it_targets() {
        assert_eq!(shortcut_target("z"), Some(SettingsSection::TimeZone));
        assert_eq!(
            shortcut_target("e"),
            Some(SettingsSection::StorageRetention)
        );
        assert_eq!(
            shortcut_target("s"),
            Some(SettingsSection::StorageRetention)
        );
        assert_eq!(shortcut_target("c"), Some(SettingsSection::Smtp));
        assert_eq!(shortcut_target("l"), Some(SettingsSection::Ldap));
        assert_eq!(shortcut_target("b"), Some(SettingsSection::ManualBackup));
        assert_eq!(shortcut_target("g"), Some(SettingsSection::Logs));
        assert_eq!(shortcut_target("o"), Some(SettingsSection::Logs));
        assert_eq!(shortcut_target("f2"), Some(SettingsSection::Appearance));
        assert_eq!(shortcut_target("r"), None);
        assert_eq!(shortcut_target("x"), None);

        assert_eq!(
            shortcut_target_for("z", viewer()),
            Some(SettingsSection::TimeZone)
        );
        assert_eq!(
            shortcut_target_for("e", viewer()),
            Some(SettingsSection::StorageRetention)
        );
        assert_eq!(shortcut_target_for("c", viewer()), None);
        assert_eq!(shortcut_target_for("l", viewer()), None);
        assert_eq!(shortcut_target_for("b", viewer()), None);
        assert_eq!(
            shortcut_target_for("g", viewer()),
            Some(SettingsSection::Logs)
        );
        assert_eq!(
            shortcut_target_for("f2", viewer()),
            Some(SettingsSection::Appearance)
        );
        assert_eq!(
            shortcut_target_for("c", admin()),
            Some(SettingsSection::Smtp)
        );
        assert_eq!(
            shortcut_target_for("l", admin()),
            Some(SettingsSection::Ldap)
        );
        assert_eq!(
            shortcut_target_for("b", admin()),
            Some(SettingsSection::ManualBackup)
        );
    }

    #[test]
    fn shortcuts_help_opens_and_closes_from_the_escape_key() {
        let mut state = SettingsNavState::default();
        assert!(!state.shortcuts_open());
        state.toggle_shortcuts();
        assert!(state.shortcuts_open());
        assert!(shortcuts_close_key("escape"));
        assert!(!shortcuts_close_key("enter"));
        state.toggle_shortcuts();
        assert!(!state.shortcuts_open());
        state.toggle_shortcuts();
        state.close_shortcuts();
        assert!(!state.shortcuts_open());
        assert_eq!(SETTINGS_SHORTCUTS.len(), 13);
        assert_eq!(SETTINGS_SHORTCUTS[0].0, "z");
        assert_eq!(SETTINGS_SHORTCUTS[12].0, "q");
    }

    #[test]
    fn rail_keys_cover_tab_arrows_enter_space_and_escape() {
        assert_eq!(
            nav_key_action("tab", false, false, false),
            SettingsNavAction::FocusRail
        );
        assert_eq!(
            nav_key_action("tab", false, false, true),
            SettingsNavAction::FocusNext
        );
        assert_eq!(
            nav_key_action("tab", true, false, true),
            SettingsNavAction::FocusPrevious
        );
        assert_eq!(
            nav_key_action("down", false, false, true),
            SettingsNavAction::FocusNext
        );
        assert_eq!(
            nav_key_action("k", false, false, true),
            SettingsNavAction::FocusPrevious
        );
        assert_eq!(
            nav_key_action("enter", false, false, true),
            SettingsNavAction::Activate
        );
        assert_eq!(
            nav_key_action("space", false, false, true),
            SettingsNavAction::Activate
        );
        assert_eq!(
            nav_key_action("escape", false, false, true),
            SettingsNavAction::LeaveRail
        );
        assert_eq!(
            nav_key_action("enter", false, false, false),
            SettingsNavAction::None
        );
    }

    #[test]
    fn settings_navigation_copy_exists_in_both_languages() {
        for lang in [i18n::Lang::Es, i18n::Lang::En] {
            for group in [
                SettingsGroup::General,
                SettingsGroup::Data,
                SettingsGroup::Backups,
                SettingsGroup::AccessSecurity,
                SettingsGroup::Notifications,
                SettingsGroup::System,
            ] {
                let key = group_label_key(group);
                assert_ne!(table_text(lang, key), key, "missing group label {key}");
            }
            for section in [
                SettingsSection::Appearance,
                SettingsSection::Server,
                SettingsSection::StorageRetention,
                SettingsSection::TimeZone,
                SettingsSection::Archive,
                SettingsSection::Logs,
                SettingsSection::ManualBackup,
                SettingsSection::ScheduledBackups,
                SettingsSection::Ldap,
                SettingsSection::Mfa,
                SettingsSection::Tokens,
                SettingsSection::Sessions,
                SettingsSection::Audit,
                SettingsSection::Smtp,
                SettingsSection::Channels,
                SettingsSection::Deliveries,
                SettingsSection::HealthChannels,
                SettingsSection::AdminOnly,
            ] {
                let key = section_label_key(section);
                assert_ne!(table_text(lang, key), key, "missing nav label {key}");
            }
            for &(_, key) in SETTINGS_SHORTCUTS {
                assert_ne!(table_text(lang, key), key, "missing shortcut copy {key}");
            }
            for key in [
                "app.settings.subtitle",
                "app.settings.shortcuts_button",
                "app.settings.shortcuts_title",
                "app.settings.shortcuts_description",
                "app.settings.shortcuts_close",
                "app.settings.nav_label",
            ] {
                assert_ne!(table_text(lang, key), key, "missing copy {key}");
            }
        }
        assert_eq!(
            table_text(i18n::Lang::Es, "app.settings.subtitle"),
            "Configuración del plano de control"
        );
        assert_eq!(
            table_text(i18n::Lang::En, "app.settings.subtitle"),
            "Control plane settings"
        );
        assert_eq!(
            table_text(i18n::Lang::Es, "app.settings.shortcuts_button"),
            "Atajos"
        );
        assert_eq!(
            table_text(i18n::Lang::En, "app.settings.shortcuts_button"),
            "Shortcuts"
        );
        assert_eq!(
            table_text(i18n::Lang::Es, "app.settings.group.backups"),
            "Copias de seguridad"
        );
        assert_eq!(
            table_text(i18n::Lang::En, "app.settings.group.backups"),
            "Backups"
        );
    }
}
