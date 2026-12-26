//! The text field every input of the console is drawn with. It paints the
//! value, the selection and the caret, scrolls horizontally (and vertically
//! for multi-line values) to keep the caret visible, and registers the
//! platform input handler so typing, IME, dead keys and AltGr arrive through
//! `EntityInputHandler` (implemented by the console view). Mouse clicks, double
//! and triple clicks and drags are turned into offsets here and applied by the
//! view. What a field stores and how it edits is in [`crate::text_edit`].

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    fill, point, px, relative, rgb, rgba, size, App, Bounds, ContentMask, CursorStyle,
    DispatchPhase, Element, ElementId, ElementInputHandler, Entity, FocusHandle, GlobalElementId,
    Hitbox, HitboxBehavior, InspectorElementId, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, ShapedLine, SharedString, Style,
    TextAlign, TextRun, UnderlineStyle, Window,
};

use crate::app::ControlPlane;
use crate::text_edit::reveal;
use crate::theme::theme;

/// Which text field of the console. Indexes are positions in the form that
/// owns the field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldId {
    Search,
    /// Search box of the Logs view.
    LogSearch,
    Retention,
    /// Search box of the time zone list in Ajustes.
    ZoneSearch,
    Login(usize),
    Backup(usize),
    /// Seguridad settings: token name, expiry-days or MFA verification code.
    Security(usize),
    Form(usize),
    Revoke(usize),
    Noise(usize),
    Script(usize),
    Smtp(usize),
    Channel(usize),
    Ldap(usize),
    DatabaseSearch,
    TableSearch,
    FollowLabel,
    ProcedureSchema,
    ProcedureName,
    AuditLabel,
    StatementSearch,
    Archive(usize),
    IncidentNote,
    /// Informes view: principal search or custom range bound.
    Report(usize),
    /// Comment field of the decision form.
    ReportComment,
    /// Scheduled report form: name, user pattern or time.
    ReportSchedule(usize),
    /// Scheduled backup form: time, destination or retention count.
    BackupSchedule(usize),
    /// Field of the recommended-alarm activation panel.
    Template(usize),
    /// Timeline view: account and client host/IP inputs.
    TimelinePrincipal,
    TimelineHost,
    /// Noise view: value filter of the selected field.
    NoiseValueFilter,
    /// Alarms maintenance-window form: start, end or note.
    Maintenance(usize),
    /// Audit signed-evidence dialog: from or to datetime-local bound.
    Evidence(usize),
    /// Command palette filter input.
    Palette,
}

/// What [`TextField`] needs to draw a field. Offsets are into `shown`, which
/// is the value, or one `•` per character for a secret.
pub struct FieldView {
    pub shown: String,
    pub cursor: usize,
    pub anchor: usize,
    pub marked: Option<Range<usize>>,
    pub multiline: bool,
    pub scroll_x: i32,
    pub scroll_line: i32,
}

/// Shaped lines of a painted field, kept for mouse and IME positioning.
pub struct FieldLayout {
    /// `(offset in shown, shaped line)` for every line of the value.
    lines: Vec<(usize, ShapedLine)>,
    bounds: Bounds<Pixels>,
    scroll_x: Pixels,
    scroll_line: usize,
    line_height: Pixels,
}

impl FieldLayout {
    fn line_of(&self, offset: usize) -> usize {
        self.lines
            .iter()
            .rposition(|(start, _)| *start <= offset)
            .unwrap_or(0)
    }

    /// Offset in `shown` nearest to a window position.
    pub fn offset_for_point(&self, position: Point<Pixels>) -> usize {
        let row = ((position.y - self.bounds.top()) / self.line_height)
            .floor()
            .max(0.0) as usize;
        let line = (self.scroll_line + row).min(self.lines.len() - 1);
        let (start, shaped) = &self.lines[line];
        start + shaped.closest_index_for_x(position.x - self.bounds.left() + self.scroll_x)
    }

    /// Window rectangle covering `range` of `shown` (clipped to one line).
    pub fn bounds_for_range(&self, range: Range<usize>) -> Bounds<Pixels> {
        let line = self.line_of(range.start);
        let (start, shaped) = &self.lines[line];
        let x = |offset: usize| {
            self.bounds.left() - self.scroll_x
                + shaped.x_for_index(offset.saturating_sub(*start).min(shaped.len()))
        };
        let top =
            self.bounds.top() + self.line_height * line.saturating_sub(self.scroll_line) as f32;
        Bounds::from_corners(
            point(x(range.start), top),
            point(x(range.end.max(range.start)), top + self.line_height),
        )
    }
}

