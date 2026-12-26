//! End-to-end tests of the early startup rollback (S2).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn agent_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_agent-bin"))
}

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
    let dir = tempfile::tempdir().expect("temp dir for stderr");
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
    let dir = tempfile::tempdir().expect("temp dir");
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
    let dir = tempfile::tempdir().expect("temp dir");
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
    let dir = tempfile::tempdir().expect("temp dir");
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
