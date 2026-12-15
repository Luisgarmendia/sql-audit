//! Native GPUI console: GUI subsystem so Windows never opens a console window.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod api;
mod app;
mod format;
mod titlebar;

use gpui::{prelude::*, px, size, App, Bounds, WindowBounds, WindowDecorations, WindowOptions};
use gpui_platform::application;

use app::ControlPlane;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let api_base = api::resolve_api_base(args.clone(), std::env::var("SQLAUDIT_API").ok());
    let token = api::resolve_token(
        &args,
        |name| std::env::var(name).ok(),
        |path| std::fs::read_to_string(path).ok(),
    );
    application().run(move |cx: &mut App| {
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
        let api_base = api_base.clone();
        let token = token.clone();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: titlebar::titlebar_options("SQL Audit — Control Plane"),
                window_decorations: Some(WindowDecorations::Client),
                window_min_size: Some(size(px(900.0), px(600.0))),
                focus: true,
                ..Default::default()
            },
            move |window, cx| {
                let api_base = api_base.clone();
                let token = token.clone();
                cx.new(|cx| ControlPlane::new(window, cx, api_base, token))
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
