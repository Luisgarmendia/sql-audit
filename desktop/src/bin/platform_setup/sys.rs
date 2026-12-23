//! Windows integration: user token ACL, Start Menu shortcut, Add/Remove Programs, launching.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::log;
use crate::plan;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn appdata_dir() -> Result<PathBuf, String> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "APPDATA is not set; cannot locate the user profile".to_string())
}

#[cfg(windows)]
fn output_text(output: &std::process::Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !err.is_empty() {
        if !text.is_empty() {
            text.push_str(" | ");
        }
        text.push_str(&err);
    }
    text
}

#[cfg(windows)]
fn current_user() -> Result<String, String> {
    let user = std::env::var("USERNAME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let domain = std::env::var("USERDOMAIN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if let (Some(domain), Some(user)) = (&domain, &user) {
        return Ok(format!("{domain}\\{user}"));
    }
    if let Some(user) = user {
        return Ok(user);
    }
    let output = Command::new("whoami.exe")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("cannot determine the current user: {e}"))?;
    let user = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if output.status.success() && !user.is_empty() {
        Ok(user)
    } else {
        Err("cannot determine the current user for the token ACL".to_string())
    }
}

/// Restricts `token` to the current user, Administrators and SYSTEM (inheritance removed).
#[cfg(windows)]
pub fn restrict_token_acl(token: &Path) -> Result<(), String> {
    let user = current_user()?;
    let args = plan::icacls_args(token, &user);
    let output = run_capture("icacls.exe", &args)?;
    if !output.status.success() {
        let msg = format!(
            "icacls.exe failed on {} (exit code {}): {}",
            token.display(),
            output.status.code().unwrap_or(-1),
            output_text(&output)
        );
        log::fail(&msg);
        return Err(msg);
    }
    log::ok(format!("restricted token ACL on {}", token.display()));
    Ok(())
}

#[cfg(not(windows))]
pub fn restrict_token_acl(_token: &Path) -> Result<(), String> {
    Ok(())
}

/// Creates the Start Menu shortcut via PowerShell WScript.Shell and verifies it exists.
#[cfg(windows)]
pub fn create_shortcut(lnk: &Path, target: &Path) -> Result<(), String> {
    if let Some(parent) = lnk.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let script = plan::shortcut_script(lnk, target);
    let args = vec![
        "-NoProfile".to_string(),
        "-NonInteractive".to_string(),
        "-ExecutionPolicy".to_string(),
        "Bypass".to_string(),
        "-Command".to_string(),
        script,
    ];
    let output = run_capture("powershell.exe", &args)?;
    if !output.status.success() {
        let msg = format!(
            "cannot create Start Menu shortcut {} (exit code {}): {}",
            lnk.display(),
            output.status.code().unwrap_or(-1),
            output_text(&output)
        );
        log::fail(&msg);
        return Err(msg);
    }
    if !lnk.is_file() {
        let msg = format!("Start Menu shortcut was not created at {}", lnk.display());
        log::fail(&msg);
        return Err(msg);
    }
    log::ok(format!("Start Menu shortcut verified at {}", lnk.display()));
    Ok(())
}

#[cfg(not(windows))]
pub fn create_shortcut(lnk: &Path, _target: &Path) -> Result<(), String> {
    Err(format!(
        "cannot create Start Menu shortcut {} on this platform",
        lnk.display()
    ))
}

