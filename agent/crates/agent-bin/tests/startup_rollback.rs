//! End-to-end tests of the early startup rollback (S2).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn agent_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_agent-bin"))
}

/// Temp directory with an explicit private ACL so inherited host entries cannot make
/// the agent data directory writable by other principals.
fn private_tempdir() -> tempfile::TempDir {
    // ProgramData's ancestors are limited to trusted principals on Windows, unlike a
    // user profile temp folder that may inherit grants to other accounts.
    #[cfg(windows)]
    let base = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    #[cfg(not(windows))]
    let base = std::env::temp_dir();
    let dir = tempfile::Builder::new()
        .prefix("sqlaudit-agent-test-")
        .tempdir_in(base)
        .expect("temp dir");
    harden_dir(dir.path());
    dir
}

#[cfg(windows)]
fn current_user_sid() -> &'static str {
    static SID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SID.get_or_init(|| {
        let system = std::env::var_os("SystemRoot").expect("SystemRoot is set");
        let powershell =
            PathBuf::from(system).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let out = Command::new(powershell)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Security.Principal.WindowsIdentity]::GetCurrent().User.Value",
            ])
            .output()
            .expect("query current user SID");
        assert!(
            out.status.success(),
            "powershell failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let sid = String::from_utf8(out.stdout)
            .expect("SID is UTF-8")
            .trim()
            .to_string();
        assert!(sid.starts_with("S-1-"), "unexpected SID: {sid}");
        sid
    })
}

#[cfg(windows)]
fn harden_dir(path: &Path) {
    let system = std::env::var_os("SystemRoot").expect("SystemRoot is set");
    let icacls = PathBuf::from(system).join(r"System32\icacls.exe");
    let grants = [
        format!("*{}:(OI)(CI)F", current_user_sid()),
        "*S-1-5-18:(OI)(CI)F".to_string(),
        "*S-1-5-32-544:(OI)(CI)F".to_string(),
    ];
    let out = Command::new(icacls)
        .arg(path)
        .args(["/inheritance:r", "/grant:r"])
        .args(grants)
        .output()
        .expect("run icacls");
    assert!(
        out.status.success(),
        "icacls failed on {}: {}{}",
        path.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[cfg(not(windows))]
fn harden_dir(_path: &Path) {}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn copied_exe(root: &Path) -> PathBuf {
    let name = agent_bin()
        .file_name()
        .expect("binary has a file name")
        .to_os_string();
    let exe = root.join(name);
    fs::copy(agent_bin(), &exe).expect("copy agent binary");
    exe
}

fn make_previous(exe: &Path) {
    // The restored binary only needs to be a distinct file that rollback can rename into place.
    fs::write(suffixed(exe, ".previous"), b"previous-version").expect("write .previous");
}

fn write_pending(staging: &Path, attempts: u64) {
    fs::create_dir_all(staging).expect("create staging dir");
    let pending = format!(
        "{{\"from\":\"0.0.0-old\",\"to\":\"{}\",\"attempts\":{attempts}}}",
        agent_core::VERSION
    );
    fs::write(staging.join("pending.json"), pending).expect("write pending.json");
}

fn run_exe(exe: &Path, args: &[&str]) -> (std::process::ExitStatus, String) {
    let dir = private_tempdir();
    let stderr_path = dir.path().join("stderr.txt");
    let stderr = fs::File::create(&stderr_path).expect("create stderr file");
    let mut child = Command::new(exe)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn agent");
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait for agent") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("agent did not exit in time");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let text = fs::read_to_string(&stderr_path).unwrap_or_default();
    (status, text)
}

fn wait_for_file(path: &Path, child: &mut Child, stderr_path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if path.exists() {
            return;
        }
        if let Some(status) = child.try_wait().expect("wait for agent") {
            let text = fs::read_to_string(stderr_path).unwrap_or_default();
            panic!("agent exited early ({status}): {text}");
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("buffer {} was not created in time", path.display());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn assert_rolled_back(exe: &Path, staging: &Path, status: std::process::ExitStatus, stderr: &str) {
    assert!(
        !status.success(),
        "agent should fail invalid/unreadable config"
    );
    assert!(
        stderr.contains("invalid configuration"),
        "the foreground guard blocks exit, so the process must continue to config load: {stderr}"
    );
    let bytes = fs::read(exe).expect("read executable after rollback");
    assert!(
        bytes == b"previous-version",
        "the previous binary must replace the new one even though config loading fails (got {} bytes)",
        bytes.len()
    );
    assert!(
        suffixed(exe, ".failed").exists(),
        "the rolled-back binary must be kept as .failed"
    );
    assert!(
        !staging.join("pending.json").exists(),
        "rollback must remove pending.json"
    );
    let rejected = fs::read_to_string(staging.join("rejected.json")).expect("rejected.json");
    assert!(
        rejected.contains(agent_core::VERSION),
        "the rolled-back version must be recorded as rejected: {rejected}"
    );
}

#[test]
fn invalid_config_still_rolls_back_using_the_configured_buffer_dir() {
    let dir = private_tempdir();
    let root = dir.path();
    let exe = copied_exe(root);
    make_previous(&exe);
    let data_dir = root.join("custom");
    let staging = data_dir.join("agent-update");
    write_pending(&staging, 3);
    let buffer = data_dir.join("audit-buffer.dat");
    let conf = root.join("agent.conf");
    fs::write(
        &conf,
        format!(
            "BUFFER_PATH={}\nCONTROLD_ADDR=http://bad\n",
            buffer.display()
        ),
    )
    .expect("write invalid config");

    let (status, stderr) = run_exe(&exe, &["--config", conf.to_str().unwrap()]);
    assert_rolled_back(&exe, &staging, status, &stderr);
}

#[test]
fn unreadable_config_falls_back_to_its_default_buffer_dir_and_rolls_back() {
    let dir = private_tempdir();
    let root = dir.path();
    let exe = copied_exe(root);
    make_previous(&exe);
    let conf_dir = root.join("missing");
    let staging = conf_dir.join("agent-update");
    write_pending(&staging, 3);
    let conf = conf_dir.join("agent.conf");

    let (status, stderr) = run_exe(&exe, &["--config", conf.to_str().unwrap()]);
    assert_rolled_back(&exe, &staging, status, &stderr);
}

#[test]
fn a_pending_update_is_counted_once_per_process_start() {
    let dir = private_tempdir();
    let root = dir.path();
    let exe = copied_exe(root);
    let staging = root.join("agent-update");
    write_pending(&staging, 0);
    let buffer = root.join("audit-buffer.dat");
    let conf = root.join("agent.conf");
    fs::write(
        &conf,
        format!(
            "BUFFER_PATH={}\nCONTROLD_ADDR=https://127.0.0.1:1\nSOURCE=mock\nINSTANCE_ID=test\n",
            buffer.display()
        ),
    )
    .expect("write config");
    let stderr_path = root.join("child-stderr.txt");
    let stderr = fs::File::create(&stderr_path).expect("create stderr");
    let mut child = Command::new(&exe)
        .args(["--config", conf.to_str().unwrap()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn agent");

    wait_for_file(&buffer, &mut child, &stderr_path);
    // Give a wrongly duplicated on_start a moment to write its second increment.
    std::thread::sleep(Duration::from_millis(100));
    let _ = child.kill();
    let _ = child.wait();

    let pending = fs::read_to_string(staging.join("pending.json")).expect("pending.json");
    assert!(
        pending.contains("\"attempts\":1"),
        "startup rollback must count only one start per process: {pending}"
    );
}
