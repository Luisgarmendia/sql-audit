//! Native file picker used by the setup wizard for certificate and key paths.

use sql_audit_desktop::i18n;

const DIALOG_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
$dialog = New-Object System.Windows.Forms.OpenFileDialog
$dialog.Title = $env:SQLAUDIT_PICK_TITLE
$dialog.CheckFileExists = $true
$dialog.CheckPathExists = $true
$dialog.Multiselect = $false
$dialog.Filter = 'Certificates and keys (*.pem;*.crt;*.cer;*.key)|*.pem;*.crt;*.cer;*.key|All files (*.*)|*.*'
if ($dialog.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
    [Console]::Out.Write($dialog.FileName)
}
"#;

/// Windows process creation flag that prevents allocating a console window for
/// the PowerShell picker host; only the native `OpenFileDialog` is visible.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Fixed arguments passed to `powershell.exe`; the dialog title travels in the
/// `SQLAUDIT_PICK_TITLE` environment variable.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const DIALOG_ARGS: [&str; 7] = [
    "-NoProfile",
    "-NonInteractive",
    "-STA",
    "-WindowStyle",
    "Hidden",
    "-Command",
    dialog_script(),
];

/// Fixed PowerShell script for `System.Windows.Forms.OpenFileDialog`.
/// The dialog title travels through `SQLAUDIT_PICK_TITLE`, never interpolated
/// into the script.
pub const fn dialog_script() -> &'static str {
    DIALOG_SCRIPT
}

/// Parses the picker stdout: empty output means the user cancelled.
pub fn parse_dialog_output(stdout: &str) -> Option<String> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// Applies one picker result to a field; cancel and errors keep the old value.
pub fn apply_pick(
    current: &str,
    result: Result<Option<String>, String>,
) -> Result<String, String> {
    match result {
        Ok(Some(path)) if !path.trim().is_empty() => Ok(path.trim().to_string()),
        Ok(_) => Ok(current.to_string()),
        Err(error) => Err(error),
    }
}

#[cfg(target_os = "windows")]
pub fn pick_file(title: &str) -> Result<Option<String>, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    let output = Command::new("powershell.exe")
        .args(DIALOG_ARGS)
        .creation_flags(CREATE_NO_WINDOW)
        .env("SQLAUDIT_PICK_TITLE", title)
        .output()
        .map_err(|error| {
            i18n::t_fmt(
                "platform_setup.ui.browse_failed",
                &[("error", &error.to_string())],
            )
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        let detail = if detail.is_empty() {
            format!("exit code {}", output.status.code().unwrap_or(-1))
        } else {
            detail.to_string()
        };
        return Err(i18n::t_fmt(
            "platform_setup.ui.browse_failed",
            &[("error", &detail)],
        ));
    }
    Ok(parse_dialog_output(&String::from_utf8_lossy(&output.stdout)))
}

#[cfg(not(target_os = "windows"))]
pub fn pick_file(_title: &str) -> Result<Option<String>, String> {
    Err(i18n::t("platform_setup.ui.browse_unavailable").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_script_uses_fixed_filters_and_env_title() {
        let script = dialog_script();
        assert!(script.contains("System.Windows.Forms.OpenFileDialog"));
        assert!(script.contains("$env:SQLAUDIT_PICK_TITLE"));
        assert!(script.contains("*.pem;*.crt;*.cer;*.key"));
        assert!(script.contains("All files"));
    }

    #[test]
    fn parse_output_handles_cancel_and_line_endings() {
        assert_eq!(parse_dialog_output(""), None);
        assert_eq!(parse_dialog_output("\r\n"), None);
        assert_eq!(
            parse_dialog_output("C:\\certs\\ca.pem\r\n"),
            Some("C:\\certs\\ca.pem".to_string())
        );
        assert_eq!(
            parse_dialog_output("  C:\\certs\\ca.pem  "),
            Some("C:\\certs\\ca.pem".to_string())
        );
    }

    #[test]
    fn windows_command_hides_the_powershell_console() {
        assert_eq!(CREATE_NO_WINDOW, 0x0800_0000);
        assert!(DIALOG_ARGS.contains(&"-WindowStyle"));
        assert!(DIALOG_ARGS.contains(&"Hidden"));
        assert!(DIALOG_ARGS.contains(&"-NoProfile"));
        assert!(DIALOG_ARGS.contains(&"-NonInteractive"));
        assert!(DIALOG_ARGS.contains(&"-STA"));
        assert!(DIALOG_ARGS.contains(&"-Command"));
        assert_eq!(*DIALOG_ARGS.last().unwrap(), dialog_script());
        assert!(dialog_script().contains("$env:SQLAUDIT_PICK_TITLE"));
        assert!(dialog_script().contains("*.pem;*.crt;*.cer;*.key"));
    }

    #[test]
    fn apply_pick_preserves_field_on_cancel_or_error() {
        assert_eq!(apply_pick("old.pem", Ok(None)), Ok("old.pem".to_string()));
        assert_eq!(
            apply_pick("old.pem", Ok(Some("  ".to_string()))),
            Ok("old.pem".to_string())
        );
        assert_eq!(
            apply_pick("old.pem", Ok(Some("C:\\new.pem".to_string()))),
            Ok("C:\\new.pem".to_string())
        );
        assert_eq!(
            apply_pick("old.pem", Err("picker failed".to_string())),
            Err("picker failed".to_string())
        );
    }
}