/// The element. Build it with [`TextField::new`] and add it where the old
/// `format!("{value}▏")` text used to go.
pub struct TextField {
    id: FieldId,
    host: Entity<ControlPlane>,
    focus: FocusHandle,
    active: bool,
    placeholder: SharedString,
    max_lines: usize,
}

impl TextField {
    pub fn new(id: FieldId, host: Entity<ControlPlane>, focus: FocusHandle, active: bool) -> Self {
        Self {
            id,
            host,
            focus,
            active,
            placeholder: SharedString::default(),
            max_lines: 1,
        }
    }

    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// Most lines shown at once by a multi-line field.
    pub fn max_lines(mut self, lines: usize) -> Self {
        self.max_lines = lines.max(1);
        self
    }
}

pub struct PrepaintState {
    layout: Rc<FieldLayout>,
    selection: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
    hitbox: Hitbox,
    scroll_x: i32,
    scroll_line: i32,
}

impl Element for TextField {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let id = self.id;
        let lines = self
            .host
            .update(cx, |host, _| host.field_view(id))
            .map(|view| {
                if view.multiline {
                    view.shown.split('\n').count().min(self.max_lines)
                } else {
                    1
                }
            })
            .unwrap_or(1);
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = (window.line_height() * lines as f32).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let id = self.id;
        let view = self
            .host
            .update(cx, |host, _| host.field_view(id))
            .unwrap_or(FieldView {
                shown: String::new(),
                cursor: 0,
                anchor: 0,
                marked: None,
                multiline: false,
                scroll_x: 0,
                scroll_line: 0,
            });
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let empty = view.shown.is_empty();
        let (display, color) = if empty {
            (self.placeholder.to_string(), rgb(theme().faint).into())
        } else {
            (view.shown.clone(), style.color)
        };

