//! Glue between the console and the shared text input: which field owns the
//! keyboard, where each field's text lives, the key layer for caret movement,
//! selection and the clipboard, and the platform text path (`EntityInputHandler`)
//! that delivers typed characters, dead keys, AltGr and IME composition.

use std::ops::Range;
use std::rc::Rc;

use gpui::{Bounds, ClipboardItem, EntityInputHandler, Pixels, Point, UTF16Selection};

use super::*;
use crate::inputs::{KeyOutcome, MiniForm};
use crate::text_edit::{self, command_for_key, EditOpts, EditState, Editor};
use crate::text_input::{FieldId, FieldLayout, FieldView, TextField};

/// `(value, caret state, options)` of one text field.
type Slot<'a> = (&'a String, &'a EditState, EditOpts);
type SlotMut<'a> = (&'a mut String, &'a mut EditState, EditOpts);

fn mini_slot(form: &MiniForm, index: usize) -> Option<Slot<'_>> {
    let field = form.fields.get(index).filter(|field| !field.is_choice())?;
    Some((&field.value, &field.edit, field.opts))
}

fn mini_slot_mut(form: &mut MiniForm, index: usize) -> Option<SlotMut<'_>> {
    let field = form
        .fields
        .get_mut(index)
        .filter(|field| !field.is_choice())?;
    Some((&mut field.value, &mut field.edit, field.opts))
}

fn form_field_opts(field: &FormField) -> EditOpts {
    EditOpts {
        secret: matches!(field.kind, FieldKind::Text { secret: true, .. }),
        ..EditOpts::default()
    }
}

