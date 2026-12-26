//! End-to-end tests of the Linux single-instance lock (S3).
#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn agent_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_agent-bin"))
}

fn conf_in(root: &Path) -> PathBuf {
    let conf = root.join("agent.conf");
    fs::write(
        &conf,
        format!(
            "BUFFER_PATH={}\nCONTROLD_ADDR=https://127.0.0.1:1\nSOURCE=mock\nINSTANCE_ID=lock-test\n",
            root.join("audit-buffer.dat").display()
        ),
    )
    .expect("write config");
    conf
}

fn spawn_agent(args: &[&str], stderr_path: &Path) -> Child {
    let stderr = fs::File::create(stderr_path).expect("create stderr");
    Command::new(agent_bin())
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn agent")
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

fn wait_exit(child: &mut Child, timeout: Duration) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait().expect("wait for child") {
            return Some(status);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn second_agent_fails_fast_and_management_commands_still_run() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let conf = conf_in(root);
    let conf = conf.to_str().unwrap();
    let buffer = root.join("audit-buffer.dat");
    let first_stderr = root.join("first.stderr");
    let mut first = spawn_agent(&["--lang", "en", "--config", conf], &first_stderr);
    wait_for_file(&buffer, &mut first, &first_stderr);

    // A second foreground run fails before opening the buffer or connecting.
    let second_stderr = root.join("second.stderr");
    let mut second = spawn_agent(&["--lang", "en", "--config", conf], &second_stderr);
    let status = wait_exit(&mut second, Duration::from_secs(5))
        .expect("second foreground run must fail fast");
    assert!(!status.success());
    let text = fs::read_to_string(&second_stderr).unwrap_or_default();
    assert!(
        text.contains("already running"),
        "second foreground run must report the localized lock conflict: {text}"
    );

    // The systemd service entry point shares the same pipeline lock.
    let service_stderr = root.join("service.stderr");
    let mut service = spawn_agent(
        &["--lang", "en", "service", "--config", conf],
        &service_stderr,
    );
    let status = wait_exit(&mut service, Duration::from_secs(5))
        .expect("service run must fail fast while the agent is running");
    assert!(!status.success());
    let text = fs::read_to_string(&service_stderr).unwrap_or_default();
    assert!(
        text.contains("already running"),
        "service path must report the localized lock conflict: {text}"
    );

    // A management command is not blocked by the running pipeline.
    let check_stderr = root.join("check.stderr");
    let check_out = fs::File::create(root.join("check.stdout")).expect("create stdout");
    let check_err = fs::File::create(&check_stderr).expect("create stderr");
    let mut check = Command::new(agent_bin())
        .args(["--lang", "en", "--check", "--config", conf])
        .stdin(Stdio::null())
        .stdout(Stdio::from(check_out))
        .stderr(Stdio::from(check_err))
        .spawn()
        .expect("spawn check");
    assert!(
        wait_exit(&mut check, Duration::from_secs(20)).is_some(),
        "check must finish while the agent runs"
    );
    let check_text = format!(
        "{}{}",
        fs::read_to_string(root.join("check.stdout")).unwrap_or_default(),
        fs::read_to_string(&check_stderr).unwrap_or_default()
    );
    assert!(
        check_text.contains("SQL Audit agent check") && !check_text.contains("already running"),
        "check must not be blocked by the instance lock: {check_text}"
    );

    let _ = first.kill();
    let _ = first.wait();

    // The OS releases the socket lock when the holder exits.
    let third_stderr = root.join("third.stderr");
    let mut third = spawn_agent(&["--lang", "en", "--config", conf], &third_stderr);
    assert!(
        wait_exit(&mut third, Duration::from_millis(400)).is_none(),
        "a new agent must start after the previous holder exited: {}",
        fs::read_to_string(&third_stderr).unwrap_or_default()
    );
    let _ = third.kill();
    let _ = third.wait();
}
