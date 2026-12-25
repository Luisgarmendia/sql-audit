//! Opens the console URL in the default browser with `std::process::Command`
//! (no new crate and no unsafe code). The argv per OS is a pure function so it
//! is testable without launching anything.

use std::process::{Command, Stdio};

use sql_audit_desktop::i18n;

/// Operating system whose browser opener is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    Linux,
    MacOs,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "windows") {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::MacOs
        } else {
            Platform::Linux
        }
    }
}

/// Program and arguments that open `url` in the default browser:
/// `cmd /C start "" <url>` on Windows, `xdg-open` on Linux and `open` on macOS.
pub fn browser_command(platform: Platform, url: &str) -> (String, Vec<String>) {
    match platform {
        Platform::Windows => (
            "cmd".to_string(),
            vec![
                "/C".to_string(),
                "start".to_string(),
                String::new(),
                url.to_string(),
            ],
        ),
        Platform::Linux => ("xdg-open".to_string(), vec![url.to_string()]),
        Platform::MacOs => ("open".to_string(), vec![url.to_string()]),
    }
}

/// Runs `spawn` with the platform command of `url`.
pub fn open_with(
    url: &str,
    platform: Platform,
    spawn: impl FnOnce(&str, &[String]) -> std::io::Result<()>,
) -> Result<(), String> {
    let (program, args) = browser_command(platform, url);
    spawn(&program, &args).map_err(|error| format!("{program}: {error}"))
}

/// Opens `url` with the default browser of this machine without waiting for
/// it. Fails when the opener is missing or cannot start.
pub fn open_in_browser(url: &str) -> Result<(), String> {
    open_with(url, Platform::current(), |program, args| {
        Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_child| ())
    })
}

/// Message shown when the browser could not be opened: the URL stays visible
/// so the user can copy it.
pub fn fallback_message(url: &str, reason: &str) -> String {
    i18n::t_fmt(
        "tui.open.fallback",
        &[("url", url), ("reason", reason)],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_command_is_the_native_opener_per_os() {
        let url = "http://cp:8080/events?q=ana";
        assert_eq!(
            browser_command(Platform::Windows, url),
            (
                "cmd".to_string(),
                vec![
                    "/C".to_string(),
                    "start".to_string(),
                    String::new(),
                    url.to_string()
                ]
            )
        );
        assert_eq!(
            browser_command(Platform::Linux, url),
            ("xdg-open".to_string(), vec![url.to_string()])
        );
        assert_eq!(
            browser_command(Platform::MacOs, url),
            ("open".to_string(), vec![url.to_string()])
        );
    }

    #[test]
    fn spawn_receives_the_platform_command() {
        let mut seen = None;
        open_with("http://cp/events", Platform::MacOs, |program, args| {
            seen = Some((program.to_string(), args.to_vec()));
            Ok(())
        })
        .unwrap();
        assert_eq!(
            seen,
            Some(("open".to_string(), vec!["http://cp/events".to_string()]))
        );
    }

    #[test]
    fn opener_failure_falls_back_to_the_url() {
        let error = open_with("http://cp/events", Platform::Linux, |program, args| {
            assert_eq!(program, "xdg-open");
            assert_eq!(args, ["http://cp/events"]);
            Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no such file",
            ))
        })
        .unwrap_err();
        assert!(error.contains("xdg-open"), "{error}");
        assert!(error.contains("no such file"), "{error}");

        let message = fallback_message("http://cp/events", &error);
        assert!(
            message.contains("No se pudo abrir el navegador"),
            "{message}"
        );
        assert!(message.contains("http://cp/events"), "{message}");
    }
}