        let mut lines = Vec::new();
        let mut start = 0;
        for text in display.split('\n') {
            let end = start + text.len();
            let base = TextRun {
                len: text.len(),
                font: style.font(),
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let mark = view
                .marked
                .as_ref()
                .filter(|_| !empty)
                .map(|mark| mark.start.max(start)..mark.end.min(end))
                .filter(|mark| mark.start < mark.end);
            let runs: Vec<TextRun> = match mark {
                Some(mark) => [
                    TextRun {
                        len: mark.start - start,
                        ..base.clone()
                    },
                    TextRun {
                        len: mark.end - mark.start,
                        underline: Some(UnderlineStyle {
                            color: Some(color),
                            thickness: px(1.0),
                            wavy: false,
                        }),
                        ..base.clone()
                    },
                    TextRun {
                        len: end - mark.end,
                        ..base
                    },
                ]
                .into_iter()
                .filter(|run| run.len > 0)
                .collect(),
                None if text.is_empty() => Vec::new(),
                None => vec![base],
            };
            let shaped = window.text_system().shape_line(
                SharedString::from(text.to_string()),
                font_size,
                &runs,
                None,
            );
            lines.push((start, shaped));
            start = end + 1;
        }

        let cursor = if empty { 0 } else { view.cursor };
        let caret_line = lines
            .iter()
            .rposition(|(line_start, _)| *line_start <= cursor)
            .unwrap_or(0);
        let visible = ((bounds.size.height / line_height).round() as usize).max(1);
        let caret_x = {
            let (line_start, shaped) = &lines[caret_line];
            shaped.x_for_index(cursor.saturating_sub(*line_start).min(shaped.len()))
        };
        // Only the focused field scrolls to its caret; the others show their start.
        let (scroll_x, scroll_line) = if self.active {
            let line_width = f32::from(lines[caret_line].1.width) as i32;
            let x = reveal(
                view.scroll_x,
                f32::from(caret_x) as i32,
                f32::from(bounds.size.width) as i32,
                line_width,
                2,
            );
            let l = reveal(
                view.scroll_line,
                caret_line as i32,
                visible as i32,
                lines.len() as i32,
                1,
            )
            .min(lines.len().saturating_sub(visible) as i32);
            (x, l)
        } else {
            (0, 0)
        };
        let scroll = px(scroll_x as f32);
        let first = scroll_line as usize;

        let mut selection = Vec::new();
        let mut caret = None;
        if !empty {
            let (low, high) = (view.cursor.min(view.anchor), view.cursor.max(view.anchor));
            if self.active && low < high {
                let color = rgba((theme().accent << 8) | 0x66);
                for (index, (line_start, shaped)) in lines.iter().enumerate() {
                    let line_end = line_start + shaped.len();
                    // The line break is part of the selection when it is inside it.
                    let covers_break = high > line_end && index + 1 < lines.len();
                    if high < *line_start
                        || low > line_end
                        || index < first
                        || index >= first + visible
                    {
                        continue;
                    }
                    let a = low.max(*line_start) - line_start;
                    let b = high.min(line_end) - line_start;
                    let top = bounds.top() + line_height * (index - first) as f32;
                    let left = bounds.left() - scroll + shaped.x_for_index(a);
                    let mut right = bounds.left() - scroll + shaped.x_for_index(b);
                    if covers_break {
                        right += px(4.0);
                    }
                    selection.push(fill(
                        Bounds::from_corners(point(left, top), point(right, top + line_height)),
                        color,
                    ));
                }
            }
        }
        if self.active && view.cursor == view.anchor {
            let top = bounds.top() + line_height * caret_line.saturating_sub(first) as f32;
            caret = Some(fill(
                Bounds::new(
                    point(bounds.left() - scroll + caret_x, top),
                    size(px(1.5), line_height),
                ),
                rgb(theme().text),
            ));
        }

        let layout = Rc::new(FieldLayout {
            lines,
            bounds,
            scroll_x: scroll,
            scroll_line: first,
            line_height,
        });
        PrepaintState {
            layout,
            selection,
            caret,
            hitbox: window.insert_hitbox(bounds, HitboxBehavior::Normal),
            scroll_x,
            scroll_line,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let id = self.id;
        let layout = prepaint.layout.clone();
        window.set_cursor_style(CursorStyle::IBeam, &prepaint.hitbox);

        if self.active {
            window.handle_input(
                &self.focus,
                ElementInputHandler::new(bounds, self.host.clone()),
                cx,
            );
            let (scroll_x, scroll_line) = (prepaint.scroll_x, prepaint.scroll_line);
            let layout = layout.clone();
            self.host.update(cx, |host, _| {
                host.store_field_layout(id, layout, scroll_x, scroll_line);
            });
        }

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for quad in prepaint.selection.drain(..) {
                window.paint_quad(quad);
            }
            for (index, (_, shaped)) in layout.lines.iter().enumerate().skip(layout.scroll_line) {
                let origin = point(
                    bounds.left() - layout.scroll_x,
                    bounds.top() + layout.line_height * (index - layout.scroll_line) as f32,
                );
                if origin.y >= bounds.bottom() {
                    break;
                }
                shaped
                    .paint(
                        origin,
                        layout.line_height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();
            }
            if let Some(caret) = prepaint.caret.take() {
                window.paint_quad(caret);
            }
        });

        let host = self.host.clone();
        let hitbox = prepaint.hitbox.clone();
        window.on_mouse_event({
            let (host, layout) = (host.clone(), layout.clone());
            move |event: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble
                    || event.button != MouseButton::Left
                    || !hitbox.is_hovered_at(event.position, window)
                {
                    return;
                }
                let offset = layout.offset_for_point(event.position);
                host.update(cx, |host, cx| {
                    host.field_mouse_down(id, offset, event.click_count, event.modifiers.shift, cx);
                });
            }
        });
        window.on_mouse_event({
            let (host, layout) = (host.clone(), layout);
            move |event: &MouseMoveEvent, phase, _window, cx| {
                if phase != DispatchPhase::Bubble || event.pressed_button != Some(MouseButton::Left)
                {
                    return;
                }
                if host.read(cx).field_dragging(id) {
                    let offset = layout.offset_for_point(event.position);
                    host.update(cx, |host, cx| host.field_drag(id, offset, cx));
                }
            }
        });
        window.on_mouse_event(move |_: &MouseUpEvent, phase, _window, cx| {
            if phase == DispatchPhase::Bubble && host.read(cx).field_dragging(id) {
                host.update(cx, |host, _| host.field_drag_end());
            }
        });
    }
}
