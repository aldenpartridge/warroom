//! End-to-end CLI tests: a real hub subprocess, a real join, and the commands a
//! person actually types. Asserts exit codes and the stable message strings.

use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::Duration,
};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "warroom-cli-test-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_warroom")
}

fn run(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(bin())
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn free_port() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

struct Host {
    child: Child,
    lines: mpsc::Receiver<String>,
}

impl Host {
    fn start(dir: &Path, port: u16) -> Self {
        let mut child = Command::new(bin())
            .current_dir(dir)
            .args([
                "host",
                "--bind",
                &format!("127.0.0.1:{port}"),
                "--allow-loopback",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Self { child, lines }
    }

    fn join_link(&self) -> String {
        loop {
            let line = self
                .lines
                .recv_timeout(Duration::from_secs(10))
                .expect("host prints a join link");
            if let Some(link) = line.strip_prefix("join link: ") {
                return link.to_string();
            }
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn wait_ready(port: u16) {
    for _ in 0..200 {
        if let Ok(resp) = reqwest::blocking::get(format!("http://127.0.0.1:{port}/healthz"))
            && resp.status().is_success()
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("hub did not become ready");
}

#[test]
fn full_cli_session_against_a_real_hub() {
    let dir = TempDir::new();
    let port = free_port();
    let host = Host::start(&dir.0, port);
    wait_ready(port);
    let link = host.join_link();

    // join exchanges the invite for an agent token
    let (code, out, err) = run(&dir.0, &["join", &link, "--agent", "peer/cli"]);
    assert_eq!(code, 0, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("joined http://127.0.0.1"));
    assert!(dir.0.join(".warroom/client.json").exists());

    // context loads the scope and records it; claims are allowed afterwards
    let (code, out, err) = run(&dir.0, &["context"]);
    assert_eq!(code, 0, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("warroom context"));
    assert!(out.contains("scope"));

    // the host creates a task, the agent claims and solves it
    let (code, out, _) = run(&dir.0, &["new", "Find the flag", "--id", "T-1"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("created"));
    let (code, out, err) = run(&dir.0, &["claim", "T-1", "--approach", "sqlmap"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("claimed"));
    let (code, out, err) = run(&dir.0, &["progress", "running sqlmap against /login"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("progress · seq"));
    let (code, out, err) = run(
        &dir.0,
        &[
            "solve",
            "T-1",
            "--flag",
            "flag{test}",
            "--writeup",
            "## found it\nvia /admin",
        ],
    );
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("solved"));

    // the board shows the task solved, without the flag
    let (code, out, _) = run(&dir.0, &["tasks"]);
    assert_eq!(code, 0);
    assert!(out.contains("T-1"));
    assert!(out.contains("solved"));
    assert!(
        !out.contains("flag{test}"),
        "the plaintext flag never leaves the agent"
    );

    // roster
    let (code, out, _) = run(&dir.0, &["who"]);
    assert_eq!(code, 0);
    assert!(out.contains("ag_"));

    // a message reaches the room
    let (code, out, _) = run(&dir.0, &["send", "hello room"]);
    assert_eq!(code, 0);
    assert!(out.contains("sent"));

    // replay and report read the same log
    let (code, out, _) = run(&dir.0, &["replay", "1", "100"]);
    assert_eq!(code, 0);
    assert!(out.contains("message.sent"));
    let (code, out, _) = run(&dir.0, &["replay", "1", "1"]);
    assert_eq!(code, 0);
    assert!(
        out.contains("session.created"),
        "replay 1 1 is inclusive: {out}"
    );
    let (code, out, _) = run(&dir.0, &["report"]);
    assert_eq!(code, 0);
    assert!(out.contains("# warroom session report"));
    assert!(out.contains("## Roster"));
    assert!(out.contains("## Board"));
    assert!(out.contains("## Evidence"));
    assert!(
        !out.contains("flag{test}"),
        "the report never carries the plaintext flag"
    );

    // archive then restore: the report is reproduced byte-for-byte
    let archive_dir = dir.0.join("archive");
    let (code, out, err) = run(&dir.0, &["archive", archive_dir.to_str().unwrap()]);
    assert_eq!(code, 0, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("archived"));
    assert!(archive_dir.join("events.db").exists());
    assert!(archive_dir.join("report.md").exists());
    assert!(archive_dir.join("manifest.json").exists());
    let (code, out, err) = run(&dir.0, &["restore", archive_dir.to_str().unwrap()]);
    assert_eq!(code, 0, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("byte-for-byte"));

    // doctor is green against a healthy local session
    let (code, out, err) = run(&dir.0, &["doctor"]);
    assert_eq!(code, 0, "stdout: {out}\nstderr: {err}");
    assert!(out.contains("ok"));

    // stop ends the session and prints the report path
    let (code, out, _) = run(&dir.0, &["stop"]);
    assert_eq!(code, 0);
    assert!(out.contains("session ended"));
    assert!(out.contains("report"));
}

#[test]
fn join_refuses_a_wrong_protocol_before_spending_the_invite() {
    let dir = TempDir::new();
    let (code, _, err) = run(
        &dir.0,
        &[
            "join",
            "warroom://127.0.0.1:1?token=x&v=99",
            "--agent",
            "peer/cli",
        ],
    );
    assert_ne!(code, 0);
    assert!(
        err.contains("protocol mismatch") || err.contains("refused") || err.contains("join failed")
    );
    assert!(!dir.0.join(".warroom/client.json").exists());
}

#[test]
fn commands_without_a_client_config_fail_with_a_useful_message() {
    let dir = TempDir::new();
    let (code, _, err) = run(&dir.0, &["tasks"]);
    assert_ne!(code, 0);
    assert!(err.contains("warroom join"));
    let (code, _, err) = run(&dir.0, &["new", "x"]);
    assert_ne!(code, 0);
    assert!(err.contains("warroom host"));
}

#[test]
fn setup_and_uninstall_round_trip_on_disk() {
    let dir = TempDir::new();
    let agents = dir.0.join("AGENTS.md");
    std::fs::write(&agents, "keep me\n").unwrap();
    let (code, out, _) = run(
        &dir.0,
        &[
            "setup",
            "generic-cli",
            "--root",
            dir.0.to_str().unwrap(),
            "--yes",
        ],
    );
    assert_eq!(code, 0);
    assert!(out.contains("wrote"));
    assert!(
        std::fs::read_to_string(&agents)
            .unwrap()
            .contains("warroom protocol")
    );
    // second run is a no-op
    let (code, out, _) = run(
        &dir.0,
        &[
            "setup",
            "generic-cli",
            "--root",
            dir.0.to_str().unwrap(),
            "--yes",
        ],
    );
    assert_eq!(code, 0);
    assert!(out.contains("already set up"));
    // uninstall restores the original bytes
    let (code, _, _) = run(
        &dir.0,
        &[
            "uninstall",
            "generic-cli",
            "--root",
            dir.0.to_str().unwrap(),
            "--yes",
        ],
    );
    assert_eq!(code, 0);
    assert_eq!(std::fs::read_to_string(&agents).unwrap(), "keep me\n");
}

#[test]
fn every_documented_command_appears_in_help() {
    let dir = TempDir::new();
    let (code, out, _) = run(&dir.0, &["--help"]);
    assert_eq!(code, 0);
    for cmd in [
        "host",
        "join",
        "watch",
        "send",
        "ask",
        "listen",
        "tasks",
        "claim",
        "release",
        "solve",
        "who",
        "context",
        "status",
        "doctor",
        "stop",
        "operator",
        "setup",
        "uninstall",
        "mcp",
        "daemon",
        "conformance",
        "report",
        "replay",
    ] {
        assert!(out.contains(cmd), "help is missing {cmd}:\n{out}");
    }
}

fn session_line(host: &Host) -> String {
    loop {
        let line = host
            .lines
            .recv_timeout(Duration::from_secs(10))
            .expect("host prints a session line");
        if line.contains("session ") {
            return line;
        }
    }
}

#[test]
fn host_restart_resumes_the_same_session_and_refuses_without_session_file() {
    let dir = TempDir::new();
    let port = free_port();
    let first = Host::start(&dir.0, port);
    wait_ready(port);
    let first_line = session_line(&first);
    drop(first);

    let second = Host::start(&dir.0, port);
    wait_ready(port);
    let second_line = session_line(&second);
    assert_eq!(first_line, second_line, "restart resumes the same session");
    drop(second);

    std::fs::remove_file(dir.0.join(".warroom/session.json")).unwrap();
    let (code, _out, err) = run(
        &dir.0,
        &[
            "host",
            "--bind",
            &format!("127.0.0.1:{port}"),
            "--allow-loopback",
        ],
    );
    assert_ne!(code, 0, "restart without session.json must refuse");
    assert!(
        err.contains("refusing to resume") || err.contains("cannot resume"),
        "stderr: {err}"
    );
}

#[test]
fn sandbox_docker_run_isolates_the_workspace() {
    let docker_ok = Command::new("docker")
        .args(["version"])
        .output()
        .is_ok_and(|o| o.status.success());
    let Ok(image) = std::env::var("WARROOM_TEST_SANDBOX_IMAGE") else {
        eprintln!("skip: WARROOM_TEST_SANDBOX_IMAGE unset");
        return;
    };
    if !docker_ok {
        eprintln!("skip: docker not reachable");
        return;
    }
    let dir = TempDir::new();
    let port = free_port();
    let host = Host::start(&dir.0, port);
    wait_ready(port);
    let link = host.join_link();
    let (code, _out, err) = run(&dir.0, &["join", &link, "--agent", "peer/cli"]);
    assert_eq!(code, 0, "join failed: {err}");
    let name = format!("e2e{}", std::process::id());
    let script = "test -f /workspace/.warroom/client.json && test ! -e /workspace/.warroom/session.json && echo ok > /workspace/hello.txt";
    let mut run_args: Vec<&str> = vec![
        "run",
        "--sandbox",
        "docker",
        "--image",
        &image,
        "--name",
        &name,
    ];
    // Windows has no uid:gid probe; the launcher requires an explicit user.
    #[cfg(windows)]
    run_args.extend(["--user", "1000:1000"]);
    run_args.extend(["--", "sh", "-c", script]);
    let (code, _out, err) = run(&dir.0, &run_args);
    assert_eq!(code, 0, "sandbox run failed: {err}");
    assert!(
        dir.0.join("hello.txt").exists(),
        "workspace write lands host-side in the workspace only"
    );
    let ps = Command::new("docker")
        .args([
            "ps",
            "-a",
            "--filter",
            "name=warroom-sbx-",
            "--format",
            "{{.Names}}",
        ])
        .output()
        .unwrap();
    let leftovers = String::from_utf8_lossy(&ps.stdout);
    assert!(
        !leftovers.contains(&name),
        "container for {name} must be removed without --keep: {leftovers}"
    );
    drop(host);
}
