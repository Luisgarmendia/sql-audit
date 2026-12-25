//! Custom Deck-style title bar and window frame shared by both GPUI windows.
//!
//! Windows are opened with client-side decorations and a transparent native title bar.
//! On Windows the bar uses gpui's platform hit-testing (`WindowControlArea`), so native
//! drag, double-click maximize, Aero snap and Snap Layouts keep working. Elsewhere the
//! same behaviour is implemented with `start_window_move` and `titlebar_double_click`.

use gpui::{
    canvas, div, point, prelude::*, px, rgb, Bounds, Context, CursorStyle, Decorations,
    HitboxBehavior, Hsla, IntoElement, MouseButton, PathBuilder, Pixels, Point, Render, ResizeEdge,
    SharedString, Size, TitlebarOptions, Window, WindowControlArea,
};
use sql_audit_desktop::i18n;

// Shared with the setup wizards, which include this file without the app's
// module tree; the palette module travels with the title bar.
#[allow(dead_code)]
#[path = "theme.rs"]
pub mod theme;

use self::theme::theme;

const TITLEBAR_HEIGHT: f32 = 32.0;
const BUTTON_WIDTH: f32 = 42.0;
const SHADOW: f32 = 10.0;
const MONO: &str = if cfg!(target_os = "windows") {
    "Consolas"
} else if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "DejaVu Sans Mono"
};

/// Window titlebar options: the native caption is hidden; `title` stays for the taskbar.
pub fn titlebar_options(title: &str) -> Option<TitlebarOptions> {
    Some(TitlebarOptions {
        title: Some(title.to_string().into()),
        appears_transparent: true,
        ..Default::default()
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Icon {
    Minimize,
    Maximize,
    Restore,
    Close,
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.0))
            .py(px(4.0))
            .bg(rgb(theme().bg3))
            .border_1()
            .border_color(rgb(theme().line2))
            .text_color(rgb(theme().text))
            .font_family(MONO)
            .text_size(px(11.0))
            .child(self.0.clone())
    }
}

fn paint_icon(icon: Icon, bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let c = bounds.center();
    let at = |dx: f32, dy: f32| point(c.x + px(dx), c.y + px(dy));
    let mut path = PathBuilder::stroke(px(1.0));
    match icon {
        Icon::Minimize => {
            path.move_to(at(-5.0, 0.5));
            path.line_to(at(5.0, 0.5));
        }
        Icon::Maximize => {
            path.add_polygon(
                &[at(-4.5, -4.5), at(4.5, -4.5), at(4.5, 4.5), at(-4.5, 4.5)],
                true,
            );
        }
        Icon::Restore => {
            path.add_polygon(
                &[at(-4.5, -2.5), at(2.5, -2.5), at(2.5, 4.5), at(-4.5, 4.5)],
                true,
            );
            path.move_to(at(-2.5, -4.5));
            path.line_to(at(4.5, -4.5));
            path.line_to(at(4.5, 2.5));
        }
        Icon::Close => {
            path.move_to(at(-4.5, -4.5));
            path.line_to(at(4.5, 4.5));
            path.move_to(at(4.5, -4.5));
            path.line_to(at(-4.5, 4.5));
        }
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn control_button(
    id: &'static str,
    label: &'static str,
    icon: Icon,
    area: WindowControlArea,
    #[cfg_attr(windows, allow(unused_variables))] on_click: impl Fn(&mut Window, &mut gpui::App)
        + 'static,
) -> gpui::Stateful<gpui::Div> {
    let danger = icon == Icon::Close;
    let button = div()
        .id(id)
        .flex_none()
        .relative()
        .w(px(BUTTON_WIDTH))
        .h_full()
        .window_control_area(area)
        .cursor(CursorStyle::Arrow)
        .hover(move |s| {
            s.bg(rgb(if danger {
                theme().close_hover
            } else {
                theme().line
            }))
        })
        .tooltip(move |_, cx| cx.new(|_| Tip(label.into())).into())
        .child(
            canvas(
                |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
                move |bounds, hitbox, window, _| {
                    let color = if hitbox.is_hovered(window) {
                        if danger {
                            rgb(theme().close_icon_hover)
                        } else {
                            rgb(theme().text)
                        }
                    } else {
                        rgb(theme().muted)
                    };
                    paint_icon(icon, bounds, color.into(), window);
                },
            )
            .size_full()
            .absolute(),
        );
    // Windows delivers these clicks as non-client messages (HTMINBUTTON/HTMAXBUTTON/HTCLOSE);
    // a client-side handler would run the action twice there.
    #[cfg(not(windows))]
    let button = button.on_click(move |_, window, cx| on_click(window, cx));
    button
}

/// The ~32px title bar: brand + title (drag area) on the left, window controls on the right.
/// `maximizable == false` drops the maximize button (setup wizard).
/// `on_close` is only used where the platform has no native close hit-test.
pub fn titlebar(
    title: &'static str,
    maximizable: bool,
    window: &Window,
    #[cfg_attr(windows, allow(unused_variables))] on_close: impl Fn(&mut Window, &mut gpui::App)
        + 'static,
) -> gpui::Div {
    let maximized = window.is_maximized();
    let mut controls = div().flex().flex_none().h_full().child(control_button(
        "win-min",
        i18n::t("titlebar.minimize"),
        Icon::Minimize,
        WindowControlArea::Min,
        |window, _| window.minimize_window(),
    ));
    if maximizable {
        let (label, icon) = if maximized {
            (i18n::t("titlebar.restore"), Icon::Restore)
        } else {
            (i18n::t("titlebar.maximize"), Icon::Maximize)
        };
        controls = controls.child(control_button(
            "win-max",
            label,
            icon,
            WindowControlArea::Max,
            |window, _| window.zoom_window(),
        ));
    }
    controls = controls.child(control_button(
        "win-close",
        i18n::t("titlebar.close"),
        Icon::Close,
        WindowControlArea::Close,
        on_close,
    ));

    #[cfg_attr(windows, allow(unused_mut))]
    let mut drag = div()
        .id("titlebar-drag")
        .flex()
        .flex_1()
        .items_center()
        .gap(px(8.0))
        .h_full()
        .min_w_0()
        .px(px(12.0))
        .window_control_area(WindowControlArea::Drag)
        .child(
            div()
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(14.0))
                .rounded(px(4.0))
                .bg(rgb(theme().logo_bg))
                .border_1()
                .border_color(rgb(theme().logo_border))
                .child(div().size(px(6.0)).rounded(px(1.5)).bg(rgb(theme().accent)))
                .child(
                    div()
                        .absolute()
                        .right(px(1.0))
                        .bottom(px(1.0))
                        .size(px(5.0))
                        .rounded_full()
                        .bg(rgb(theme().logo_dot))
                        .border_1()
                        .border_color(rgb(theme().logo_bg)),
                ),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme().faint))
                .whitespace_nowrap()
                .child(title),
        );
    #[cfg(not(windows))]
    {
        drag = drag
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .on_mouse_down(MouseButton::Right, |event, window, _| {
                window.show_window_menu(event.position);
            });
    }

    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(TITLEBAR_HEIGHT))
        .w_full()
        .bg(rgb(theme().bg2))
        .border_b_1()
        .border_color(rgb(theme().line))
        .font_family(MONO)
        .child(drag)
        .child(controls)
}

