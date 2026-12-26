//! Command palette overlay: key handling, rendering and the dispatch from the
//! web-parity command set to the console's existing actions.

use gpui::rgba;

use super::*;

impl ControlPlane {
    fn palette_selected_instance_id(&self) -> Option<String> {
        let instances = &self.snapshot.as_ref()?.instances;
        if instances.is_empty() {
            return None;
        }
        let index = self.selected[View::Instances.index()].min(instances.len() - 1);
        Some(instances[index].id.clone())
    }

    fn palette_context(&self) -> palette_model::PaletteContext {
        palette_model::PaletteContext {
            view: self.view,
            selected_instance: self.palette_selected_instance_id(),
            auto_refresh: self.auto_refresh,
            can_mutate: self.can_mutate(),
        }
    }

    fn filtered_palette_commands(&self) -> Vec<palette_model::PaletteCommand> {
        let commands = palette_model::catalog(&self.palette_context());
        let query = self.palette.query.as_str();
        commands
            .into_iter()
            .filter(|cmd| palette_model::matches_query(query, cmd))
            .collect()
    }

    /// Opens the palette with an empty filter. A palette already open keeps
    /// what is typed, matching the web `openPalette` guard.
    pub(super) fn open_palette(&mut self, cx: &mut Context<Self>) {
        if self.palette.is_open() {
            return;
        }
        self.dropdown.close();
        self.account_menu_open = false;
        self.palette.open();
        self.palette_scroll = ScrollHandle::new();
        cx.notify();
    }

    pub(super) fn close_palette(&mut self, cx: &mut Context<Self>) {
        if !self.palette.is_open() {
            return;
        }
        self.palette.close();
        cx.notify();
    }

    fn reveal_palette_selection(&self) {
        if let Some(index) = self.palette.selected {
            self.palette_scroll.scroll_to_item(index);
        }
    }