#[cfg(windows)]
mod registry {
    use super::*;
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteKeyW, RegDeleteTreeW, RegOpenKeyExW,
        RegQueryValueExW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_DWORD,
        REG_EXPAND_SZ, REG_SZ,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(crate) fn register_uninstall_entry_at(
        hive: HKEY,
        subkey: &str,
        install_dir: &Path,
        version: &str,
    ) -> Result<(), String> {
        let sub = wide(subkey);
        let mut key: HKEY = std::ptr::null_mut();
        let mut disposition = 0u32;
        // SAFETY: local buffers outlive the calls; key is closed below.
        let rc = unsafe {
            RegCreateKeyExW(
                hive,
                sub.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_WRITE,
                std::ptr::null(),
                &mut key,
                &mut disposition,
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(format!(
                "cannot create registry key {subkey} (Windows error {rc})"
            ));
        }
        let mut result = Ok(());
        for (name, value) in plan::uninstall_values(install_dir, version) {
            let name_w = wide(name);
            let (kind, data, display): (u32, Vec<u8>, String) = match value {
                plan::RegValue::Str(s) => {
                    let words: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
                    let mut bytes = Vec::with_capacity(words.len() * 2);
                    for word in words {
                        bytes.extend_from_slice(&word.to_le_bytes());
                    }
                    (REG_SZ, bytes, format!("\"{s}\""))
                }
                plan::RegValue::Dword(d) => (REG_DWORD, d.to_le_bytes().to_vec(), d.to_string()),
            };
            crate::log::info(format!("ARP value {name} = {display}"));
            // SAFETY: `data` is a valid local buffer for the duration of the call.
            let rc = unsafe {
                RegSetValueExW(
                    key,
                    name_w.as_ptr(),
                    0,
                    kind,
                    data.as_ptr(),
                    data.len() as u32,
                )
            };
            if rc != ERROR_SUCCESS {
                let msg = format!("cannot write registry value {name} (Windows error {rc})");
                crate::log::fail(&msg);
                result = Err(msg);
                break;
            }
            crate::log::ok(format!("wrote ARP value {name}"));
        }
        // SAFETY: key was returned by RegCreateKeyExW.
        unsafe {
            RegCloseKey(key);
        }
        result
    }

    pub(crate) fn unregister_uninstall_entry_at(hive: HKEY, subkey: &str) -> Result<(), String> {
        let sub = wide(subkey);
        crate::log::info(format!("deleting registry key {subkey}"));
        // SAFETY: `sub` is a valid NUL-terminated UTF-16 string.
        let rc = unsafe { RegDeleteTreeW(hive, sub.as_ptr()) };
        if rc == ERROR_FILE_NOT_FOUND {
            crate::log::info(format!("registry key {subkey} already absent"));
            return Ok(());
        }
        if rc != ERROR_SUCCESS {
            let msg = format!("cannot remove registry key {subkey} (Windows error {rc})");
            crate::log::fail(&msg);
            return Err(msg);
        }
        // SAFETY: `sub` is valid; the key may already have been removed by RegDeleteTreeW.
        let rc = unsafe { RegDeleteKeyW(hive, sub.as_ptr()) };
        if rc != ERROR_SUCCESS && rc != ERROR_FILE_NOT_FOUND {
            let msg = format!("cannot remove registry key {subkey} (Windows error {rc})");
            crate::log::fail(&msg);
            return Err(msg);
        }
        crate::log::ok(format!("deleted registry key {subkey}"));
        Ok(())
    }

    pub(crate) fn service_image_path() -> Result<Option<String>, String> {
        let subkey = format!(r"SYSTEM\CurrentControlSet\Services\{}", plan::SERVICE_NAME);
        let sub = wide(&subkey);
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: local NUL-terminated UTF-16 string and out pointer.
        let rc = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub.as_ptr(), 0, KEY_READ, &mut key) };
        if rc == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if rc != ERROR_SUCCESS {
            return Err(format!(
                "cannot open service registry key {subkey} (Windows error {rc})"
            ));
        }
        let value_name = wide("ImagePath");
        let mut kind = 0u32;
        let mut data = vec![0u8; 65536];
        let mut len = data.len() as u32;
        // SAFETY: buffer is valid for len bytes and key is open.
        let rc = unsafe {
            RegQueryValueExW(
                key,
                value_name.as_ptr(),
                std::ptr::null(),
                &mut kind,
                data.as_mut_ptr(),
                &mut len,
            )
        };
        // SAFETY: key was returned by RegOpenKeyExW.
        unsafe {
            RegCloseKey(key);
        }
        if rc != ERROR_SUCCESS {
            return Err(format!(
                "cannot read ImagePath of service {} (Windows error {rc})",
                plan::SERVICE_NAME
            ));
        }
        if kind != REG_SZ && kind != REG_EXPAND_SZ {
            return Err(format!(
                "ImagePath of service {} is not a string (registry type {kind})",
                plan::SERVICE_NAME
            ));
        }
        if len as usize > data.len() {
            return Err(format!(
                "ImagePath of service {} is too long",
                plan::SERVICE_NAME
            ));
        }
        let bytes = &data[..len as usize];
        let words: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        let text = String::from_utf16_lossy(&words);
        Ok(Some(text.trim_end_matches('\0').to_string()))
    }

    pub fn register_uninstall_entry(install_dir: &Path) -> Result<(), String> {
        crate::log::info(format!(
            "writing Add/Remove Programs entry for {}",
            install_dir.display()
        ));
        register_uninstall_entry_at(
            HKEY_LOCAL_MACHINE,
            plan::REG_SUBKEY,
            install_dir,
            plan::VERSION,
        )
    }

    pub fn unregister_uninstall_entry() -> Result<(), String> {
        crate::log::info(format!(
            "removing Add/Remove Programs entry HKLM\\{}",
            plan::REG_SUBKEY
        ));
        unregister_uninstall_entry_at(HKEY_LOCAL_MACHINE, plan::REG_SUBKEY)
    }
}