/// One `match` for the shared and the mutable lookup.
macro_rules! field_slot {
    ($this:ident, $id:expr, $as:ident, $get:ident, $mini:ident $(, $m:tt)?) => {
        match $id {
            FieldId::Palette => Some((
                &$($m)? $this.palette.query,
                &$($m)? $this.palette.query_edit,
                EditOpts::default(),
            )),
            FieldId::Search => Some((
                &$($m)? $this.search_draft,
                &$($m)? $this.search_edit,
                EditOpts::default(),
            )),
            FieldId::LogSearch => Some((
                &$($m)? $this.logs.search_draft,
                &$($m)? $this.logs.search_edit,
                EditOpts {
                    max_chars: Some(logs_view::MAX_SEARCH_CHARS),
                    ..EditOpts::default()
                },
            )),
            FieldId::Retention => Some((
                &$($m)? $this.retention_draft,
                &$($m)? $this.retention_edit,
                EditOpts {
                    digits_only: true,
                    ..EditOpts::default()
                },
            )),
            FieldId::ZoneSearch => Some((
                &$($m)? $this.zone.search,
                &$($m)? $this.zone.search_edit,
                EditOpts::default(),
            )),
            FieldId::Login(i) => $mini(&$($m)? $this.login.form, i),
            FieldId::Backup(i) if i == super::SERVER_URL_FIELD_INDEX => Some((
                &$($m)? $this.server.url_draft,
                &$($m)? $this.server.url_edit,
                EditOpts::default(),
            )),
            FieldId::Backup(i) if i == super::SERVER_CA_FIELD_INDEX => Some((
                &$($m)? $this.server.ca_draft,
                &$($m)? $this.server.ca_edit,
                EditOpts::default(),
            )),
            FieldId::Backup(i) if i == super::PORTAL_TLS_CERT_FIELD_INDEX => Some((
                &$($m)? $this.portal_tls.cert_path,
                &$($m)? $this.portal_tls.cert_edit,
                EditOpts::default(),
            )),
            FieldId::Backup(i) if i == super::PORTAL_TLS_KEY_FIELD_INDEX => Some((
                &$($m)? $this.portal_tls.key_path,
                &$($m)? $this.portal_tls.key_edit,
                EditOpts::default(),
            )),
            FieldId::Backup(i) => $this
                .backup_form
                .$as()
                .and_then(|backup| $mini(&$($m)? backup.form, i)),
            FieldId::Security(index) => match index {
                security_model::NAME_FIELD => Some((
                    &$($m)? $this.security.form.name,
                    &$($m)? $this.security.form.name_edit,
                    EditOpts {
                        max_chars: Some(security_model::MAX_NAME_RUNES),
                        ..EditOpts::default()
                    },
                )),
                security_model::EXPIRY_FIELD => Some((
                    &$($m)? $this.security.form.expiry_days,
                    &$($m)? $this.security.form.expiry_edit,
                    EditOpts {
                        digits_only: true,
                        ..EditOpts::default()
                    },
                )),
                security_model::MFA_CODE_FIELD => Some((
                    &$($m)? $this.security.mfa.code,
                    &$($m)? $this.security.mfa.code_edit,
                    EditOpts {
                        max_chars: Some(crate::auth::MFA_CODE_MAX_CHARS),
                        ..EditOpts::default()
                    },
                )),
                security_model::MFA_PASSWORD_FIELD => Some((
                    &$($m)? $this.security.mfa.password,
                    &$($m)? $this.security.mfa.password_edit,
                    EditOpts {
                        secret: true,
                        ..EditOpts::default()
                    },
                )),
                _ => None,
            },
            FieldId::Form(i) => $this
                .form
                .$as()
                .and_then(|form| form.fields.$get(i))
                .filter(|field| field.field_type() == FieldType::Text)
                .map(|field| {
                    let opts = form_field_opts(field);
                    (&$($m)? field.value, &$($m)? field.edit, opts)
                }),
            FieldId::Revoke(i) => $this
                .revoke_form
                .$as()
                .and_then(|form| $mini(&$($m)? form.form, i)),
            FieldId::Noise(i) => $this
                .noise
                .form
                .$as()
                .and_then(|rule| $mini(&$($m)? rule.draft.form, i)),
            FieldId::Script(i) => $this
                .scripts
                .$as()
                .and_then(|state| $mini(&$($m)? state.form, i)),
            FieldId::Smtp(i) => $mini(&$($m)? $this.smtp.form, i),
            FieldId::Channel(i) => $this
                .channels
                .form
                .$as()
                .and_then(|channel| $mini(&$($m)? channel.form, i)),
            FieldId::Ldap(i) => $mini(&$($m)? $this.ldap.form, i),
            FieldId::DatabaseSearch => Some((
                &$($m)? $this.tables.database_filter,
                &$($m)? $this.tables.database_filter_edit,
                EditOpts::default(),
            )),
            FieldId::TableSearch => Some((
                &$($m)? $this.tables.table_filter,
                &$($m)? $this.tables.table_filter_edit,
                EditOpts::default(),
            )),
            FieldId::FollowLabel => $this.tables.follow_form.$as().map(|form| {
                let opts = EditOpts {
                    max_chars: Some(crate::api::MAX_FOLLOWED_LABEL_RUNES),
                    ..EditOpts::default()
                };
                (&$($m)? form.label, &$($m)? form.label_edit, opts)
            }),
            FieldId::ProcedureSchema => Some((
                &$($m)? $this.tables.procedure_form.schema_name,
                &$($m)? $this.tables.procedure_form.schema_edit,
                EditOpts::default(),
            )),
            FieldId::ProcedureName => Some((
                &$($m)? $this.tables.procedure_form.procedure_name,
                &$($m)? $this.tables.procedure_form.name_edit,
                EditOpts::default(),
            )),
            FieldId::AuditLabel => Some((
                &$($m)? $this.label_draft,
                &$($m)? $this.label_edit,
                EditOpts::default(),
            )),
            FieldId::StatementSearch => Some((
                &$($m)? $this.statement_draft,
                &$($m)? $this.statement_edit,
                EditOpts::default(),
            )),
            FieldId::Archive(i) => $mini(&$($m)? $this.archive.form, i),
            FieldId::IncidentNote => $this.incident_panel.$as().map(|panel| {
                let opts = EditOpts {
                    max_chars: Some(crate::api::MAX_INCIDENT_NOTE_CHARS),
                    ..EditOpts::default()
                };
                (&$($m)? panel.note, &$($m)? panel.note_edit, opts)
            }),
            FieldId::Report(index) => match index {
                reports_view::FIELD_PRINCIPAL => Some((
                    &$($m)? $this.reports.principal_draft,
                    &$($m)? $this.reports.principal_draft_edit,
                    EditOpts::default(),
                )),
                reports_view::FIELD_FROM => Some((
                    &$($m)? $this.reports.custom_from,
                    &$($m)? $this.reports.custom_from_edit,
                    EditOpts::default(),
                )),
                reports_view::FIELD_TO => Some((
                    &$($m)? $this.reports.custom_to,
                    &$($m)? $this.reports.custom_to_edit,
                    EditOpts::default(),
                )),
                reports_view::FIELD_TIMEZONE => Some((
                    &$($m)? $this.reports.timezone_draft,
                    &$($m)? $this.reports.timezone_edit,
                    EditOpts::default(),
                )),
                reports_view::FIELD_DBA => Some((
                    &$($m)? $this.reports.dba_draft,
                    &$($m)? $this.reports.dba_edit,
                    EditOpts::default(),
                )),
                reports_view::FIELD_SUBJECT => Some((
                    &$($m)? $this.reports.subject_draft,
                    &$($m)? $this.reports.subject_edit,
                    EditOpts::default(),
                )),
                _ => None,
            },
            FieldId::Template(i) => $this
                .recommended
                .panel
                .$as()
                .and_then(|panel| $mini(&$($m)? panel.form.fields, i)),
            FieldId::ReportComment => $this.reports.decision_form.$as().map(|form| {
                let opts = EditOpts {
                    max_chars: Some(crate::api::MAX_REPORT_DECISION_COMMENT_CHARS),
                    ..EditOpts::default()
                };
                (&$($m)? form.comment, &$($m)? form.comment_edit, opts)
            }),
            FieldId::ReportSchedule(index) => $this
                .reports
                .schedules
                .form
                .$as()
                .and_then(|form| match index {
                    report_schedules_model::NAME_FIELD => Some((
                        &$($m)? form.name,
                        &$($m)? form.name_edit,
                        EditOpts {
                            max_chars: Some(crate::api::REPORT_SCHEDULE_NAME_MAX),
                            ..EditOpts::default()
                        },
                    )),
                    report_schedules_model::PRINCIPAL_FIELD => Some((
                        &$($m)? form.principal,
                        &$($m)? form.principal_edit,
                        EditOpts::default(),
                    )),
                    report_schedules_model::TIME_FIELD => Some((
                        &$($m)? form.time_of_day,
                        &$($m)? form.time_edit,
                        EditOpts::default(),
                    )),
                    _ => None,
                }),
            FieldId::BackupSchedule(index) => match index {
                backup_model::TIME_FIELD => Some((
                    &$($m)? $this.backup_schedule.form.time_of_day,
                    &$($m)? $this.backup_schedule.form.time_edit,
                    EditOpts::default(),
                )),
                backup_model::DESTINATION_FIELD => Some((
                    &$($m)? $this.backup_schedule.form.destination,
                    &$($m)? $this.backup_schedule.form.destination_edit,
                    EditOpts::default(),
                )),
                backup_model::RETENTION_FIELD => Some((
                    &$($m)? $this.backup_schedule.form.retention_count,
                    &$($m)? $this.backup_schedule.form.retention_edit,
                    EditOpts {
                        digits_only: true,
                        ..EditOpts::default()
                    },
                )),
                _ => None,
            },
            FieldId::TimelinePrincipal => Some((
                &$($m)? $this.timeline.principal,
                &$($m)? $this.timeline.principal_edit,
                EditOpts::default(),
            )),
            FieldId::TimelineHost => Some((
                &$($m)? $this.timeline.client_host,
                &$($m)? $this.timeline.host_edit,
                EditOpts::default(),
            )),
            FieldId::NoiseValueFilter => Some((
                &$($m)? $this.noise.filter,
                &$($m)? $this.noise.filter_edit,
                EditOpts::default(),
            )),
            FieldId::Maintenance(index) => $this.maintenance.form.$as().and_then(|form| {
                match index {
                    maintenance_model::STARTS_FIELD => Some((
                        &$($m)? form.starts_local,
                        &$($m)? form.starts_edit,
                        EditOpts::default(),
                    )),
                    maintenance_model::ENDS_FIELD => Some((
                        &$($m)? form.ends_local,
                        &$($m)? form.ends_edit,
                        EditOpts::default(),
                    )),
                    maintenance_model::NOTE_FIELD => Some((
                        &$($m)? form.note,
                        &$($m)? form.note_edit,
                        EditOpts {
                            multiline: true,
                            normalize_newlines: true,
                            ..EditOpts::default()
                        },
                    )),
                    _ => None,
                }
            }),
            FieldId::Evidence(index) => match index {
                evidence_model::FROM_FIELD => Some((
                    &$($m)? $this.evidence.from_local,
                    &$($m)? $this.evidence.from_edit,
                    EditOpts::default(),
                )),
                evidence_model::TO_FIELD => Some((
                    &$($m)? $this.evidence.to_local,
                    &$($m)? $this.evidence.to_edit,
                    EditOpts::default(),
                )),
                _ => None,
            },
        }
    };
}

