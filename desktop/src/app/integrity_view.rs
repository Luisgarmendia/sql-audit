//! Integridad view: integrity seals, verification and on-demand sealing for a
//! selected instance.

use super::*;

pub(super) fn empty_instances_title() -> &'static str {
    i18n::t("integrity_view.empty_instances_title")
}
pub(super) fn empty_instances_detail() -> &'static str {
    i18n::t("integrity_view.empty_instances_detail")
}
pub(super) fn empty_seals() -> &'static str {
    i18n::t("integrity_view.empty_seals")
}
pub(super) fn empty_reconciliation() -> &'static str {
    i18n::t("integrity_view.empty_reconciliation")
}

pub(super) fn known_instance_ids(snapshot: Option<&Snapshot>) -> Vec<String> {
    let mut ids = Vec::new();
    let Some(snapshot) = snapshot else {
        return ids;
    };
    for instance in &snapshot.instances {
        let id = instance.id.trim();
        if !id.is_empty() && !ids.iter().any(|known: &String| known == id) {
            ids.push(id.to_string());
        }
    }
    for agent in &snapshot.agents {
        let id = agent.instance_id.trim();
        if !id.is_empty() && !ids.iter().any(|known: &String| known == id) {
            ids.push(id.to_string());
        }
    }
    ids
}

fn instance_option_label(instance: &Instance) -> String {
    if instance.name.is_empty() || instance.name == instance.id {
        instance.id.clone()
    } else {
        format!("{} ({})", instance.name, instance.id)
    }
}

pub(super) fn integrity_instance_options(
    current: Option<&String>,
    snapshot: Option<&Snapshot>,
) -> Vec<PickerOption> {
    let mut options: Vec<PickerOption> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    if let Some(snapshot) = snapshot {
        for instance in &snapshot.instances {
            let id = instance.id.trim();
            if id.is_empty() || seen.iter().any(|known| known == id) {
                continue;
            }
            seen.push(id.to_string());
            options.push(PickerOption {
                value: PickerValue::IntegrityInstance(Some(id.to_string())),
                label: instance_option_label(instance),
            });
        }
        for agent in &snapshot.agents {
            let id = agent.instance_id.trim();
            if id.is_empty() || seen.iter().any(|known| known == id) {
                continue;
            }
            seen.push(id.to_string());
            options.push(PickerOption {
                value: PickerValue::IntegrityInstance(Some(id.to_string())),
                label: id.to_string(),
            });
        }
    }
    if let Some(current) = current
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
    {
        if !seen.iter().any(|known| known == current) {
            options.push(PickerOption {
                value: PickerValue::IntegrityInstance(Some(current.to_string())),
                label: current.to_string(),
            });
        }
    }
    options
}

/// Keeps the requested instance when it is known (or before the snapshot
/// arrives), otherwise falls back to the first known instance.
pub(super) fn resolve_instance(selected: Option<&str>, known: &[String]) -> Option<String> {
    let selected = selected.map(str::trim).filter(|value| !value.is_empty());
    if let Some(selected) = selected {
        if known.is_empty() || known.iter().any(|id| id == selected) {
            return Some(selected.to_string());
        }
    }
    known.first().cloned()
}

pub(super) fn missing_hours_for_instance(dashboard: Option<&Dashboard>, instance_id: &str) -> i64 {
    dashboard
        .and_then(|dashboard| dashboard.attention.as_ref())
        .and_then(|attention| {
            attention
                .integrity
                .instances
                .iter()
                .find(|instance| instance.instance_id == instance_id)
        })
        .map_or(0, |instance| instance.missing_hours)
}

pub(super) fn short_hash(hash: &str) -> String {
    let chars: Vec<char> = hash.chars().collect();
    if chars.len() <= 16 {
        return hash.to_string();
    }
    let head: String = chars[..8].iter().collect();
    let tail: String = chars[chars.len() - 8..].iter().collect();
    format!("{head}…{tail}")
}

pub(super) fn seals_summary(seals: Option<&[api::IntegritySeal]>) -> String {
    let Some(rows) = seals else {
        return i18n::t("integrity_view.seals_none").to_string();
    };
    if rows.is_empty() {
        return i18n::t("integrity_view.seals_zero").to_string();
    }
    let last = rows
        .iter()
        .max_by(|a, b| {
            format::parse_time(&a.period_end)
                .cmp(&format::parse_time(&b.period_end))
                .then_with(|| a.period_end.cmp(&b.period_end))
        })
        .expect("non-empty seals");
    i18n::t_fmt(
        "integrity_view.seals_summary",
        &[
            ("count", &format::format_count(rows.len() as i64)),
            ("last", &format::format_exact(&last.period_end)),
        ],
    )
}

/// Range verified by the view: the span covered by listed seals, or the last
/// 24 hours when there are none (same logic as the web integrity panel).
pub(super) fn verify_range(seals: &[api::IntegritySeal], now: DateTime<Utc>) -> (String, String) {
    let starts: Vec<DateTime<Utc>> = seals
        .iter()
        .filter_map(|seal| format::parse_time(&seal.period_start))
        .collect();
    let ends: Vec<DateTime<Utc>> = seals
        .iter()
        .filter_map(|seal| format::parse_time(&seal.period_end))
        .collect();
    let (from, to) = if !starts.is_empty() && !ends.is_empty() {
        (
            starts.into_iter().min().unwrap_or(now),
            ends.into_iter().max().unwrap_or(now),
        )
    } else {
        (now - chrono::Duration::hours(24), now)
    };
    (
        from.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        to.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    )
}

pub(super) fn seal_success_text(created: i64) -> String {
    i18n::t_fmt(
        "integrity_view.seal_success",
        &[("count", &format::format_count(created))],
    )
}

pub(super) fn verify_valid_text(checked: i64) -> String {
    i18n::t_fmt(
        "integrity_view.verify_valid",
        &[("count", &format::format_count(checked))],
    )
}

