//! Ajustes → "Zona horaria": the platform zone every view shows its times in.
//! Conversion lives in `crate::format`; this is the refresh, the searchable
//! list and the save. Older servers have no setting, so there is no section.

use super::*;
use crate::api::ZoneOption;
use crate::text_input::FieldId;

#[derive(Default)]
pub(super) struct ZoneState {
    pub(super) search: String,
    pub(super) search_edit: EditState,
    pub(super) focused: bool,
    /// Zone chosen in the list and not saved yet.
    pub(super) picked: Option<String>,
    options: Vec<ZoneOption>,
    options_error: Option<String>,
    saving: bool,
    /// Result of the last save: `(succeeded, text)`.
    message: Option<(bool, String)>,
    /// A save makes the answers of earlier reads stale.
    generation: u64,
    scroll: ScrollHandle,
}

impl ZoneState {
    /// Drops the typed search and the unsaved choice.
    pub(super) fn close(&mut self) {
        self.search.clear();
        self.search_edit = EditState::default();
        self.focused = false;
        self.picked = None;
        self.message = None;
    }
}

/// What the Settings section shows where the zone list goes.
#[derive(Debug, PartialEq)]
pub(super) enum ListState<'a> {
    Loading,
    Failed(&'a str),
    /// The list, with the error of a later reload if it failed.
    Ready(Option<&'a str>),
}

pub(super) fn list_state(count: usize, error: Option<&str>) -> ListState<'_> {
    match error {
        _ if count > 0 => ListState::Ready(error),
        Some(error) => ListState::Failed(error),
        None => ListState::Loading,
    }
}

/// Zones whose name holds every word typed; `_` reads as a space.
pub(super) fn matching<'a>(options: &'a [ZoneOption], search: &str) -> Vec<&'a ZoneOption> {
    let plain = |text: &str| text.to_lowercase().replace('_', " ");
    let search = plain(search);
    options
        .iter()
        .filter(|option| {
            let name = plain(&option.name);
            search.split_whitespace().all(|word| name.contains(word))
        })
        .collect()
}

/// The zone that "Guardar" would store: the picked one while the search shows
/// it, else the first match of a search, else the saved one.
pub(super) fn chosen_zone(
    options: &[ZoneOption],
    search: &str,
    picked: Option<&str>,
    saved: &str,
) -> String {
    let matches = matching(options, search);
    if let Some(picked) = picked {
        if matches.iter().any(|option| option.name == picked) {
            return picked.to_string();
        }
    }
    matches
        .first()
        .filter(|_| !search.trim().is_empty())
        .map_or_else(|| saved.to_string(), |option| option.name.clone())
}

/// Position `delta` rows from `current` in the matches, staying inside them.
pub(super) fn step_zone(matches: &[&ZoneOption], current: &str, delta: isize) -> Option<usize> {
    let last = matches.len().checked_sub(1)?;
    Some(
        match matches.iter().position(|option| option.name == current) {
            Some(index) => index.saturating_add_signed(delta).min(last),
            None => 0,
        },
    )
}

pub(super) fn offset_label(seconds: i64) -> String {
    let sign = if seconds < 0 { '-' } else { '+' };
    let minutes = seconds.abs() / 60;
    format!("UTC{sign}{:02}:{:02}", minutes / 60, minutes % 60)
}

/// "Current time there" line; without the list offset there is no time to show.
pub(super) fn preview_text(options: &[ZoneOption], zone: &str, now: DateTime<Utc>) -> String {
    match options.iter().find(|option| option.name == zone) {
        Some(option) => i18n::t_fmt(
            "zone_view.preview_time",
            &[
                ("zone", zone),
                (
                    "time",
                    &(now + chrono::Duration::seconds(option.offset_seconds))
                        .format("%Y-%m-%d %H:%M:%S")
                        .to_string(),
                ),
                ("offset", &offset_label(option.offset_seconds)),
            ],
        ),
        None => i18n::t_fmt("zone_view.preview_time_none", &[("zone", zone)]),
    }
}