/// Rewrites the machine `Path` value with `edit` (same value type) and tells running
/// programs, so new terminals see it.
#[cfg(windows)]
fn edit_machine_path(edit: impl Fn(&[u8]) -> Option<Vec<u8>>) -> Result<(), String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE,
        KEY_READ, KEY_WRITE, REG_EXPAND_SZ, REG_SZ,
    };
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
    let subkey = wide(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment");
    let name = wide("Path");
    let mut key: HKEY = std::ptr::null_mut();
    // SAFETY: NUL-terminated strings and a local out pointer.
    let rc = unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            0,
            KEY_READ | KEY_WRITE,
            &mut key,
        )
    };
    if rc != ERROR_SUCCESS {
        return Err(format!(
            "cannot open the machine environment (Windows error {rc})"
        ));
    }
    let result = (|| {
        let (mut kind, mut len) = (0u32, 0u32);
        // SAFETY: a null buffer asks for the size only.
        let rc = unsafe {
            RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null(),
                &mut kind,
                std::ptr::null_mut(),
                &mut len,
            )
        };
        if rc != ERROR_SUCCESS || (kind != REG_SZ && kind != REG_EXPAND_SZ) {
            return Err(format!(
                "cannot read the machine Path (Windows error {rc}, type {kind})"
            ));
        }
        let mut data = vec![0u8; len as usize];
        // SAFETY: the buffer holds len bytes.
        let rc = unsafe {
            RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null(),
                &mut kind,
                data.as_mut_ptr(),
                &mut len,
            )
        };
        if rc != ERROR_SUCCESS {
            return Err(format!("cannot read the machine Path (Windows error {rc})"));
        }
        let Some(new) = edit(&data[..len as usize]) else {
            return Ok(false);
        };
        // SAFETY: the buffer is valid for its length.
        let rc =
            unsafe { RegSetValueExW(key, name.as_ptr(), 0, kind, new.as_ptr(), new.len() as u32) };
        if rc != ERROR_SUCCESS {
            return Err(format!(
                "cannot write the machine Path (Windows error {rc})"
            ));
        }
        Ok(true)
    })();
    // SAFETY: key was returned by RegOpenKeyExW.
    unsafe {
        RegCloseKey(key);
    }
    if result? {
        // Removing a variable that does not exist only broadcasts WM_SETTINGCHANGE.
        let script =
            "[Environment]::SetEnvironmentVariable('SQLAUDIT_PATH_REFRESH',$null,'Machine')";
        let args = ["-NoProfile", "-NonInteractive", "-Command", script].map(String::from);
        let _ = run_capture("powershell.exe", &args);
    }
    Ok(())
}

#[cfg(windows)]
pub fn add_to_machine_path(dir: &str) -> Result<(), String> {
    edit_machine_path(|data| crate::path_entry::path_with(data, dir))
}

#[cfg(windows)]
pub fn remove_from_machine_path(dir: &str) -> Result<(), String> {
    edit_machine_path(|data| crate::path_entry::path_without(data, dir))
}

#[cfg(not(windows))]
pub fn add_to_machine_path(_dir: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(not(windows))]
pub fn remove_from_machine_path(_dir: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
pub fn register_uninstall_entry(install_dir: &Path) -> Result<(), String> {
    let result = registry::register_uninstall_entry(install_dir);
    if let Err(e) = &result {
        crate::log::fail(format!("Add/Remove Programs entry failed: {e}"));
    } else {
        crate::log::ok(format!(
            "Add/Remove Programs entry written to HKLM\\{}",
            plan::REG_SUBKEY
        ));
    }
    result
}

#[cfg(windows)]
pub fn unregister_uninstall_entry() -> Result<(), String> {
    let result = registry::unregister_uninstall_entry();
    if let Err(e) = &result {
        crate::log::fail(format!("removing Add/Remove Programs entry failed: {e}"));
    } else {
        crate::log::ok(format!(
            "Add/Remove Programs entry removed from HKLM\\{}",
            plan::REG_SUBKEY
        ));
    }
    result
}

#[cfg(not(windows))]
pub fn register_uninstall_entry(_install_dir: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(not(windows))]
pub fn unregister_uninstall_entry() -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
fn log_capture_output(program: &str, output: &std::process::Output) {
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        log::out(line);
    }
    for line in String::from_utf8_lossy(&output.stderr).lines() {
        log::out_stderr(line);
    }
    let code = output
        .status
        .code()
        .map(|c| c.to_string())
        .unwrap_or_else(|| "?".to_string());
    if output.status.success() {
        log::ok(format!("{program} exited with code {code}"));
    } else {
        log::fail(format!("{program} exited with code {code}"));
    }
}