fn audit_focus_field(
    search_focused: bool,
    label_focused: bool,
    statement_focused: bool,
) -> Option<FieldId> {
    if statement_focused {
        Some(FieldId::StatementSearch)
    } else if label_focused {
        Some(FieldId::AuditLabel)
    } else if search_focused {
        Some(FieldId::Search)
    } else {
        None
    }
}

/// Offset in the rendered text (bullets for a secret) of a value offset.
fn shown_offset(text: &str, secret: bool, offset: usize) -> usize {
    if secret {
        text_edit::mask_offset(text, offset)
    } else {
        offset
    }
}

fn value_offset(text: &str, secret: bool, shown: usize) -> usize {
    if secret {
        text_edit::unmask_offset(text, shown)
    } else {
        shown
    }
}

impl ControlPlane {
    /// The text field that owns the keyboard right now, mirroring the order in
    /// which [`Self::on_key_down`] hands keys to each part of the console.
    /// `None` when that part has no text field active (choices, busy forms,
    /// an open dropdown...).
    pub(super) fn focused_field(&self) -> Option<FieldId> {
        if self.palette.is_open() {
            return self.palette.input_focused().then_some(FieldId::Palette);
        }
        if self.dropdown.is_open() || self.notes_panel.is_some() {
            return None;
        }
        let editable = |form: &MiniForm| {
            form.fields
                .get(form.active)
                .is_some_and(|field| !field.is_choice())
                .then_some(form.active)
        };
        if self.needs_login() {
            return (!self.login.busy)
                .then(|| editable(&self.login.form))
                .flatten()
                .map(FieldId::Login);
        }
        if self.evidence.is_open() && self.evidence.focused {
            return Some(FieldId::Evidence(self.evidence.active));
        }
        if self.view == View::Logs && self.logs.search_focused {
            return Some(FieldId::LogSearch);
        }
        if self.view == View::Timeline {
            return self.timeline.focused_field();
        }
        if self.view == View::Noise && self.noise.form.is_none() && self.noise.filter_focused {
            return Some(FieldId::NoiseValueFilter);
        }
        if self.view == View::Settings {
            if let Some(backup) = &self.backup_form {
                return (!backup.locked)
                    .then(|| editable(&backup.form))
                    .flatten()
                    .map(FieldId::Backup);
            }
        }
        if let Some(form) = &self.revoke_form {
            return (!form.busy)
                .then(|| editable(&form.form))
                .flatten()
                .map(FieldId::Revoke);
        }
        if let Some(form) = &self.form {
            return (!form.submitting && form.field_type(form.active) == FieldType::Text)
                .then_some(FieldId::Form(form.active));
        }
        if let Some(panel) = self.activation_panel() {
            return (!panel.submitting && matches!(panel.focus, crate::alerts::Focus::Text(_)))
                .then_some(FieldId::Template(panel.form.fields.active));
        }
        if self.view == View::Databases {
            if let Some(form) = &self.tables.follow_form {
                return (!form.submitting && form.label_active()).then_some(FieldId::FollowLabel);
            }
            if self.tables.open_database.is_some() {
                if self.tables.procedure_form.focused && !self.tables.procedure_form.submitting {
                    return Some(match self.tables.procedure_form.active {
                        tables_view::ProcedureField::Schema => FieldId::ProcedureSchema,
                        tables_view::ProcedureField::Name => FieldId::ProcedureName,
                    });
                }
                if self.tables.table_search_focused {
                    return Some(FieldId::TableSearch);
                }
            } else if self.tables.database_search_focused {
                return Some(FieldId::DatabaseSearch);
            }
        }
        if self.search_focused || self.label_focused || self.statement_focused {
            return audit_focus_field(
                self.search_focused,
                self.label_focused,
                self.statement_focused,
            );
        }
        if let Some(field) = self.maintenance_focused_field() {
            return Some(field);
        }
        if self.view == View::Alarms
            && self
                .incident_panel
                .as_ref()
                .is_some_and(|panel| panel.note_editable())
        {
            return Some(FieldId::IncidentNote);
        }
        if self.view == View::Noise {
            if let Some(rule) = &self.noise.form {
                return (!rule.submitting)
                    .then(|| editable(&rule.draft.form))
                    .flatten()
                    .map(FieldId::Noise);
            }
        }
        if self.view == View::Instances && self.scripts_open() {
            let state = self.scripts.as_ref()?;
            return state
                .in_options
                .then(|| editable(&state.form))
                .flatten()
                .map(FieldId::Script);
        }
        if self.view == View::Settings && self.channels.focused && !self.unauthorized {
            let channel = self.channels.form.as_ref()?;
            return (!channel.busy)
                .then(|| editable(&channel.form))
                .flatten()
                .map(FieldId::Channel);
        }
        if self.view == View::Settings && self.smtp.focused && !self.unauthorized {
            return (!self.smtp.saving)
                .then(|| editable(&self.smtp.form))
                .flatten()
                .map(FieldId::Smtp);
        }
        if self.view == View::Settings && self.ldap.focused && !self.unauthorized {
            return (!self.ldap.saving)
                .then(|| editable(&self.ldap.form))
                .flatten()
                .map(FieldId::Ldap);
        }
        if self.view == View::Settings && self.archive.focused && !self.unauthorized {
            let form = &self.archive.form;
            return form
                .fields
                .get(form.active)
                .is_some_and(|field| !field.is_choice())
                .then_some(FieldId::Archive(form.active));
        }
        if self.view == View::Settings && self.zone.focused {
            return Some(FieldId::ZoneSearch);
        }
        if self.view == View::Settings && self.retention_focused {
            return Some(FieldId::Retention);
        }
        if self.view == View::Settings && self.server.focused.is_some() {
            return Some(match self.server.focused {
                Some(1) => FieldId::Backup(super::SERVER_CA_FIELD_INDEX),
                _ => FieldId::Backup(super::SERVER_URL_FIELD_INDEX),
            });
        }
        if self.view == View::Settings && self.portal_tls.focused.is_some() {
            return Some(match self.portal_tls.focused {
                Some(1) => FieldId::Backup(super::PORTAL_TLS_KEY_FIELD_INDEX),
                _ => FieldId::Backup(super::PORTAL_TLS_CERT_FIELD_INDEX),
            });
        }
        if self.view == View::Settings && self.backup_schedule_focused() {
            return self
                .backup_schedule
                .focused_field
                .map(FieldId::BackupSchedule);
        }
        if self.view == View::Settings && self.security_focused() {
            return self.security.focused_field.map(FieldId::Security);
        }
        if self.view == View::Reports {
            if self.reports.show_schedules {
                return self
                    .reports
                    .schedules
                    .focused_slot()
                    .map(FieldId::ReportSchedule);
            }
            if let Some(form) = &self.reports.decision_form {
                if form.active == reports_view::DecisionField::Comment {
                    return Some(FieldId::ReportComment);
                }
            }
            return self.reports.focused.map(FieldId::Report);
        }
        None
    }