    /// Keys while the palette is open. Navigation and commands are consumed;
    /// anything else falls to the shared text input, and nothing reaches the
    /// console behind the overlay.
    pub(super) fn palette_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let pressed = event.keystroke.key.as_str();
        let (primary, alt) = key_modifiers(&event.keystroke);
        match palette_model::palette_key_action(pressed, event.is_held, primary, alt) {
            palette_model::PaletteKey::Toggle | palette_model::PaletteKey::Close => {
                self.close_palette(cx);
            }
            palette_model::PaletteKey::MoveDown => {
                let len = self.filtered_palette_commands().len();
                self.palette.move_down(len);
                self.reveal_palette_selection();
                cx.notify();
            }
            palette_model::PaletteKey::MoveUp => {
                let len = self.filtered_palette_commands().len();
                self.palette.move_up(len);
                self.reveal_palette_selection();
                cx.notify();
            }
            palette_model::PaletteKey::Run => {
                let len = self.filtered_palette_commands().len();
                if let Some(index) = self.palette.enter_target(len) {
                    self.activate_palette(index, cx);
                }
            }
            palette_model::PaletteKey::Ignore => {
                self.text_field_key(event, cx);
            }
        }
    }

    fn activate_palette(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((action, enabled)) = self
            .filtered_palette_commands()
            .get(index)
            .map(|cmd| (cmd.action, cmd.enabled))
        else {
            return;
        };
        self.close_palette(cx);
        if enabled {
            self.run_palette_action(action, cx);
        }
    }

    fn toggle_auto_refresh(&mut self, cx: &mut Context<Self>) {
        self.auto_refresh = !self.auto_refresh;
        if self.auto_refresh {
            self.refresh(cx);
        } else {
            cx.notify();
        }
    }

    fn apply_palette_range(&mut self, range: RangePreset, cx: &mut Context<Self>) {
        if self.view != View::Audit {
            self.set_view(View::Audit, cx);
        }
        self.dropdown.close();
        palette_model::apply_range_filter(&mut self.filters, range);
        self.filters_changed(cx);
    }

    fn apply_palette_quick_filter(
        &mut self,
        kind: palette_model::QuickFilter,
        cx: &mut Context<Self>,
    ) {
        if self.view != View::Audit {
            self.set_view(View::Audit, cx);
        }
        self.set_search_draft(String::new());
        self.set_statement_draft(String::new());
        self.set_label_draft(String::new());
        self.search_focused = false;
        self.label_focused = false;
        self.statement_focused = false;
        self.dropdown.close();
        self.confirm_delete = None;
        palette_model::apply_quick_filter(&mut self.filters, kind);
        self.filters_changed(cx);
    }

    fn run_palette_action(&mut self, action: palette_model::PaletteAction, cx: &mut Context<Self>) {
        use palette_model::PaletteAction;
        match action {
            PaletteAction::SetView(view) => self.set_view(view, cx),
            PaletteAction::AddServer => {
                self.set_view(View::Instances, cx);
                self.open_add_server_form(cx);
            }
            PaletteAction::EditInstance => {
                if self.palette_selected_instance_id().is_some() {
                    self.set_view(View::Instances, cx);
                    self.edit_selected_instance(cx);
                }
            }
            PaletteAction::OpenScripts => {
                if self.palette_selected_instance_id().is_some() {
                    self.set_view(View::Instances, cx);
                    self.open_scripts(cx);
                }
            }
            PaletteAction::NewRule => {
                self.set_view(View::Alarms, cx);
                self.open_rule_form(cx);
            }
            PaletteAction::FocusSearch => self.focus_search(cx),
            PaletteAction::SetRange(range) => self.apply_palette_range(range, cx),
            PaletteAction::ClearFilters => {
                self.set_view(View::Audit, cx);
                self.clear_filters(cx);
            }
            PaletteAction::ToggleAutoRefresh => self.toggle_auto_refresh(cx),
            PaletteAction::Refresh => self.refresh(cx),
            PaletteAction::ShowFailed => {
                self.apply_palette_quick_filter(palette_model::QuickFilter::Failed, cx)
            }
            PaletteAction::ShowLogin => {
                self.apply_palette_quick_filter(palette_model::QuickFilter::Login, cx)
            }
            PaletteAction::ShowDdl => {
                self.apply_palette_quick_filter(palette_model::QuickFilter::Ddl, cx)
            }
            PaletteAction::ToggleLanguage => {
                let next = i18n::current().other();
                self.set_language(next, cx);
            }
            PaletteAction::ToggleTheme => self.toggle_theme(cx),
            PaletteAction::Lock => self.logout(cx),
            PaletteAction::NextEvent => {
                if self.view == View::Audit {
                    self.move_selection(1, cx);
                }
            }
            PaletteAction::PrevEvent => {
                if self.view == View::Audit {
                    self.move_selection(-1, cx);
                }
            }
            PaletteAction::ToggleDetails => {
                if self.view == View::Audit {
                    self.activate_selection(cx);
                }
            }
        }
    }

    /// The palette dialog over the console, blocking the view behind it.
    pub(super) fn render_palette(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.palette.is_open() {
            return None;
        }
        let commands = palette_model::catalog(&self.palette_context());
        let filtered = palette_model::filter_commands(&commands, &self.palette.query);
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(rgb(theme().line))
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(theme().accent))
                    .child(">"),
            )
            .child(
                div()
                    .id("palette-input")
                    .flex_1()
                    .min_w_0()
                    .cursor_text()
                    .on_click(cx.listener(|this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        if this.palette.selected.take().is_some() {
                            cx.notify();
                        }
                    }))
                    .child(self.text_field(
                        FieldId::Palette,
                        i18n::t("palette.placeholder"),
                        cx,
                    )),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(5.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(theme().line2))
                    .text_size(px(9.5))
                    .text_color(rgb(theme().faint))
                    .child("esc"),
            );
        let mut list = div()
            .id("palette-list")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.palette_scroll);
        if filtered.is_empty() {
            list = list.child(
                div()
                    .px(px(12.0))
                    .py(px(10.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme().muted))
                    .child(i18n::t("palette.none")),
            );
        } else {
            for (index, cmd) in filtered.iter().enumerate() {
                let active = self.palette.selected == Some(index);
                let enabled = cmd.enabled;
                let item = div()
                    .id(SharedString::from(format!("palette-item-{index}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(6.0))
                    .cursor_pointer()
                    .bg(rgb(if active {
                        theme().selection
                    } else {
                        theme().bg2
                    }))
                    .hover(|style| style.bg(rgb(theme().hover)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        window.focus(&this.focus_handle, cx);
                        this.activate_palette(index, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .font_weight(if active {
                                        FontWeight::MEDIUM
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(rgb(if enabled {
                                        theme().text
                                    } else {
                                        theme().faint
                                    }))
                                    .child(cmd.label.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(10.0))
                                    .text_color(rgb(theme().muted))
                                    .child(cmd.desc.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(10.0))
                            .text_color(rgb(theme().faint))
                            .child(cmd.shortcut.clone()),
                    );
                list = list.child(item);
            }
        }
        let footer = div()
            .flex_none()
            .px(px(12.0))
            .py(px(4.0))
            .border_t_1()
            .border_color(rgb(theme().line))
            .text_size(px(10.0))
            .text_color(rgb(theme().faint))
            .child(i18n::t("palette.foot"));
        let dialog = div()
            .id("palette-dialog")
            .flex()
            .flex_col()
            .w(px(540.0))
            .max_w_full()
            .max_h(px(460.0))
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
            .child(list)
            .child(footer);
        Some(
            div()
                .id("palette-backdrop")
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
                    cx.listener(|this, _, _, cx| this.close_palette(cx)),
                )
                .child(dialog),
        )
    }
}