#[cfg(windows)]
fn run_capture(program: &str, args: &[String]) -> Result<std::process::Output, String> {
    log::command(program, args, None);
    let output = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match output {
        Ok(output) => {
            log_capture_output(program, &output);
            Ok(output)
        }
        Err(e) => {
            let msg = format!("cannot start {program}: {e}");
            log::fail(&msg);
            Err(msg)
        }
    }
}

/// Returns the service status when SqlAuditPlatformControl exists.
#[cfg(windows)]
pub fn query_service_status() -> Result<Option<plan::ServiceStatus>, String> {
    let Some(bin_path) = registry::service_image_path()? else {
        log::info(format!(
            "service {} registry key not found",
            plan::SERVICE_NAME
        ));
        return Ok(None);
    };
    log::info(format!("service image path: {bin_path}"));
    let args = vec!["query".to_string(), plan::SERVICE_NAME.to_string()];
    let output = run_capture("sc.exe", &args)?;
    if !output.status.success() {
        let msg = format!(
            "cannot query service {} (exit code {}): {}",
            plan::SERVICE_NAME,
            output.status.code().unwrap_or(-1),
            output_text(&output)
        );
        log::fail(&msg);
        return Err(msg);
    }
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.stderr.is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    let state = plan::parse_sc_state(&text).ok_or_else(|| {
        let msg = format!(
            "cannot determine the state of service {}: {}",
            plan::SERVICE_NAME,
            text.trim()
        );
        log::fail(&msg);
        msg
    })?;
    log::info(format!("service state code: {state}"));
    Ok(Some(plan::ServiceStatus { bin_path, state }))
}

#[cfg(windows)]
pub fn stop_service() -> Result<(), String> {
    let args = vec!["stop".to_string(), plan::SERVICE_NAME.to_string()];
    let output = run_capture("sc.exe", &args)?;
    if output.status.success() || output.status.code() == Some(1062) {
        log::ok(format!("service {} stop accepted", plan::SERVICE_NAME));
        return Ok(());
    }
    let msg = format!(
        "cannot stop service {} (exit code {}): {}",
        plan::SERVICE_NAME,
        output.status.code().unwrap_or(-1),
        output_text(&output)
    );
    log::fail(&msg);
    Err(msg)
}

/// True while a sql-audit-desktop.exe process is listed.
#[cfg(windows)]
pub fn desktop_running() -> Result<bool, String> {
    let listing_args = vec![
        "/FI".to_string(),
        "IMAGENAME eq sql-audit-desktop.exe".to_string(),
        "/FO".to_string(),
        "CSV".to_string(),
        "/NH".to_string(),
    ];
    let listing = run_capture("tasklist.exe", &listing_args)?;
    if !listing.status.success() {
        let msg = format!(
            "cannot list processes with tasklist.exe (exit code {}): {}",
            listing.status.code().unwrap_or(-1),
            output_text(&listing)
        );
        log::fail(&msg);
        return Err(msg);
    }
    let text = String::from_utf8_lossy(&listing.stdout);
    Ok(plan::tasklist_has_desktop_process(&text))
}

/// Starts the control plane service again (used to restore the previous state).
#[cfg(windows)]
pub fn start_service() -> Result<(), String> {
    let args = vec!["start".to_string(), plan::SERVICE_NAME.to_string()];
    let output = run_capture("sc.exe", &args)?;
    if output.status.success() || output.status.code() == Some(1056) {
        log::ok(format!("service {} start accepted", plan::SERVICE_NAME));
        return Ok(());
    }
    let msg = format!(
        "cannot start service {} (exit code {}): {}",
        plan::SERVICE_NAME,
        output.status.code().unwrap_or(-1),
        output_text(&output)
    );
    log::fail(&msg);
    Err(msg)
}