pub(super) fn verify_mismatch_text(count: usize) -> String {
    i18n::t_fmt(
        "integrity_view.verify_mismatch",
        &[("count", &count.to_string())],
    )
}

pub(super) fn mismatch_reason_label(reason: &str) -> &str {
    match reason.trim() {
        "event_count_mismatch" => i18n::t("integrity_view.mismatch_event_count"),
        "hash_mismatch" => i18n::t("integrity_view.mismatch_hash"),
        "prev_hash_mismatch" => i18n::t("integrity_view.mismatch_prev_hash"),
        "" => i18n::t("integrity_view.mismatch_unknown"),
        other => other,
    }
}

pub(super) fn mismatch_line(mismatch: &api::IntegrityMismatch) -> String {
    format!(
        "{} – {} · {}",
        format::format_exact(&mismatch.period_start),
        format::format_exact(&mismatch.period_end),
        mismatch_reason_label(&mismatch.reason)
    )
}

pub(super) fn seal_button_state(can_mutate: bool, busy: bool) -> (bool, &'static str) {
    if busy {
        (false, i18n::t("integrity_view.sealing"))
    } else {
        (can_mutate, i18n::t("integrity_view.seal_now"))
    }
}

pub(super) fn seal_admin_hint(can_mutate: bool) -> Option<&'static str> {
    (!can_mutate).then_some(auth::viewer_hint())
}

pub(super) fn reconciliation_state(difference: i64) -> &'static str {
    match difference {
        0 => i18n::t("integrity_view.reconciliation_ok"),
        value if value < 0 => i18n::t("integrity_view.reconciliation_missing"),
        _ => i18n::t("integrity_view.reconciliation_surplus"),
    }
}

pub(super) fn reconciliation_difference_text(difference: i64) -> String {
    if difference > 0 {
        format!("+{}", format::format_count(difference))
    } else {
        format::format_count(difference)
    }
}

pub(super) fn reconciliation_summary_text(reconciliation: &api::IntegrityReconciliation) -> String {
    let state = if reconciliation.summary.ok {
        i18n::t("integrity_view.summary_ok")
    } else {
        i18n::t("integrity_view.summary_differences")
    };
    i18n::t_fmt(
        "integrity_view.summary_line",
        &[
            (
                "files",
                &format::format_count(reconciliation.summary.files),
            ),
            (
                "delivered",
                &format::format_count(reconciliation.summary.delivered),
            ),
            (
                "stored",
                &format::format_count(reconciliation.summary.stored),
            ),
            ("state", state),
        ],
    )
}

pub(super) fn reconciliation_started_text(started_at: Option<&str>) -> Option<String> {
    started_at.map(|started| {
        i18n::t_fmt(
            "integrity_view.started",
            &[("time", &format::format_exact(started))],
        )
    })
}

fn seal_error_text(message: &str) -> String {
    i18n::t_fmt("integrity_view.seal_error", &[("message", message)])
}

fn verify_error_text(message: &str) -> String {
    i18n::t_fmt("integrity_view.verify_error", &[("message", message)])
}

pub(super) fn export_button_label(busy: bool) -> &'static str {
    if busy {
        i18n::t("integrity_view.exporting")
    } else {
        i18n::t("integrity_view.export_json")
    }
}

pub(super) fn export_saved_text(name: &str) -> String {
    i18n::t_fmt("integrity_view.exported", &[("name", name)])
}

pub(super) fn export_error_text(message: &str) -> String {
    i18n::t_fmt("integrity_view.export_error", &[("message", message)])
}

#[derive(Default)]
pub(super) struct IntegrityState {
    pub(super) instance: Option<String>,
    pub(super) seals: Option<Vec<api::IntegritySeal>>,
    pub(super) reconciliation: Option<api::IntegrityReconciliation>,
    pub(super) loading: bool,
    pub(super) seals_error: Option<String>,
    pub(super) reconciliation_error: Option<String>,
    pub(super) generation: u64,
    pub(super) seal_busy: bool,
    pub(super) seal_notice: Option<String>,
    pub(super) seal_error: Option<String>,
    pub(super) seal_generation: u64,
    pub(super) verify_busy: bool,
    pub(super) verify_result: Option<api::IntegrityVerifyResult>,
    pub(super) verify_error: Option<String>,
    pub(super) verify_seq: u64,
    pub(super) export_busy: bool,
    pub(super) export_notice: Option<String>,
    pub(super) export_error: Option<String>,
    pub(super) export_seq: u64,
    recon_scroll: ScrollHandle,
}

impl IntegrityState {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn status_line(&self) -> String {
        i18n::t_fmt(
            "integrity_view.status_line",
            &[
                ("instance", self.instance.as_deref().unwrap_or("—")),
                ("seals", &self.seals.as_ref().map_or(0, Vec::len).to_string()),
            ],
        )
    }

    pub(super) fn clear_for_instance_change(&mut self) {
        self.seals = None;
        self.reconciliation = None;
        self.seals_error = None;
        self.reconciliation_error = None;
        self.loading = false;
        self.verify_result = None;
        self.verify_error = None;
        self.verify_busy = false;
        self.verify_seq = self.verify_seq.wrapping_add(1);
        self.seal_notice = None;
        self.seal_error = None;
        self.seal_busy = false;
        self.seal_generation = self.seal_generation.wrapping_add(1);
        self.export_notice = None;
        self.export_error = None;
        self.export_busy = false;
        self.export_seq = self.export_seq.wrapping_add(1);
        self.generation = self.generation.wrapping_add(1);
    }

    pub(super) fn apply_seal_success(&mut self, created: i64) {
        self.seal_busy = false;
        self.seal_error = None;
        self.seal_notice = Some(seal_success_text(created));
    }

    pub(super) fn apply_seal_error(&mut self, message: &str) {
        self.seal_busy = false;
        self.seal_notice = None;
        self.seal_error = Some(seal_error_text(message));
    }

    pub(super) fn apply_verify_result(&mut self, result: api::IntegrityVerifyResult) {
        self.verify_busy = false;
        self.verify_error = None;
        self.verify_result = Some(result);
    }