    fn field_slot(&self, id: FieldId) -> Option<Slot<'_>> {
        field_slot!(self, id, as_ref, get, mini_slot)
    }

    fn field_slot_mut(&mut self, id: FieldId) -> Option<SlotMut<'_>> {
        field_slot!(self, id, as_mut, get_mut, mini_slot_mut, mut)
    }

    /// The text field element for `id`, to put where the field's value goes.
    pub(super) fn text_field(
        &self,
        id: FieldId,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Div {
        self.text_field_lines(id, placeholder, 1, cx)
    }

    /// Same, showing at most `max_lines` lines of a multi-line value.
    pub(super) fn text_field_lines(
        &self,
        id: FieldId,
        placeholder: impl Into<SharedString>,
        max_lines: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let active = self.focused_field() == Some(id);
        div().flex_1().min_w_0().child(
            TextField::new(id, cx.entity(), self.focus_handle.clone(), active)
                .placeholder(placeholder)
                .max_lines(max_lines),
        )
    }

    // ---- what the element reads and reports --------------------------------

    pub(crate) fn field_view(&mut self, id: FieldId) -> Option<FieldView> {
        let (text, state, opts) = self.field_slot(id)?;
        let secret = opts.secret;
        let shown = if secret {
            text_edit::masked(text)
        } else {
            text.clone()
        };
        Some(FieldView {
            cursor: shown_offset(text, secret, state.cursor(text)),
            anchor: shown_offset(text, secret, state.anchor(text)),
            marked: state.marked.as_ref().map(|mark| {
                shown_offset(text, secret, mark.start)..shown_offset(text, secret, mark.end)
            }),
            multiline: opts.multiline,
            scroll_x: state.scroll_x,
            scroll_line: state.scroll_line,
            shown,
        })
    }

    /// Layout of the focused field (for IME and mouse) and its new scroll.
    pub(crate) fn store_field_layout(
        &mut self,
        id: FieldId,
        layout: Rc<FieldLayout>,
        scroll_x: i32,
        scroll_line: i32,
    ) {
        if let Some((_, state, _)) = self.field_slot_mut(id) {
            state.scroll_x = scroll_x;
            state.scroll_line = scroll_line;
        }
        self.field_layout = Some((id, layout));
    }

    pub(crate) fn field_mouse_down(
        &mut self,
        id: FieldId,
        shown: usize,
        clicks: usize,
        extend: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((text, state, opts)) = self.field_slot_mut(id) else {
            return;
        };
        let offset = value_offset(text, opts.secret, shown);
        Editor::new(text, state, opts).click(offset, clicks, extend);
        self.field_drag = Some(id);
        cx.notify();
    }

    pub(crate) fn field_dragging(&self, id: FieldId) -> bool {
        self.field_drag == Some(id)
    }

    pub(crate) fn field_drag(&mut self, id: FieldId, shown: usize, cx: &mut Context<Self>) {
        let Some((text, state, opts)) = self.field_slot_mut(id) else {
            return;
        };
        let offset = value_offset(text, opts.secret, shown);
        Editor::new(text, state, opts).drag_to(offset);
        cx.notify();
    }

    pub(crate) fn field_drag_end(&mut self) {
        self.field_drag = None;
    }

    // ---- keys --------------------------------------------------------------

    /// Caret movement, selection, deletion, clipboard and undo keys of the
    /// focused text field. `true` when the key was one of them (Enter in a
    /// multi-line field included); anything else (Enter, Esc, Tab, Ctrl+Enter,
    /// the arrows of a single-line field's form...) still goes to the form.
    pub(super) fn text_field_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.focused_field() else {
            return false;
        };
        let (primary, alt) = key_modifiers(&event.keystroke);
        if alt {
            return false;
        }
        let key = event.keystroke.key.as_str();
        let shift = event.keystroke.modifiers.shift;
        let Some((text, state, opts)) = self.field_slot_mut(id) else {
            return false;
        };
        let mut editor = Editor::new(text, state, opts);
        let outcome = if opts.multiline && key == "enter" && !primary && !event.is_held {
            let changed = editor.insert("\n");
            text_edit::Outcome {
                handled: true,
                changed,
                clipboard: None,
            }
        } else {
            let Some(cmd) = command_for_key(key, shift, primary, opts.multiline) else {
                return false;
            };
            editor.run(cmd, || {
                cx.read_from_clipboard().and_then(|item| item.text())
            })
        };
        if !outcome.handled {
            return false;
        }
        if let Some(text) = outcome.clipboard {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        if outcome.changed {
            self.after_edit(id, cx);
        }
        cx.stop_propagation();
        cx.notify();
        true
    }

    /// What each owner does when one of its fields changed.
    fn after_edit(&mut self, id: FieldId, cx: &mut Context<Self>) {
        match id {
            FieldId::Palette => self.palette.edited(),
            FieldId::Search
            | FieldId::LogSearch
            | FieldId::Retention
            | FieldId::AuditLabel
            | FieldId::StatementSearch => {}
            FieldId::ZoneSearch => self.zone_searched(),
            FieldId::Archive(_) => self.archive_edited(),
            FieldId::Login(_) => self.login.edited(),
            FieldId::Backup(i)
                if i == super::SERVER_URL_FIELD_INDEX || i == super::SERVER_CA_FIELD_INDEX =>
            {
                self.server.probe_status = None;
                self.server.save_error = None;
            }
            FieldId::Backup(i)
                if i == super::PORTAL_TLS_CERT_FIELD_INDEX
                    || i == super::PORTAL_TLS_KEY_FIELD_INDEX =>
            {
                self.portal_tls.edited();
            }
            FieldId::Backup(_) => {
                if let Some(backup) = self.backup_form.as_mut() {
                    backup.edited();
                }
            }
            FieldId::Form(_) => {
                if let Some(form) = self.form.as_mut() {
                    form.error = None;
                }
                self.schedule_rule_form_preview(cx);
            }
            FieldId::Revoke(_) => {
                if let Some(form) = self.revoke_form.as_mut() {
                    form.edited();
                }
            }
            FieldId::Noise(_) => self.after_noise_form_input(KeyOutcome::Edited, cx),
            FieldId::Script(_) => {
                if let Some(state) = self.scripts.as_mut() {
                    state.output = None;
                }
            }
            FieldId::Smtp(_) => self.smtp.edited(),
            FieldId::Channel(_) => {
                if let Some(form) = self.channels.form.as_mut() {
                    form.edited();
                }
            }
            FieldId::Ldap(_) => self.ldap.edited(),
            FieldId::DatabaseSearch => self.tables.on_database_filter_edited(),
            FieldId::TableSearch => {
                self.tables.on_table_filter_edited();
                self.ensure_selected_table_summary(cx);
            }
            FieldId::FollowLabel => {
                if let Some(form) = self.tables.follow_form.as_mut() {
                    form.error = None;
                }
            }
            FieldId::ProcedureSchema | FieldId::ProcedureName => {
                self.tables.procedure_form.error = None;
            }
            FieldId::IncidentNote => self.clear_incident_note_error(),
            FieldId::Report(_) => {}
            FieldId::Template(_) => self.activation_edited(cx),
            FieldId::ReportComment => {
                if let Some(form) = self.reports.decision_form.as_mut() {
                    form.error = None;
                }
            }
            FieldId::ReportSchedule(index) => self.report_schedule_edited(index),
            FieldId::BackupSchedule(index) => self.backup_schedule_edited(index),
            FieldId::Security(index) => self.security_edited(index),
            FieldId::TimelinePrincipal | FieldId::TimelineHost => {}
            FieldId::NoiseValueFilter => self.noise.value_filter_changed(),
            FieldId::Maintenance(index) => self.maintenance_edited(index),
            FieldId::Evidence(_) => self.evidence.edited(),
        }
        cx.notify();
    }

    /// Replaces the audit search text (loading filters, clearing).
    pub(super) fn set_search_draft(&mut self, text: impl Into<String>) {
        self.search_draft = text.into();
        self.search_edit.reset();
    }

    /// Replaces the audit label text (loading filters, clearing).
    pub(super) fn set_label_draft(&mut self, text: impl Into<String>) {
        self.label_draft = text.into();
        self.label_edit.reset();
    }

    /// Replaces the audit statement-search text (loading filters, clearing).
    pub(super) fn set_statement_draft(&mut self, text: impl Into<String>) {
        self.statement_draft = text.into();
        self.statement_edit.reset();
    }

    pub(super) fn set_retention_draft(&mut self, text: impl Into<String>) {
        self.retention_draft = text.into();
        self.retention_edit.reset();
    }
}