/// Terminates a running sql-audit-desktop.exe; returns true when one was closed.
#[cfg(windows)]
pub fn terminate_desktop() -> Result<bool, String> {
    if !desktop_running()? {
        log::info("no running sql-audit-desktop.exe process found");
        return Ok(false);
    }
    let kill = run_capture("taskkill.exe", &plan::taskkill_args())?;
    if !kill.status.success() {
        let msg = format!(
            "cannot terminate running sql-audit-desktop.exe (taskkill exit code {}): {}",
            kill.status.code().unwrap_or(-1),
            output_text(&kill)
        );
        log::fail(&msg);
        return Err(msg);
    }
    Ok(true)
}

#[cfg(not(windows))]
pub fn query_service_status() -> Result<Option<plan::ServiceStatus>, String> {
    Ok(None)
}

#[cfg(not(windows))]
pub fn stop_service() -> Result<(), String> {
    Ok(())
}

#[cfg(not(windows))]
pub fn desktop_running() -> Result<bool, String> {
    Ok(false)
}

#[cfg(not(windows))]
pub fn start_service() -> Result<(), String> {
    Ok(())
}

#[cfg(not(windows))]
pub fn terminate_desktop() -> Result<bool, String> {
    Ok(false)
}

/// Starts the installed desktop console detached from this setup process.
pub fn launch_desktop(exe: &Path, workdir: &Path) -> Result<(), String> {
    if !exe.is_file() {
        let msg = format!("desktop console not found at {}", exe.display());
        log::fail(&msg);
        return Err(msg);
    }
    log::command(&exe.display().to_string(), &[], Some(workdir));
    let mut cmd = Command::new(exe);
    cmd.current_dir(workdir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    match cmd.spawn() {
        Ok(_) => {
            log::ok(format!(
                "started desktop console {} (detached)",
                exe.display()
            ));
            Ok(())
        }
        Err(e) => {
            let msg = format!("cannot launch {}: {e}", exe.display());
            log::fail(&msg);
            Err(msg)
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::HKEY_CURRENT_USER;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "sqlaudit-platform-setup-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn applies_icacls_to_token_file() {
        let dir = temp_dir("acl");
        let token = dir.join("admin.token");
        std::fs::write(&token, "secret").unwrap();
        let result = restrict_token_acl(&token);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn creates_and_verifies_start_menu_shortcut() {
        let dir = temp_dir("lnk");
        let target = dir.join("sql-audit-desktop.exe");
        std::fs::write(&target, b"stub").unwrap();
        let lnk = dir.join("SQL Audit Platform.lnk");
        let result = create_shortcut(&lnk, &target);
        let exists = lnk.is_file();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(result.is_ok(), "{result:?}");
        assert!(exists, "shortcut file was not created");
    }

    #[test]
    fn registry_round_trip_writes_and_removes_uninstall_values() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let subkey = format!(
            r"Software\SQL Audit Platform Setup Test\Uninstall\SqlAuditPlatform-{}-{nanos}",
            std::process::id()
        );
        let install_dir = Path::new(r"C:\Program Files\SQL Audit Platform\platform");

        let write =
            registry::register_uninstall_entry_at(HKEY_CURRENT_USER, &subkey, install_dir, "9.9.9");
        // Verify through an independent API (reg.exe query) before deleting.
        let query = |name: &str| {
            Command::new("reg.exe")
                .args(["query", &format!(r"HKCU\{subkey}"), "/v", name])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .creation_flags(CREATE_NO_WINDOW)
                .output()
        };
        let before = query("UninstallString");
        let delete = registry::unregister_uninstall_entry_at(HKEY_CURRENT_USER, &subkey);
        let after = query("UninstallString");
        let _ = registry::unregister_uninstall_entry_at(HKEY_CURRENT_USER, &subkey);

        assert!(write.is_ok(), "{write:?}");
        let before = before.unwrap();
        assert!(before.status.success(), "reg query before delete failed");
        let text = String::from_utf8_lossy(&before.stdout);
        assert!(
            text.contains(
                r#""C:\Program Files\SQL Audit Platform\platform\sqlaudit-platform-setup.exe" /uninstall"#
            ),
            "UninstallString missing: {text}"
        );
        assert!(delete.is_ok(), "{delete:?}");
        let after = after.unwrap();
        assert!(
            !after.status.success(),
            "registry key still exists after unregister"
        );
    }
}