    pub(super) fn apply_verify_error(&mut self, message: &str) {
        self.verify_busy = false;
        self.verify_result = None;
        self.verify_error = Some(verify_error_text(message));
    }

    pub(super) fn apply_export_saved(&mut self, name: &str) {
        self.export_busy = false;
        self.export_error = None;
        self.export_notice = Some(export_saved_text(name));
    }

    pub(super) fn apply_export_error(&mut self, message: &str) {
        self.export_busy = false;
        self.export_notice = None;
        self.export_error = Some(export_error_text(message));
    }
}

impl ControlPlane {
    pub(super) fn open_integrity(&mut self, instance_id: Option<String>, cx: &mut Context<Self>) {
        let requested = instance_id
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        if let Some(requested) = requested {
            if self.integrity.instance.as_deref() != Some(requested.as_str()) {
                self.integrity.instance = Some(requested);
                self.integrity.clear_for_instance_change();
            }
        }
        self.selected[View::Integridad.index()] = 0;
        self.scroll[View::Integridad.index()].scroll_to_item(0);
        if self.view != View::Integridad {
            self.set_view(View::Integridad, cx);
        } else {
            self.refresh_integrity(cx);
        }
    }

    pub(super) fn refresh_integrity(&mut self, cx: &mut Context<Self>) {
        self.refresh_dashboard(cx);
        if self.startup_error.is_some() {
            self.integrity.loading = false;
            cx.notify();
            return;
        }
        let known = known_instance_ids(self.snapshot.as_ref());
        let resolved = resolve_instance(self.integrity.instance.as_deref(), &known);
        if self.integrity.instance != resolved {
            self.integrity.instance = resolved;
            self.integrity.clear_for_instance_change();
        }
        self.integrity.generation = self.integrity.generation.wrapping_add(1);
        let generation = self.integrity.generation;
        let Some(instance) = self.integrity.instance.clone() else {
            self.integrity.loading = false;
            self.integrity.seals = None;
            self.integrity.reconciliation = None;
            self.integrity.seals_error = None;
            self.integrity.reconciliation_error = None;
            cx.notify();
            return;
        };
        let Some(token) = self.token.clone() else {
            self.integrity.loading = false;
            self.integrity.seals_error = Some(api::unauthorized_message().to_string());
            cx.notify();
            return;
        };
        self.integrity.loading = true;
        self.integrity.seals_error = None;
        self.integrity.reconciliation_error = None;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let instance_id = instance.clone();
            let base = api_base.clone();
            let tok = token.clone();
            let tls_copy = tls.clone();
            let (seals, reconciliation) = executor
                .spawn(async move {
                    let seals =
                        api::fetch_integrity_seals(&base, &tok, &tls_copy, &instance_id);
                    let reconciliation = api::fetch_integrity_reconciliation(
                        &base,
                        &tok,
                        &tls_copy,
                        &instance_id,
                    );
                    (seals, reconciliation)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.integrity.generation != generation {
                    return;
                }
                this.integrity.loading = false;
                let unauthorized =
                    matches!(&seals, Err(message) if message == api::unauthorized_message())
                        || matches!(&reconciliation, Err(message) if message == api::unauthorized_message());
                if unauthorized {
                    this.on_unauthorized();
                    return;
                }
                match seals {
                    Ok(rows) => {
                        this.integrity.seals = Some(rows);
                        this.integrity.seals_error = None;
                    }
                    Err(message) => {
                        this.integrity.seals_error = Some(i18n::t_fmt(
                            "integrity_view.seals_load_failed",
                            &[("message", &message)],
                        ));
                    }
                }
                match reconciliation {
                    Ok(data) => {
                        this.integrity.reconciliation = Some(data);
                        this.integrity.reconciliation_error = None;
                    }
                    Err(message) => {
                        this.integrity.reconciliation_error = Some(i18n::t_fmt(
                            "integrity_view.reconciliation_load_failed",
                            &[("message", &message)],
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn set_integrity_instance(
        &mut self,
        instance: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let next = instance
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        if self.integrity.instance == next {
            cx.notify();
            return;
        }
        self.integrity.instance = next;
        self.integrity.clear_for_instance_change();
        self.selected[View::Integridad.index()] = 0;
        self.scroll[View::Integridad.index()].scroll_to_item(0);
        self.refresh_integrity(cx);
    }

    pub(super) fn seal_integrity(&mut self, cx: &mut Context<Self>) {
        if self.deny_viewer(cx) || self.integrity.seal_busy {
            return;
        }
        let Some(instance) = self.integrity.instance.clone() else {
            return;
        };
        let Some(token) = self.token.clone() else {
            self.integrity.apply_seal_error(api::unauthorized_message());
            cx.notify();
            return;
        };
        self.integrity.seal_busy = true;
        self.integrity.seal_error = None;
        self.integrity.seal_notice = None;
        self.integrity.seal_generation = self.integrity.seal_generation.wrapping_add(1);
        let generation = self.integrity.seal_generation;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let target = instance.clone();
            let result = executor
                .spawn(async move { api::seal_integrity_now(&api_base, &token, &tls, &target) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.integrity.seal_generation != generation {
                    return;
                }
                let same_instance = this.integrity.instance.as_deref() == Some(instance.as_str());
                match result {
                    Ok(created) => {
                        if same_instance {
                            this.integrity.apply_seal_success(created.created);
                            this.refresh_integrity(cx);
                        } else {
                            this.integrity.seal_busy = false;
                            this.refresh_dashboard(cx);
                        }
                    }
                    Err(message) if message == api::unauthorized_message() => {
                        this.integrity.seal_busy = false;
                        this.on_unauthorized();
                    }
                    Err(message) => {
                        if same_instance {
                            this.integrity.apply_seal_error(&message);
                        } else {
                            this.integrity.seal_busy = false;
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn verify_integrity(&mut self, cx: &mut Context<Self>) {
        if self.integrity.verify_busy {
            return;
        }
        let Some(instance) = self.integrity.instance.clone() else {
            return;
        };
        let Some(token) = self.token.clone() else {
            self.integrity.apply_verify_error(api::unauthorized_message());
            cx.notify();
            return;
        };
        let seals = self.integrity.seals.clone().unwrap_or_default();
        let (from, to) = verify_range(&seals, Utc::now());
        self.integrity.verify_busy = true;
        self.integrity.verify_error = None;
        self.integrity.verify_result = None;
        self.integrity.verify_seq = self.integrity.verify_seq.wrapping_add(1);
        let seq = self.integrity.verify_seq;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let target = instance.clone();
            let result = executor
                .spawn(async move {
                    api::fetch_integrity_verify(
                        &api_base,
                        &token,
                        &tls,
                        &target,
                        Some(&from),
                        Some(&to),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.integrity.verify_seq != seq {
                    return;
                }
                if this.integrity.instance.as_deref() != Some(instance.as_str()) {
                    this.integrity.verify_busy = false;
                    return;
                }
                match result {
                    Ok(value) => this.integrity.apply_verify_result(value),
                    Err(message) if message == api::unauthorized_message() => {
                        this.integrity.verify_busy = false;
                        this.on_unauthorized();
                    }
                    Err(message) => this.integrity.apply_verify_error(&message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn export_integrity(&mut self, cx: &mut Context<Self>) {
        if self.integrity.export_busy {
            return;
        }
        let Some(instance) = self.integrity.instance.clone() else {
            return;
        };
        let Some(token) = self.token.clone() else {
            self.integrity.apply_export_error(api::unauthorized_message());
            cx.notify();
            return;
        };
        self.integrity.export_busy = true;
        self.integrity.export_error = None;
        self.integrity.export_notice = None;
        self.integrity.export_seq = self.integrity.export_seq.wrapping_add(1);
        let seq = self.integrity.export_seq;
        cx.notify();
        let api_base = self.api_base.clone();
        let tls = self.tls.clone();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let target = instance.clone();
            let result = executor
                .spawn(async move {
                    api::fetch_integrity_seals_export(&api_base, &token, &tls, &target)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.integrity.export_seq != seq {
                    return;
                }
                if this.integrity.instance.as_deref() != Some(instance.as_str()) {
                    this.integrity.export_busy = false;
                    cx.notify();
                    return;
                }
                match result {
                    Ok(export) => {
                        if this.save_dialog_open {
                            this.integrity.apply_export_error(i18n::t(
                                "app.save_dialog.already_open",
                            ));
                        } else {
                            this.open_save_chooser(
                                export.filename,
                                PendingSave::IntegritySeals {
                                    bytes: export.bytes,
                                    seq,
                                },
                                cx,
                            );
                        }
                    }
                    Err(message) if message == api::unauthorized_message() => {
                        this.integrity.export_busy = false;
                        this.on_unauthorized();
                    }
                    Err(message) => this.integrity.apply_export_error(&message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn start_integrity_seals_save(
        &mut self,
        bytes: Vec<u8>,
        seq: u64,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = executor
                .spawn(async move { api::save_to_path(&path, &bytes) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.integrity.export_seq != seq {
                    return;
                }
                match result {
                    Ok(saved) => {
                        let name = saved
                            .file_name()
                            .and_then(|name| name.to_str())
                            .map(str::to_string)
                            .unwrap_or_else(|| saved.display().to_string());
                        this.integrity.apply_export_saved(&name);
                    }
                    Err(message) => this.integrity.apply_export_error(&message),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn integrity_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let pressed = event.keystroke.key.as_str();
        let (primary, alt) = key_modifiers(&event.keystroke);
        if primary || alt {
            return false;
        }
        match pressed {
            "i" if !event.is_held => {
                self.toggle_picker(Picker::IntegrityInstance, cx);
                true
            }
            "s" if !event.is_held => {
                self.seal_integrity(cx);
                true
            }
            "e" if !event.is_held => {
                self.export_integrity(cx);
                true
            }
            "v" if !event.is_held => {
                self.verify_integrity(cx);
                true
            }
            "r" => {
                self.refresh_integrity(cx);
                true
            }
            _ => false,
        }
    }

    pub(super) fn render_integrity(&self, _now: DateTime<Utc>, cx: &mut Context<Self>) -> Div {
        let instance = self.integrity.instance.clone();
        let subtitle = match &instance {
            Some(id) => i18n::t_fmt(
                "integrity_view.subtitle_instance",
                &[("id", id), ("zone", &format::zone_label())],
            ),
            None => i18n::t("integrity_view.subtitle_none").to_string(),
        };
        let header = view_header_fitted(
            i18n::t("integrity_view.title"),
            subtitle,
            i18n::t("integrity_view.hint"),
        );
        let can_mutate = self.can_mutate();
        let (seal_enabled, seal_label) = seal_button_state(can_mutate, self.integrity.seal_busy);
        let mut actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .pb(px(6.0))
            .child(
                self.render_filter_control(
                    "integrity-instance",
                    i18n::t("integrity_view.filter_instance"),
                    instance
                        .clone()
                        .unwrap_or_else(|| i18n::t("integrity_view.no_instances").to_string()),
                    Picker::IntegrityInstance,
                    instance.is_some(),
                    cx,
                ),
            )
            .child(
                gated_button(
                    can_mutate && seal_enabled,
                    "integrity-seal",
                    seal_label,
                    theme().accent,
                )
                .on_click(cx.listener(|this, _, _, cx| this.seal_integrity(cx))),
            )
            .child(
                action_button(
                    "integrity-export",
                    export_button_label(self.integrity.export_busy),
                    if self.integrity.export_busy {
                        theme().muted
                    } else {
                        theme().text
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| this.export_integrity(cx))),
            )
            .child(
                action_button(
                    "integrity-verify",
                    if self.integrity.verify_busy {
                        i18n::t("integrity_view.verifying")
                    } else {
                        i18n::t("integrity_view.verify")
                    },
                    if self.integrity.verify_busy {
                        theme().muted
                    } else {
                        theme().text
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| this.verify_integrity(cx))),
            )
            .child(
                action_button(
                    "integrity-refresh",
                    if self.integrity.loading {
                        i18n::t("integrity_view.refresh_loading")
                    } else {
                        i18n::t("integrity_view.refresh")
                    },
                    theme().text,
                )
                .on_click(cx.listener(|this, _, _, cx| this.refresh_integrity(cx))),
            );
        if let Some(hint) = seal_admin_hint(can_mutate) {
            actions = actions.child(
                div()
                    .text_size(px(10.5))
                    .text_color(rgb(theme().muted))
                    .child(hint),
            );
        }
        let mut root = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(header)
            .child(actions);
        let Some(instance) = instance else {
            return root.child(empty_state(
                empty_instances_title(),
                empty_instances_detail(),
            ));
        };
        let missing = missing_hours_for_instance(self.dashboard.as_ref(), &instance);
        root = root.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(12.0))
                .pb(px(6.0))
                .text_size(px(11.0))
                .text_color(rgb(theme().muted))
                .child(seals_summary(self.integrity.seals.as_deref()))
                .child(i18n::t_fmt(
                    "integrity_view.missing_hours",
                    &[("count", &format::format_count(missing))],
                )),
        );
        if let Some(notice) = &self.integrity.seal_notice {
            root = root.child(
                div()
                    .pb(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().success))
                    .child(notice.clone()),
            );
        }
        if let Some(error) = &self.integrity.seal_error {
            root = root.child(
                div()
                    .pb(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .child(error.clone()),
            );
        }
        if let Some(notice) = &self.integrity.export_notice {
            root = root.child(
                div()
                    .pb(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().success))
                    .child(notice.clone()),
            );
        }
        if let Some(error) = &self.integrity.export_error {
            root = root.child(
                div()
                    .pb(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .child(error.clone()),
            );
        }
        if let Some(error) = &self.integrity.verify_error {
            root = root.child(
                div()
                    .pb(px(4.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .child(error.clone()),
            );
        }
        if let Some(result) = &self.integrity.verify_result {
            root = root.child(self.render_integrity_verify(result));
        }
        root = root.child(self.render_integrity_seals(cx));
        root = root.child(self.render_integrity_reconciliation(cx));
        root
    }

    fn render_integrity_verify(&self, result: &api::IntegrityVerifyResult) -> Div {
        let mut block = div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .mb(px(6.0))
            .p(px(8.0))
            .rounded_sm()
            .border_1()
            .border_color(rgb(if result.valid {
                theme().success
            } else {
                theme().danger
            }))
            .bg(rgb(theme().bg2));
        if result.valid {
            block = block.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme().success))
                    .child(verify_valid_text(result.checked)),
            );
        } else {
            block = block.child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme().danger))
                    .child(verify_mismatch_text(result.mismatches.len())),
            );
            for mismatch in &result.mismatches {
                block = block.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme().text))
                        .child(mismatch_line(mismatch)),
                );
            }
        }
        block
    }

    fn render_integrity_seals(&self, cx: &mut Context<Self>) -> Div {
        let head = table_head(&[
            (i18n::t("integrity_view.head_period"), None),
            (i18n::t("integrity_view.head_events"), Some(76.0)),
            ("HASH", Some(160.0)),
        ]);
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some(error) = &self.integrity.seals_error {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .p(px(8.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .child(error.clone())
                    .child(
                        action_button(
                            "integrity-retry-seals",
                            i18n::t("integrity_view.retry"),
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_integrity(cx))),
                    )
                    .into_any_element(),
            );
        } else if let Some(seals) = &self.integrity.seals {
            if seals.is_empty() {
                rows.push(
                    div()
                        .p(px(10.0))
                        .text_size(px(11.0))
                        .text_color(rgb(theme().muted))
                        .child(empty_seals())
                        .into_any_element(),
                );
            } else {
                let selected = self.selected_index();
                for (index, seal) in seals.iter().enumerate() {
                    let is_selected = index == selected;
                    let period = format!(
                        "{} – {}",
                        format::format_exact(&seal.period_start),
                        format::format_exact(&seal.period_end)
                    );
                    rows.push(
                        selectable_row(format!("integrity-seal-{}-{index}", seal.id), is_selected)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_row(View::Integridad, index, cx)
                            }))
                            .child(row_bar(is_selected))
                            .child(row_gutter(is_selected))
                            .child(cell_text(&period, theme().text, None, false, 11.0))
                            .child(cell_text(
                                &format::format_count(seal.event_count),
                                theme().muted,
                                Some(76.0),
                                false,
                                11.0,
                            ))
                            .child(cell_text(
                                &short_hash(&seal.hash),
                                theme().muted,
                                Some(160.0),
                                false,
                                11.0,
                            ))
                            .into_any_element(),
                    );
                }
            }
        } else if self.integrity.loading {
            rows.push(
                div()
                    .p(px(10.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().muted))
                    .child(i18n::t("integrity_view.loading_seals"))
                    .into_any_element(),
            );
        } else {
            rows.push(
                div()
                    .p(px(10.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().muted))
                    .child(empty_seals())
                    .into_any_element(),
            );
        }
        let scroll = div()
            .id("integrity-seal-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll[View::Integridad.index()])
            .children(rows);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(
                div()
                    .pt(px(4.0))
                    .pb(px(3.0))
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme().faint))
                    .child(i18n::t_fmt(
                        "integrity_view.seals_title",
                        &[("zone", &format::zone_label())],
                    )),
            )
            .child(head)
            .child(scroll)
    }

    fn render_integrity_reconciliation(&self, cx: &mut Context<Self>) -> Div {
        let mut section = div()
            .flex()
            .flex_col()
            .flex_none()
            .max_h(px(220.0))
            .min_h_0()
            .pt(px(6.0))
            .border_t_1()
            .border_color(rgb(theme().line))
            .child(
                div()
                    .pb(px(3.0))
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme().faint))
                    .child(i18n::t("integrity_view.reconciliation_title")),
            );
        if let Some(error) = &self.integrity.reconciliation_error {
            return section.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().danger))
                    .child(error.clone())
                    .child(
                        action_button(
                            "integrity-retry-recon",
                            i18n::t("integrity_view.retry"),
                            theme().text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_integrity(cx))),
                    ),
            );
        }
        let Some(reconciliation) = &self.integrity.reconciliation else {
            let text = if self.integrity.loading {
                i18n::t("integrity_view.loading_reconciliation")
            } else {
                empty_reconciliation()
            };
            return section.child(
                div()
                    .p(px(6.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().muted))
                    .child(text),
            );
        };
        section = section.child(
            div()
                .pb(px(3.0))
                .text_size(px(11.0))
                .text_color(rgb(theme().muted))
                .child(reconciliation_summary_text(reconciliation)),
        );
        if let Some(started) = reconciliation_started_text(reconciliation.started_at.as_deref()) {
            section = section.child(
                div()
                    .pb(px(3.0))
                    .text_size(px(10.5))
                    .text_color(rgb(theme().faint))
                    .child(started),
            );
        }
        if reconciliation.rows.is_empty() {
            return section.child(
                div()
                    .p(px(6.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().muted))
                    .child(empty_reconciliation()),
            );
        }
        let head = table_head(&[
            (i18n::t("integrity_view.head_file"), None),
            (i18n::t("integrity_view.head_delivered"), Some(84.0)),
            (i18n::t("integrity_view.head_stored"), Some(84.0)),
            (i18n::t("integrity_view.head_difference"), Some(84.0)),
            (i18n::t("integrity_view.head_status"), Some(70.0)),
        ]);
        let mut rows: Vec<AnyElement> = Vec::new();
        for row in &reconciliation.rows {
            let state = reconciliation_state(row.difference);
            let color = if row.difference == 0 {
                theme().success
            } else if row.difference < 0 {
                theme().danger
            } else {
                theme().warn
            };
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .h(px(26.0))
                    .border_b_1()
                    .border_color(rgb(theme().line))
                    .child(cell_text(&row.file_name, theme().text, None, false, 11.0))
                    .child(cell_text(
                        &format::format_count(row.delivered),
                        theme().muted,
                        Some(84.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &format::format_count(row.stored),
                        theme().muted,
                        Some(84.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(
                        &reconciliation_difference_text(row.difference),
                        theme().muted,
                        Some(84.0),
                        false,
                        11.0,
                    ))
                    .child(cell_text(state, color, Some(70.0), true, 11.0))
                    .into_any_element(),
            );
        }
        let scroll = div()
            .id("integrity-recon-scroll")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.integrity.recon_scroll)
            .children(rows);
        section.child(head).child(scroll)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        let instances: Vec<Instance> = serde_json::from_value(serde_json::json!([
            {"id":"sql-01","name":"SQL 01","engine":"sqlserver","host":"h1","port":1433,
             "environment":"prod","event_count":4,"last_event_at":null,"agent_last_seen_at":null},
            {"id":"sql-02","name":"sql-02","engine":"sqlserver","host":"h2","port":1433,
             "environment":"prod","event_count":1,"last_event_at":null,"agent_last_seen_at":null}
        ]))
        .unwrap();
        let agents: Vec<Agent> = serde_json::from_value(serde_json::json!([
            {"id":"a1","instance_id":"sql-02","version":"1","status":"ok","online":true,"last_seen_at":null},
            {"id":"a2","instance_id":"sql-03","version":"1","status":"ok","online":true,"last_seen_at":null}
        ]))
        .unwrap();
        Snapshot {
            overview: api::Overview::default(),
            events: api::AuditEventsResponse::default(),
            instances,
            databases: Vec::new(),
            agents,
            alarms: api::Alarms::default(),
        }
    }

    fn seal(id: i64, start: &str, end: &str, hash: &str) -> api::IntegritySeal {
        api::IntegritySeal {
            id,
            instance_id: "sql-01".into(),
            period_start: start.into(),
            period_end: end.into(),
            event_count: 2,
            prev_hash: "p".into(),
            hash: hash.into(),
            created_at: end.into(),
        }
    }

    #[test]
    fn empty_instances_and_seals_have_explicit_empty_states() {
        assert!(known_instance_ids(None).is_empty());
        assert_eq!(resolve_instance(None, &[]), None);
        assert_eq!(seals_summary(Some(&[])), "Sellos: 0 · último sello: —");
        assert_eq!(empty_instances_title(), "Sin instancias registradas");
        assert!(empty_instances_detail().contains("instancia"));
        assert_eq!(empty_seals(), "Sin sellos aún.");
        assert_eq!(empty_reconciliation(), "Sin reconciliación aún.");
    }

    #[test]
    fn known_instances_merge_instances_and_agents_and_keep_current() {
        let snap = snapshot();
        assert_eq!(
            known_instance_ids(Some(&snap)),
            vec!["sql-01", "sql-02", "sql-03"]
        );
        assert!(known_instance_ids(None).is_empty());
        let missing = "missing".to_string();
        let options = integrity_instance_options(Some(&missing), Some(&snap));
        let labels: Vec<&str> = options.iter().map(|option| option.label.as_str()).collect();
        assert_eq!(
            labels,
            vec!["SQL 01 (sql-01)", "sql-02", "sql-03", "missing"]
        );
        assert_eq!(
            options[0].value,
            PickerValue::IntegrityInstance(Some("sql-01".into()))
        );
        let options = integrity_instance_options(None, Some(&snap));
        assert_eq!(options.len(), 3);
        let options = integrity_instance_options(None, None);
        assert!(options.is_empty());
    }

    #[test]
    fn instance_selection_prefers_the_requested_known_instance_or_the_first() {
        let known = vec!["sql-01".to_string(), "sql-02".to_string()];
        assert_eq!(resolve_instance(None, &known).as_deref(), Some("sql-01"));
        assert_eq!(
            resolve_instance(Some("sql-02"), &known).as_deref(),
            Some("sql-02")
        );
        assert_eq!(
            resolve_instance(Some("sql-09"), &known).as_deref(),
            Some("sql-01")
        );
        assert_eq!(
            resolve_instance(Some("sql-09"), &[]).as_deref(),
            Some("sql-09")
        );
        assert_eq!(resolve_instance(None, &[]), None);
        assert_eq!(
            resolve_instance(Some("   "), &known).as_deref(),
            Some("sql-01")
        );
    }

    #[test]
    fn missing_hours_come_from_the_instance_attention_block() {
        let dashboard: Dashboard = serde_json::from_str(
            r#"{"attention":{"integrity":{"missing_hours":9,"instances":[
                {"instance_id":"sql-01","name":"SQL 01","missing_hours":3,"valid":false},
                {"instance_id":"sql-02","name":"SQL 02","missing_hours":0,"valid":true}
            ]}}}"#,
        )
        .unwrap();
        assert_eq!(missing_hours_for_instance(Some(&dashboard), "sql-01"), 3);
        assert_eq!(missing_hours_for_instance(Some(&dashboard), "sql-02"), 0);
        assert_eq!(missing_hours_for_instance(Some(&dashboard), "sql-03"), 0);
        assert_eq!(missing_hours_for_instance(None, "sql-01"), 0);
        let old: Dashboard = serde_json::from_str("{}").unwrap();
        assert_eq!(missing_hours_for_instance(Some(&old), "sql-01"), 0);
    }

    #[test]
    fn hash_and_seals_summary_match_the_web_panel() {
        assert_eq!(short_hash("1234567890abcdef"), "1234567890abcdef");
        assert_eq!(short_hash("1234567890abcdefX"), "12345678…0abcdefX");
        assert_eq!(short_hash(""), "");
        let rows = vec![
            seal(1, "2026-03-05T10:00:00Z", "2026-03-05T11:00:00Z", "a"),
            seal(2, "2026-03-05T11:00:00Z", "2026-03-05T12:00:00Z", "b"),
        ];
        format::set_zone(None);
        assert_eq!(
            seals_summary(Some(&rows)),
            "Sellos: 2 · último sello: 2026-03-05 12:00:00 UTC"
        );
        assert_eq!(seals_summary(Some(&[])), "Sellos: 0 · último sello: —");
        assert_eq!(seals_summary(None), "Sellos: —");
    }

    #[test]
    fn verify_range_uses_the_seal_bounds_or_the_last_24_hours() {
        let now = format::parse_time("2026-03-05T12:00:00Z").unwrap();
        let rows = vec![
            seal(1, "2026-03-05T10:00:00Z", "2026-03-05T11:00:00Z", "a"),
            seal(2, "2026-03-05T11:00:00Z", "2026-03-05T12:00:00Z", "b"),
        ];
        assert_eq!(
            verify_range(&rows, now),
            (
                "2026-03-05T10:00:00Z".to_string(),
                "2026-03-05T12:00:00Z".to_string()
            )
        );
        assert_eq!(
            verify_range(&[], now),
            (
                "2026-03-04T12:00:00Z".to_string(),
                "2026-03-05T12:00:00Z".to_string()
            )
        );
        let invalid = [api::IntegritySeal {
            period_start: "bogus".into(),
            period_end: "2026-03-05T12:00:00Z".into(),
            ..api::IntegritySeal::default()
        }];
        assert_eq!(
            verify_range(&invalid, now),
            (
                "2026-03-04T12:00:00Z".to_string(),
                "2026-03-05T12:00:00Z".to_string()
            )
        );
    }

    #[test]
    fn verification_labels_cover_valid_and_every_mismatch_reason() {
        assert_eq!(
            verify_valid_text(4),
            "Válida: 4 periodos sellados verificados."
        );
        assert_eq!(
            verify_valid_text(0),
            "Válida: 0 periodos sellados verificados."
        );
        assert_eq!(seal_success_text(3), "Periodos sellados: 3.");
        assert_eq!(verify_mismatch_text(2), "Discrepancias encontradas: 2");
        assert_eq!(
            mismatch_reason_label("event_count_mismatch"),
            "cantidad de eventos distinta (eventos agregados o eliminados)"
        );
        assert_eq!(
            mismatch_reason_label("hash_mismatch"),
            "hash distinto (evento modificado)"
        );
        assert_eq!(
            mismatch_reason_label("prev_hash_mismatch"),
            "hash anterior distinto (cadena discontinua)"
        );
        assert_eq!(mismatch_reason_label("otro"), "otro");
        assert_eq!(mismatch_reason_label(""), "motivo desconocido");
        format::set_zone(None);
        let line = mismatch_line(&api::IntegrityMismatch {
            period_start: "2026-03-05T10:00:00Z".into(),
            period_end: "2026-03-05T11:00:00Z".into(),
            reason: "hash_mismatch".into(),
        });
        assert_eq!(
            line,
            "2026-03-05 10:00:00 UTC – 2026-03-05 11:00:00 UTC · hash distinto (evento modificado)"
        );
    }

    #[test]
    fn seal_action_gates_viewers_with_the_admin_hint() {
        assert_eq!(seal_button_state(true, false), (true, "Sellar ahora"));
        assert_eq!(seal_button_state(false, false), (false, "Sellar ahora"));
        assert_eq!(seal_button_state(true, true), (false, "Sellando…"));
        assert_eq!(seal_admin_hint(true), None);
        assert_eq!(seal_admin_hint(false), Some(auth::viewer_hint()));
    }

    #[test]
    fn seals_export_copy_and_state_match_the_web_panel() {
        assert_eq!(export_button_label(false), "Exportar JSON");
        assert_eq!(export_button_label(true), "Exportando…");
        assert_eq!(
            export_saved_text("integrity-seals-sql-01.json"),
            "Sellos exportados: integrity-seals-sql-01.json"
        );
        assert_eq!(
            export_error_text("sin conexión"),
            "No se pudieron exportar los sellos: sin conexión"
        );
        let en = |key: &str| {
            i18n::tables::integrity_view::EN
                .iter()
                .find(|(entry_key, _)| *entry_key == key)
                .map(|(_, value)| *value)
                .unwrap_or("")
        };
        assert_eq!(en("integrity_view.export_json"), "Export JSON");
        assert_eq!(en("integrity_view.exporting"), "Exporting…");
        assert_eq!(en("integrity_view.exported"), "Seals exported: {name}");
        assert_eq!(en("integrity_view.export_error"), "Could not export seals: {message}");

        let mut state = IntegrityState::new();
        state.instance = Some("sql-01".into());
        state.export_busy = true;
        state.apply_export_saved("integrity-seals-sql-01.json");
        assert!(!state.export_busy);
        assert_eq!(state.export_error, None);
        assert_eq!(
            state.export_notice.as_deref(),
            Some("Sellos exportados: integrity-seals-sql-01.json")
        );

        state.export_busy = true;
        state.apply_export_error("sin conexión");
        assert!(!state.export_busy);
        assert_eq!(state.export_notice, None);
        assert_eq!(
            state.export_error.as_deref(),
            Some("No se pudieron exportar los sellos: sin conexión")
        );
    }

    #[test]
    fn seal_and_verify_results_update_the_view_state() {
        let mut state = IntegrityState::new();
        state.instance = Some("sql-01".into());
        assert!(state.seals.is_none());
        assert!(state.reconciliation.is_none());
        assert!(state.verify_result.is_none());

        state.seal_busy = true;
        state.apply_seal_success(2);
        assert!(!state.seal_busy);
        assert_eq!(state.seal_notice.as_deref(), Some("Periodos sellados: 2."));
        assert_eq!(state.seal_error, None);

        state.seal_busy = true;
        state.apply_seal_error("sin conexión");
        assert!(!state.seal_busy);
        assert_eq!(state.seal_notice, None);
        assert_eq!(
            state.seal_error.as_deref(),
            Some("No se pudo sellar: sin conexión")
        );

        state.verify_busy = true;
        state.apply_verify_result(api::IntegrityVerifyResult {
            valid: false,
            checked: 2,
            mismatches: vec![api::IntegrityMismatch {
                period_start: "2026-03-05T10:00:00Z".into(),
                period_end: "2026-03-05T11:00:00Z".into(),
                reason: "event_count_mismatch".into(),
            }],
        });
        assert!(!state.verify_busy);
        assert_eq!(state.verify_error, None);
        assert_eq!(state.verify_result.as_ref().unwrap().mismatches.len(), 1);

        state.verify_busy = true;
        state.apply_verify_error("boom");
        assert!(!state.verify_busy);
        assert_eq!(state.verify_result, None);
        assert_eq!(
            state.verify_error.as_deref(),
            Some("No se pudieron verificar los sellos: boom")
        );
    }

    #[test]
    fn switching_instance_clears_loaded_data_and_transient_messages() {
        let mut state = IntegrityState::new();
        state.instance = Some("sql-01".into());
        state.seals = Some(vec![]);
        state.reconciliation = Some(api::IntegrityReconciliation::default());
        state.verify_result = Some(api::IntegrityVerifyResult::default());
        state.verify_error = Some("x".into());
        state.seals_error = Some("x".into());
        state.reconciliation_error = Some("x".into());
        state.seal_notice = Some("x".into());
        state.seal_error = Some("x".into());
        state.seal_busy = true;
        state.export_notice = Some("x".into());
        state.export_error = Some("x".into());
        state.export_busy = true;
        state.verify_busy = true;
        state.clear_for_instance_change();
        assert_eq!(state.instance.as_deref(), Some("sql-01"));
        assert!(state.seals.is_none());
        assert!(state.reconciliation.is_none());
        assert!(state.verify_result.is_none());
        assert_eq!(state.verify_error, None);
        assert_eq!(state.seals_error, None);
        assert_eq!(state.reconciliation_error, None);
        assert_eq!(state.seal_notice, None);
        assert_eq!(state.seal_error, None);
        assert_eq!(state.export_notice, None);
        assert_eq!(state.export_error, None);
        assert!(!state.seal_busy);
        assert!(!state.export_busy);
        assert!(!state.verify_busy);
        assert_eq!(
            state.status_line(),
            "vista: integridad · instancia: sql-01 · sellos: 0"
        );
        assert_eq!(
            IntegrityState::new().status_line(),
            "vista: integridad · instancia: — · sellos: 0"
        );
    }

    #[test]
    fn reconciliation_texts_match_the_web_panel() {
        assert_eq!(reconciliation_state(0), "ok");
        assert_eq!(reconciliation_state(-2), "falta");
        assert_eq!(reconciliation_state(3), "sobra");
        assert_eq!(reconciliation_difference_text(0), "0");
        assert_eq!(reconciliation_difference_text(-2), "-2");
        assert_eq!(reconciliation_difference_text(3), "+3");
        let mut rec = api::IntegrityReconciliation {
            instance_id: "sql-01".into(),
            started_at: Some("2026-03-05T08:00:00Z".into()),
            rows: vec![api::IntegrityReconciliationRow {
                file_name: "a".into(),
                delivered: 10,
                stored: 8,
                difference: -2,
            }],
            summary: api::IntegrityReconciliationSummary {
                files: 2,
                delivered: 10,
                stored: 8,
                ok: false,
            },
        };
        assert_eq!(
            reconciliation_summary_text(&rec),
            "2 archivos · 10 entregadas · 8 guardadas · con diferencias"
        );
        format::set_zone(None);
        assert_eq!(
            reconciliation_started_text(rec.started_at.as_deref()),
            Some("Arranque del agente: 2026-03-05 08:00:00 UTC".to_string())
        );
        rec.summary.ok = true;
        assert_eq!(
            reconciliation_summary_text(&rec),
            "2 archivos · 10 entregadas · 8 guardadas · ok (sin diferencias)"
        );
        assert_eq!(reconciliation_started_text(None), None);
    }
}