impl EntityInputHandler for ControlPlane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let (text, _, opts) = self.field_slot(self.focused_field()?)?;
        if opts.secret {
            return None;
        }
        let range = text_edit::range_from_utf16(text, &range_utf16);
        actual_range.replace(text_edit::range_to_utf16(text, &range));
        Some(text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let (text, state, _) = self.field_slot(self.focused_field()?)?;
        Some(UTF16Selection {
            range: text_edit::range_to_utf16(text, &state.range(text)),
            reversed: state.cursor(text) < state.anchor(text),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let (text, state, _) = self.field_slot(self.focused_field()?)?;
        state
            .marked
            .as_ref()
            .map(|mark| text_edit::range_to_utf16(text, mark))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.focused_field() else {
            return;
        };
        if let Some((_, state, _)) = self.field_slot_mut(id) {
            state.marked = None;
        }
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.focused_field() else {
            return;
        };
        let Some((text, state, opts)) = self.field_slot_mut(id) else {
            return;
        };
        let range = range_utf16.map(|range| text_edit::range_from_utf16(text, &range));
        let changed = Editor::new(text, state, opts).replace(range, new_text);
        if changed {
            self.after_edit(id, cx);
        }
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.focused_field() else {
            return;
        };
        let Some((text, state, opts)) = self.field_slot_mut(id) else {
            return;
        };
        let range = range_utf16.map(|range| text_edit::range_from_utf16(text, &range));
        let selected = new_selected_range_utf16
            .map(|selected| text_edit::range_from_utf16(new_text, &selected));
        let changed = Editor::new(text, state, opts).replace_and_mark(range, new_text, selected);
        if changed {
            self.after_edit(id, cx);
        }
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let id = self.focused_field()?;
        let (layout_id, layout) = self.field_layout.clone()?;
        if layout_id != id {
            return None;
        }
        let (text, _, opts) = self.field_slot(id)?;
        let range = text_edit::range_from_utf16(text, &range_utf16);
        Some(layout.bounds_for_range(
            shown_offset(text, opts.secret, range.start)
                ..shown_offset(text, opts.secret, range.end),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let id = self.focused_field()?;
        let (layout_id, layout) = self.field_layout.clone()?;
        if layout_id != id {
            return None;
        }
        let (text, _, opts) = self.field_slot(id)?;
        let offset = value_offset(text, opts.secret, layout.offset_for_point(point));
        Some(text_edit::utf16_from_utf8(text, offset))
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.focused_field() else {
            return;
        };
        if let Some((text, state, _)) = self.field_slot_mut(id) {
            let range = text_edit::range_from_utf16(text, &range_utf16);
            state.set(text, range.start, range.end);
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let (text, _, _) = self.field_slot(self.focused_field()?)?;
        Some(text.encode_utf16().count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_offsets_map_between_the_value_and_its_bullets() {
        let text = "añ";
        assert_eq!(shown_offset(text, true, 1), text_edit::MASK.len_utf8());
        assert_eq!(shown_offset(text, false, 1), 1);
        assert_eq!(value_offset(text, true, 3), 1);
        assert_eq!(value_offset(text, true, 99), text.len());
        assert_eq!(value_offset(text, false, 2), 2);
    }

    #[test]
    fn audit_label_focus_owns_the_keyboard_over_search() {
        assert_eq!(audit_focus_field(false, false, false), None);
        assert_eq!(audit_focus_field(true, false, false), Some(FieldId::Search));
        assert_eq!(
            audit_focus_field(false, true, false),
            Some(FieldId::AuditLabel)
        );
        assert_eq!(
            audit_focus_field(true, true, false),
            Some(FieldId::AuditLabel)
        );
        assert_eq!(
            audit_focus_field(true, true, true),
            Some(FieldId::StatementSearch)
        );
    }
}
