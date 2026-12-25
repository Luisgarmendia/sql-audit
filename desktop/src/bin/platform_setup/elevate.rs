//! Windows: relaunch elevated (UAC prompt) when not already an administrator.
//!
//! A `requireAdministrator` manifest cannot be linked into this bin: gpui already
//! embeds its own application manifest (resource id 1) into every binary of the
//! package, and a second one fails the link. Relaunching with the `runas` verb
//! gives the same double-click → UAC behaviour.

/// Returns `Some(exit_code)` when an elevated copy ran in our place and the
/// caller must exit; `None` when this process should continue.
#[cfg(windows)]
pub fn relaunch_if_needed(args: &[String]) -> Option<i32> {
    // Test/dev knob: lets the pipeline run against a fake payload without a UAC prompt.
    if std::env::var_os("SQLAUDIT_SETUP_NO_ELEVATE").is_some() {
        return None;
    }
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject, INFINITE,
    };
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    // SAFETY: plain Win32 calls on locally owned buffers and handles.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) != 0 {
            let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
            let mut ret = 0u32;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                &mut elevation as *mut _ as *mut _,
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret,
            );
            CloseHandle(token);
            if ok != 0 && elevation.TokenIsElevated != 0 {
                return None;
            }
        }
        let exe = std::env::current_exe().ok()?;
        // Values (possibly passwords) never travel on the command line: they go
        // through a private temp file that the elevated copy reads and deletes.
        let mut handoff_file = None;
        let params = if args.is_empty() {
            String::new()
        } else {
            match crate::handoff::write(&std::env::temp_dir(), args) {
                Ok(path) => {
                    let param = crate::handoff::quote_arg(&format!(
                        "{}{}",
                        crate::handoff::FLAG,
                        path.display()
                    ));
                    handoff_file = Some(path);
                    param
                }
                Err(e) => {
                    // Never fall back to the command line: it would expose the values.
                    crate::log::fail(sql_audit_desktop::i18n::t_fmt(
                        "platform_setup.elevate.handoff_failed",
                        &[("error", &e.to_string())],
                    ));
                    return None;
                }
            }
        };
        let verb = wide("runas");
        let file = wide(&exe.display().to_string());
        let params = wide(&params);
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = 1;
        if ShellExecuteExW(&mut info) == 0 || info.hProcess.is_null() {
            // UAC declined or unavailable: continue unelevated; the setup
            // reports the missing privilege itself.
            if let Some(path) = &handoff_file {
                let _ = std::fs::remove_file(path);
            }
            return None;
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        if let Some(path) = &handoff_file {
            // Normally already deleted by the child; covers a child that died early.
            let _ = std::fs::remove_file(path);
        }
        Some(code as i32)
    }
}

#[cfg(not(windows))]
pub fn relaunch_if_needed(_args: &[String]) -> Option<i32> {
    None
}