fn resize_edge(pos: Point<Pixels>, shadow: Pixels, size: Size<Pixels>) -> Option<ResizeEdge> {
    let top = pos.y < shadow;
    let bottom = pos.y > size.height - shadow;
    let left = pos.x < shadow;
    let right = pos.x > size.width - shadow;
    Some(match (top, bottom, left, right) {
        (true, _, true, _) => ResizeEdge::TopLeft,
        (true, _, _, true) => ResizeEdge::TopRight,
        (true, ..) => ResizeEdge::Top,
        (_, true, true, _) => ResizeEdge::BottomLeft,
        (_, true, _, true) => ResizeEdge::BottomRight,
        (_, true, ..) => ResizeEdge::Bottom,
        (_, _, true, _) => ResizeEdge::Left,
        (_, _, _, true) => ResizeEdge::Right,
        _ => return None,
    })
}

/// Outer window frame: border, shadow and edge resizing around `content`.
/// With server decorations (Windows) the OS supplies resize edges and the shadow, so only
/// a 1px border is drawn; maximized windows get neither border nor padding.
pub fn frame(window: &mut Window, content: impl IntoElement) -> gpui::Div {
    let maximized = window.is_maximized();
    let decorations = window.window_decorations();
    let shadow = px(SHADOW);
    let inner = div()
        .flex()
        .flex_col()
        .size_full()
        .overflow_hidden()
        .bg(rgb(theme().bg))
        .child(content);
    match decorations {
        Decorations::Server => {
            window.set_client_inset(px(0.0));
            div()
                .size_full()
                .bg(rgb(theme().bg))
                .when(!maximized, |d| {
                    d.border_1().border_color(rgb(theme().line2))
                })
                .child(inner)
        }
        Decorations::Client { tiling } => {
            let inset = if maximized || tiling.is_tiled() {
                px(0.0)
            } else {
                shadow
            };
            window.set_client_inset(inset);
            let framed = !maximized && !tiling.is_tiled();
            div()
                .size_full()
                .bg(gpui::transparent_black())
                .child(
                    canvas(
                        |_, window, _| {
                            window.insert_hitbox(
                                Bounds::new(
                                    point(px(0.0), px(0.0)),
                                    window.window_bounds().get_bounds().size,
                                ),
                                HitboxBehavior::Normal,
                            )
                        },
                        move |_, hitbox, window, _| {
                            if !framed {
                                return;
                            }
                            let size = window.window_bounds().get_bounds().size;
                            let Some(edge) = resize_edge(window.mouse_position(), shadow, size)
                            else {
                                return;
                            };
                            let cursor = match edge {
                                ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
                                ResizeEdge::Left | ResizeEdge::Right => {
                                    CursorStyle::ResizeLeftRight
                                }
                                ResizeEdge::TopLeft | ResizeEdge::BottomRight => {
                                    CursorStyle::ResizeUpLeftDownRight
                                }
                                ResizeEdge::TopRight | ResizeEdge::BottomLeft => {
                                    CursorStyle::ResizeUpRightDownLeft
                                }
                            };
                            window.set_cursor_style(cursor, &hitbox);
                        },
                    )
                    .size_full()
                    .absolute(),
                )
                .p(inset)
                .on_mouse_move(|_, window, _| window.refresh())
                .on_mouse_down(MouseButton::Left, move |e, window, _| {
                    if !framed {
                        return;
                    }
                    let size = window.window_bounds().get_bounds().size;
                    if let Some(edge) = resize_edge(e.position, shadow, size) {
                        window.start_window_resize(edge);
                    }
                })
                .child(
                    inner
                        .cursor(CursorStyle::Arrow)
                        .when(framed, |d| {
                            d.border_1().border_color(rgb(theme().line2)).shadow(vec![
                                gpui::BoxShadow::new(
                                    px(0.0),
                                    px(0.0),
                                    Hsla {
                                        h: 0.0,
                                        s: 0.0,
                                        l: 0.0,
                                        a: 0.4,
                                    },
                                )
                                .blur_radius(shadow / 2.0),
                            ])
                        })
                        .on_mouse_move(|_, _, cx| cx.stop_propagation()),
                )
        }
    }
}
