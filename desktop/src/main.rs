//! Native GPUI console: GUI subsystem so Windows never opens a console window.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod certificates;
mod dropdown;
mod noise;
mod save_dialog;
mod scripts;
mod text_input;
mod titlebar;

// Shared with the TUI binary through the package library.
pub use sql_audit_desktop::{
    alerts, api, auth, backup, event_stream, format, i18n, inputs, ldap, logging, reactive,
    relaunch_after_update, smtp, text_edit,
};
pub use titlebar::theme;

use gpui::{prelude::*, px, size, App, Bounds, WindowBounds, WindowDecorations, WindowOptions};
use gpui_platform::application;

use app::ControlPlane;

fn main() {
    logging::init();
    logging::install_panic_hook();
    let args: Vec<String> = std::env::args().collect();
    theme::set(theme::initial_theme(&args));
    i18n::init(&args);
    let server_config_path = api::server_config_path_from_env();
    let server_config = server_config_path
        .as_deref()
        .and_then(api::read_server_config);
    let installer_config = api::api_base_config_path_from_env()
        .as_deref()
        .and_then(api::read_api_base_config);
    let resolved_api = api::resolve_api_base_with_sources(
        args.clone(),
        std::env::var("SQLAUDIT_API").ok(),
        server_config.as_ref(),
        installer_config.as_deref(),
    );
    let api_base = resolved_api.value;
    let api_source = resolved_api.source;
    let user = logging::current_user();
    let data = logging::data_dir().display().to_string();
    let api = logging::redact(&api_base);
    logging::info(i18n::t_fmt(
        "main.startup_log",
        &[
            ("version", env!("CARGO_PKG_VERSION")),
            ("user", &user),
            ("data", &data),
            ("api", &api),
        ],
    ));
    if let Some(notice) = api::deprecated_token_notice(&args) {
        eprintln!("{notice}");
        logging::warn(notice);
    }
    let token = api::resolve_token_for_connection(
        &args,
        &api_base,
        |name| std::env::var(name).ok(),
        |path| std::fs::read_to_string(path).ok(),
    );
    let transport_error = api::report_token_transport(
        &api_base,
        token.as_deref().unwrap_or(""),
    )
    .err()
    .map(|error| {
        logging::error(&error);
        eprintln!("{error}");
        error
    });
    let ca_cert = api::resolve_ca_cert_with_config(
        &args,
        std::env::var("SQLAUDIT_CA_CERT").ok(),
        server_config.as_ref(),
        server_config_path.as_deref(),
    );
    let (tls, startup_error) = match ca_cert.as_deref() {
        Some(path) => match api::TlsConfig::from_ca_file(path) {
            Ok(tls) => (tls, None),
            Err(error) => {
                logging::error(i18n::t_fmt(
                    "main.ca_load_failed",
                    &[("path", path), ("error", &error)],
                ));
                (api::TlsConfig::default(), Some(error))
            }
        },
        None => (api::TlsConfig::default(), None),
    };
    let startup_error = startup_error.or(transport_error);
    application()
        .with_assets(app::sidebar::Assets)
        .run(move |cx: &mut App| {
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
            let api_base = api_base.clone();
            let token = token.clone();
            let tls = tls.clone();
            let startup_error = startup_error.clone();
            let ca_cert = ca_cert.clone();
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: titlebar::titlebar_options(i18n::t("main.window_title")),
                    window_decorations: Some(WindowDecorations::Client),
                    window_min_size: Some(size(px(900.0), px(600.0))),
                    focus: true,
                    ..Default::default()
                },
                move |window, cx| {
                    let api_base = api_base.clone();
                    let token = token.clone();
                    let tls = tls.clone();
                    let startup_error = startup_error.clone();
                    let ca_cert = ca_cert.clone();
                    cx.new(move |cx| {
                        ControlPlane::new(
                            window,
                            cx,
                            api_base,
                            api_source,
                            ca_cert,
                            token,
                            tls,
                            startup_error,
                        )
                    })
                },
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
