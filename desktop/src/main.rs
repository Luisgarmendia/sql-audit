mod api;
mod app;
mod format;

use gpui::{prelude::*, px, size, App, Bounds, TitlebarOptions, WindowBounds, WindowOptions};
use gpui_platform::application;

use app::ControlPlane;

fn main() {
    let api_base = api::resolve_api_base(std::env::args(), std::env::var("SQLAUDIT_API").ok());
    application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
        let api_base = api_base.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("SQL Audit — Control Plane".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(900.0), px(600.0))),
                focus: true,
                ..Default::default()
            },
            move |window, cx| {
                let api_base = api_base.clone();
                cx.new(|cx| ControlPlane::new(window, cx, api_base))
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