impl ControlPlane {
    /// Reads the platform zone, on every refresh so that a change made in
    /// another console shows up.
    pub(super) fn refresh_zone(&mut self, cx: &mut Context<Self>) {
        let Some(token) = self.token.clone() else {
            return;
        };
        let generation = self.zone.generation;
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_platform_zone(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.zone.generation != generation {
                    return;
                }
                match result {
                    Ok(zone) => this.apply_zone(zone, cx),
                    Err(api::FetchError::Unauthorized) => this.on_unauthorized(),
                    // Keep what is known; the next refresh asks again.
                    Err(api::FetchError::Other(_)) => return,
                }
                cx.notify();
            });
        })
        .detach();
        if self.view == View::Settings {
            self.refresh_zone_options(cx);
        }
    }

    /// The list and its current offsets, for the Settings section.
    pub(super) fn refresh_zone_options(&mut self, cx: &mut Context<Self>) {
        let Some(token) = self.token.clone() else {
            return;
        };
        // A retry is loading again, not failed.
        self.zone.options_error = None;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::fetch_time_zones(&api_base, &token, &tls) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(options) => {
                        this.zone.options = options;
                        this.zone.options_error = None;
                    }
                    Err(api::FetchError::Unauthorized) => this.on_unauthorized(),
                    Err(api::FetchError::Other(message)) => this.zone.options_error = Some(message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Every view converts when it draws, so only the reports have to reload.
    fn apply_zone(&mut self, zone: Option<format::Zone>, cx: &mut Context<Self>) {
        let name = zone.as_ref().map(|zone| zone.name().to_string());
        if !format::set_zone(zone) {
            return;
        }
        let Some(name) = name else {
            return;
        };
        if self.reports.follow_zone(&name, Utc::now()) && self.view == View::Reports {
            self.refresh_reports(cx);
        }
    }

    fn chosen(&self) -> String {
        chosen_zone(
            &self.zone.options,
            &self.zone.search,
            self.zone.picked.as_deref(),
            &format::zone_label(),
        )
    }

    /// `z` on the Settings view and a click on the search box.
    pub(super) fn focus_zone(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) {
            return;
        }
        // The section is only on screen once the storage block has loaded too.
        if format::zone_name().is_none() || self.storage.is_none() {
            return;
        }
        self.retention_focused = false;
        self.smtp.blur();
        self.ldap.blur();
        self.archive.blur();
        self.channels.focused = false;
        self.zone.focused = true;
        if self.zone.options.is_empty() {
            self.refresh_zone_options(cx);
        }
        cx.notify();
    }

    /// Keys of the focused search box; its editing keys were already taken.
    pub(super) fn zone_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => self.zone.close(),
            "enter" if !event.is_held => self.save_zone(cx),
            "up" | "down" => {
                let matches = matching(&self.zone.options, &self.zone.search);
                let delta = if key == "up" { -1 } else { 1 };
                if let Some(index) = step_zone(&matches, &self.chosen(), delta) {
                    self.zone.picked = Some(matches[index].name.clone());
                    self.zone.scroll.scroll_to_item(index);
                    self.zone.message = None;
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// A new search starts at its first match.
    pub(super) fn zone_searched(&mut self) {
        self.zone.message = None;
        self.zone.scroll.scroll_to_item(0);
    }

    fn save_zone(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || self.zone.saving {
            return;
        }
        let name = self.chosen();
        if format::zone_name().as_deref() == Some(name.as_str()) {
            return;
        }
        let Some(token) = self.token.clone() else {
            return;
        };
        self.zone.saving = true;
        self.zone.message = None;
        self.zone.generation = self.zone.generation.wrapping_add(1);
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::update_platform_zone(&api_base, &token, &tls, &name) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.zone.saving = false;
                this.zone.generation = this.zone.generation.wrapping_add(1);
                match result {
                    Ok(zone) => {
                        this.zone.close();
                        this.zone.message =
                            Some((true, i18n::t("zone_view.saved").to_string()));
                        this.apply_zone(Some(zone), cx);
                    }
                    Err(error) if error == api::unauthorized_message() => this.on_unauthorized(),
                    Err(error) => {
                        this.zone.message = Some((
                            false,
                            i18n::t_fmt("zone_view.save_failed", &[("error", &error)]),
                        ))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// `None` while the server has not told the zone (older servers never do).
    pub(super) fn render_zone_section(
        &self,
        now: DateTime<Utc>,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let saved = format::zone_name()?;
        let admin = self.can_mutate();
        let chosen = if admin { self.chosen() } else { saved.clone() };
        let line = |text: String, color: u32| {
            div()
                .text_size(px(11.0))
                .text_color(rgb(color))
                .whitespace_normal()
                .child(text)
        };
        let mut section = dash_section_focus(
            i18n::t("zone_view.title"),
            i18n::t("zone_view.subtitle").to_string(),
            self.zone.focused,
        )
        .child(settings_row(
            i18n::t("zone_view.current_zone"),
            saved.clone(),
        ));
        if admin {
            let field = self.text_field(
                FieldId::ZoneSearch,
                i18n::t("zone_view.search_placeholder"),
                cx,
            );
            section = section.child(
                input_box("settings-zone-search", "/", self.zone.focused, field)
                    .w(px(320.0))
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.focus_zone(cx);
                    })),
            );
            let matches = matching(&self.zone.options, &self.zone.search);
            let mut list = div()
                .id("settings-zone-list")
                .flex()
                .flex_col()
                .max_w(px(420.0))
                .max_h(px(140.0))
                .overflow_y_scroll()
                .track_scroll(&self.zone.scroll)
                .occlude()
                .border_1()
                .border_color(rgb(theme().line));
            for option in &matches {
                let selected = option.name == chosen;
                let name = option.name.clone();
                list = list.child(
                    div()
                        .id(SharedString::from(format!("zone-{}", option.name)))
                        .flex()
                        .flex_none()
                        .justify_between()
                        .gap(px(12.0))
                        .px(px(8.0))
                        .py(px(1.0))
                        .cursor_pointer()
                        .text_size(px(11.0))
                        .bg(rgb(if selected {
                            theme().selection
                        } else {
                            theme().bg
                        }))
                        .hover(|style| style.bg(rgb(theme().hover)))
                        .child(option.name.clone())
                        .child(
                            div()
                                .text_color(rgb(theme().faint))
                                .child(offset_label(option.offset_seconds)),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            window.focus(&this.focus_handle, cx);
                            this.focus_zone(cx);
                            this.zone.picked = Some(name.clone());
                            this.zone.message = None;
                        })),
                );
            }
            let state = list_state(self.zone.options.len(), self.zone.options_error.as_deref());
            if let ListState::Failed(error) | ListState::Ready(Some(error)) = state {
                section = section
                    .child(line(
                        i18n::t_fmt("zone_view.list_failed", &[("error", error)]),
                        theme().danger,
                    ))
                    .child(
                        div().flex().child(
                            action_button(
                                "settings-zone-retry",
                                i18n::t("zone_view.retry"),
                                theme().text,
                            )
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.refresh_zone_options(cx)),
                                ),
                        ),
                    );
            }
            section = match state {
                ListState::Loading => section.child(line(
                    i18n::t("zone_view.loading").to_string(),
                    theme().faint,
                )),
                ListState::Failed(_) => section,
                ListState::Ready(_) if matches.is_empty() => section.child(line(
                    i18n::t("zone_view.no_matches").to_string(),
                    theme().faint,
                )),
                ListState::Ready(_) => section.child(list),
            };
        }
        section = section.child(line(
            preview_text(&self.zone.options, &chosen, now),
            theme().text,
        ));
        if admin {
            let can_save = !self.zone.saving && chosen != saved;
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        gated_button(
                            can_save,
                            "settings-zone-save",
                            if self.zone.saving {
                                i18n::t("zone_view.saving")
                            } else {
                                i18n::t("zone_view.save")
                            },
                            theme().success,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.save_zone(cx))),
                    )
                    .child(line(
                        i18n::t("zone_view.list_hints").to_string(),
                        theme().faint,
                    )),
            );
        } else {
            section = section.child(line(
                i18n::t("zone_view.admin_only").to_string(),
                theme().faint,
            ));
        }
        if let Some((ok, text)) = &self.zone.message {
            section = section.child(line(
                text.clone(),
                if *ok { theme().success } else { theme().danger },
            ));
        }
        Some(section)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Vec<ZoneOption> {
        [
            ("America/New_York", -14400),
            ("America/Tegucigalpa", -21600),
            ("Asia/Kolkata", 19800),
        ]
        .into_iter()
        .map(|(name, offset_seconds)| ZoneOption {
            name: name.to_string(),
            offset_seconds,
        })
        .collect()
    }

    fn names(search: &str) -> Vec<String> {
        matching(&options(), search)
            .iter()
            .map(|option| option.name.clone())
            .collect()
    }

    #[test]
    fn search_matches_words_of_the_name() {
        assert_eq!(names("").len(), 3);
        assert_eq!(names("new york"), ["America/New_York"]);
        assert_eq!(names(" AMERICA tegu "), ["America/Tegucigalpa"]);
        assert!(names("madrid").is_empty());
    }

    #[test]
    fn the_saved_zone_stays_until_another_is_picked_or_searched() {
        let chosen = |search: &str, picked: Option<&str>| {
            chosen_zone(&options(), search, picked, "America/Tegucigalpa")
        };
        assert_eq!(chosen("", None), "America/Tegucigalpa");
        assert_eq!(chosen("", Some("Asia/Kolkata")), "Asia/Kolkata");
        assert_eq!(chosen("york", None), "America/New_York");
        assert_eq!(chosen("york", Some("Asia/Kolkata")), "America/New_York");
        assert_eq!(chosen("madrid", None), "America/Tegucigalpa");
    }

    #[test]
    fn arrows_stay_inside_the_matches() {
        let all = options();
        let matches = matching(&all, "");
        assert_eq!(step_zone(&matches, "America/New_York", -1), Some(0));
        assert_eq!(step_zone(&matches, "America/New_York", 1), Some(1));
        assert_eq!(step_zone(&matches, "Asia/Kolkata", 1), Some(2));
        assert_eq!(step_zone(&matches, "UTC", 1), Some(0));
        assert_eq!(step_zone(&[], "UTC", 1), None);
    }

    #[test]
    fn a_failed_list_is_not_shown_as_loading() {
        assert_eq!(list_state(0, None), ListState::Loading);
        assert_eq!(list_state(0, Some("boom")), ListState::Failed("boom"));
        assert_eq!(list_state(3, None), ListState::Ready(None));
        assert_eq!(list_state(3, Some("boom")), ListState::Ready(Some("boom")));
    }

    #[test]
    fn the_preview_shows_the_current_time_there() {
        let now = format::parse_time("2026-05-02T03:00:00Z").unwrap();
        assert_eq!(
            preview_text(&options(), "America/Tegucigalpa", now),
            "Hora actual en America/Tegucigalpa: 2026-05-01 21:00:00 (UTC-06:00)"
        );
        assert_eq!(
            preview_text(&options(), "Asia/Kolkata", now),
            "Hora actual en Asia/Kolkata: 2026-05-02 08:30:00 (UTC+05:30)"
        );
        assert_eq!(preview_text(&[], "UTC", now), "Hora actual en UTC: —");
    }
}
