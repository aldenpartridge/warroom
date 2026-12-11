//! Docker sandbox launcher for `warroom run --sandbox docker`.
//!
//! The container holds only the agent's workspace, its own client config
//! (one file, read-only), optionally the daemon socket and the warroom
//! binary. No host session file, no SSH keys, no sibling workspaces, and
//! no route to other workspaces: the bridge network has ICC disabled.

use std::{
    fs,
    io::IsTerminal,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context, Result, bail};

pub struct RunSpec {
    pub image: String,
    /// Agent name (sanitized into the container name).
    pub name: String,
    pub workspace: PathBuf,
    pub client_file: PathBuf,
    pub daemon_socket: Option<PathBuf>,
    pub warroom_bin: Option<PathBuf>,
    pub user: String,
    pub memory: String,
    pub cpus: String,
    pub pids: String,
    pub shm: String,
    pub tmp: String,
    pub network: String,
    pub subnet: String,
    pub task: Option<String>,
    pub keep: bool,
    pub cmd: Vec<String>,
}

/// `warroom-sbx-{sanitized}-{6 hex}`; empty/symbol-only names become `agent`.
pub fn container_name(name: &str) -> String {
    let sanitized: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else if c.is_ascii_uppercase() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = sanitized.trim_matches('-');
    let base = if trimmed.is_empty() { "agent" } else { trimmed };
    format!("warroom-sbx-{base}-{}", &crate::random_token()[..6])
}
/// The profile recorded at join (`WARROOM_SANDBOX_PROFILE`). Fits the hub's
/// 64-byte join limit by construction.
pub fn profile_string(spec: &RunSpec) -> String {
    format!(
        "docker:mem{},cpu{},pids{}",
        spec.memory, spec.cpus, spec.pids
    )
}

/// Host path as a docker `--mount` source. Docker Desktop on Windows wants
/// forward slashes and rejects the `\\?\` canonicalized prefix.
fn docker_path(path: &Path) -> String {
    let text = path.display().to_string().replace('\\', "/");
    text.strip_prefix("//?/").unwrap_or(&text).to_string()
}

/// The complete, pure `docker create` argument list for a spec.
pub fn build_create_args(spec: &RunSpec) -> Vec<String> {
    let container = container_name(&spec.name);
    let mut args: Vec<String> = vec![
        "create".into(),
        "--name".into(),
        container,
        "--hostname".into(),
        "warroom-sbx".into(),
        "--user".into(),
        spec.user.clone(),
        "--cap-drop".into(),
        "ALL".into(),
        "--security-opt".into(),
        "no-new-privileges".into(),
        "--memory".into(),
        spec.memory.clone(),
        "--memory-swap".into(),
        spec.memory.clone(),
        "--cpus".into(),
        spec.cpus.clone(),
        "--pids-limit".into(),
        spec.pids.clone(),
        "--shm-size".into(),
        spec.shm.clone(),
        "--tmpfs".into(),
        format!("/tmp:rw,nosuid,nodev,size={}", spec.tmp),
        "--network".into(),
        spec.network.clone(),
        "--workdir".into(),
        "/workspace".into(),
        "--mount".into(),
        format!(
            "type=bind,src={},dst=/workspace",
            docker_path(&spec.workspace)
        ),
        // Hide any host .warroom contents (session.json, events.db) under a
        // tmpfs; only the single client.json file mount below is visible.
        "--tmpfs".into(),
        "/workspace/.warroom:rw,noexec,nosuid,nodev,size=64m".into(),
        "--mount".into(),
        format!(
            "type=bind,src={},dst=/workspace/.warroom/client.json,readonly",
            docker_path(&spec.client_file)
        ),
    ];
    if let Some(sock) = &spec.daemon_socket {
        args.push("--mount".into());
        args.push(format!(
            "type=bind,src={},dst=/run/warroom/daemon.sock",
            docker_path(sock)
        ));
    }
    if let Some(bin) = &spec.warroom_bin {
        args.push("--mount".into());
        args.push(format!(
            "type=bind,src={},dst=/usr/local/bin/warroom,readonly",
            docker_path(bin)
        ));
    }
    for env in [
        "HOME=/workspace".to_string(),
        "PATH=/usr/local/bin:/usr/bin:/bin".to_string(),
        "TERM=xterm-256color".to_string(),
        format!("WARROOM_SANDBOX_PROFILE={}", profile_string(spec)),
    ] {
        args.push("--env".into());
        args.push(env);
    }
    if spec.daemon_socket.is_some() {
        args.push("--env".into());
        args.push("WARROOM_DAEMON_SOCK=/run/warroom/daemon.sock".into());
    }
    args.push(spec.image.clone());
    args.push("sleep".into());
    args.push("infinity".into());
    args
}

fn docker(args: &[&str]) -> Result<std::process::Output> {
    Command::new("docker")
        .args(args)
        .output()
        .context("spawning docker")
}

fn docker_succeeded(args: &[&str]) -> bool {
    docker(args).is_ok_and(|o| o.status.success())
}

pub fn run(mut spec: RunSpec) -> Result<i32> {
    let probe = docker(&["version"]);
    match &probe {
        Ok(out) if out.status.success() => {}
        Ok(out) => bail!(
            "docker not reachable (docker version exited {}); install/start Docker or use an unsandboxed session",
            out.status
        ),
        Err(e) => {
            bail!("docker not reachable ({e}); install/start Docker or use an unsandboxed session")
        }
    }
    if !docker_succeeded(&["network", "inspect", &spec.network]) {
        let out = docker(&[
            "network",
            "create",
            "--driver",
            "bridge",
            "--opt",
            "com.docker.network.bridge.enable_icc=false",
            "--subnet",
            &spec.subnet,
            &spec.network,
        ])?;
        if !out.status.success() {
            bail!(
                "creating docker network {} failed: {} (check --subnet {} for collisions)",
                spec.network,
                String::from_utf8_lossy(&out.stderr).trim(),
                spec.subnet
            );
        }
    }
    if let Some(task) = &spec.task {
        let worktree = spec.workspace.join(".warroom/worktrees").join(task);
        if !worktree.exists() {
            let branch = format!("warroom/{task}");
            let out = Command::new("git")
                .args([
                    "-C",
                    &spec.workspace.to_string_lossy(),
                    "worktree",
                    "add",
                    &worktree.to_string_lossy(),
                    "-b",
                    &branch,
                ])
                .output()
                .context("spawning git worktree")?;
            if !out.status.success() {
                bail!(
                    "git worktree add failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                );
            }
        }
        spec.workspace = worktree;
    }
    spec.workspace = fs::canonicalize(&spec.workspace)
        .with_context(|| format!("resolving workspace {}", spec.workspace.display()))?;
    let client_abs = fs::canonicalize(&spec.client_file).map_err(|e| {
        anyhow::anyhow!(
            "run 'warroom join' first (no client config at {}: {e})",
            spec.client_file.display()
        )
    })?;
    spec.client_file = client_abs;
    fs::create_dir_all(spec.workspace.join(".warroom"))
        .context("creating workspace .warroom directory")?;
    if let Some(sock) = &spec.daemon_socket
        && !Path::new(sock).exists()
    {
        spec.daemon_socket = None;
    }
    let args = build_create_args(&spec);
    let container = args
        .iter()
        .position(|a| a == "--name")
        .map(|pos| args[pos + 1].clone())
        .context("docker create args carry no --name")?;
    let out = docker(&args.iter().map(String::as_str).collect::<Vec<_>>())?;
    if !out.status.success() {
        let hint = if cfg!(target_os = "macos") {
            " (colima mounts only $HOME by default: keep the workspace under $HOME or start colima with --mount <workspace>)"
        } else {
            ""
        };
        bail!(
            "docker create failed: {}{hint}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let start = docker(&["start", &container])?;
    if !start.status.success() {
        bail!(
            "docker start {} failed: {}",
            container,
            String::from_utf8_lossy(&start.stderr).trim()
        );
    }
    eprintln!(
        "sandbox docker {} · container {}",
        profile_string(&spec),
        container
    );
    let mut exec_args: Vec<String> = vec![
        "exec".into(),
        if std::io::stdin().is_terminal() {
            "-it".into()
        } else {
            "-i".into()
        },
        container.clone(),
    ];
    exec_args.extend(spec.cmd.iter().cloned());
    let status = Command::new("docker")
        .args(&exec_args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .context("spawning docker exec")?;
    let code = status.code().unwrap_or(1);
    if !spec.keep {
        let _ = docker(&["rm", "-f", &container]);
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(with_socket: bool, with_bin: bool) -> RunSpec {
        RunSpec {
            image: "alpine:latest".into(),
            name: "alice".into(),
            workspace: PathBuf::from("/tmp/ws"),
            client_file: PathBuf::from("/tmp/ws/.warroom/client.json"),
            daemon_socket: with_socket.then(|| PathBuf::from("/run/user/1000/warroom/x.sock")),
            warroom_bin: with_bin.then(|| PathBuf::from("/usr/local/bin/warroom")),
            user: "1000:1000".into(),
            memory: "2048m".into(),
            cpus: "2".into(),
            pids: "256".into(),
            shm: "512m".into(),
            tmp: "512m".into(),
            network: "warroom-sbx".into(),
            subnet: "172.31.250.0/24".into(),
            task: None,
            keep: false,
            cmd: vec!["sh".into()],
        }
    }

    fn value_after<'a>(args: &'a [String], flag: &str) -> &'a str {
        let pos = args.iter().position(|a| a == flag).unwrap();
        &args[pos + 1]
    }

    #[test]
    fn create_args_drop_all_caps_and_pin_memory() {
        let args = build_create_args(&spec(true, true));
        assert_eq!(value_after(&args, "--cap-drop"), "ALL");
        assert_eq!(value_after(&args, "--security-opt"), "no-new-privileges");
        assert_eq!(
            value_after(&args, "--memory"),
            value_after(&args, "--memory-swap"),
            "swap must equal memory so the kernel limit is the contract"
        );
        assert_eq!(args.last().unwrap(), "infinity");
        assert_eq!(args[args.len() - 2], "sleep");
        assert!(args.contains(&"alpine:latest".to_string()));
    }

    #[test]
    fn only_the_client_file_is_mounted_from_dot_warroom() {
        let args = build_create_args(&spec(true, true));
        assert!(
            args.iter()
                .any(|a| a == "type=bind,src=/tmp/ws,dst=/workspace"),
            "workspace mount present: {args:?}"
        );
        assert!(
            args.iter().any(|a| a
                == "type=bind,src=/tmp/ws/.warroom/client.json,dst=/workspace/.warroom/client.json,readonly"),
            "single client.json file mount: {args:?}"
        );
        for arg in &args {
            if arg.starts_with("type=bind") {
                for part in arg.split(',') {
                    assert_ne!(
                        part, "src=/tmp/ws/.warroom",
                        "host .warroom directory must never be mounted: {arg}"
                    );
                }
            }
        }
        assert!(
            args.iter()
                .any(|a| a == "/workspace/.warroom:rw,noexec,nosuid,nodev,size=64m"),
            "host .warroom is hidden under tmpfs: {args:?}"
        );
        assert!(args.iter().any(
            |a| a == "type=bind,src=/usr/local/bin/warroom,dst=/usr/local/bin/warroom,readonly"
        ));
    }

    #[test]
    fn env_set_is_exact_and_socket_aware() {
        let plain = build_create_args(&spec(false, false));
        let keys: Vec<&str> = plain
            .iter()
            .enumerate()
            .filter(|(_, a)| *a == "--env")
            .map(|(i, _)| plain[i + 1].split('=').next().unwrap())
            .collect();
        assert_eq!(
            keys,
            ["HOME", "PATH", "TERM", "WARROOM_SANDBOX_PROFILE"],
            "no other env leaks into the container"
        );
        assert!(
            plain
                .iter()
                .any(|a| a == "WARROOM_SANDBOX_PROFILE=docker:mem2048m,cpu2,pids256")
        );
        let socked = build_create_args(&spec(true, false));
        assert!(
            socked
                .iter()
                .any(|a| a == "WARROOM_DAEMON_SOCK=/run/warroom/daemon.sock")
        );
        assert!(socked.iter().any(
            |a| a == "type=bind,src=/run/user/1000/warroom/x.sock,dst=/run/warroom/daemon.sock"
        ));
    }

    #[test]
    fn container_names_are_sanitized_and_suffixed() {
        let name = container_name("Alice_Bob!");
        assert!(name.starts_with("warroom-sbx-alice-bob-"), "{name}");
        let suffix = &name[name.rfind('-').unwrap() + 1..];
        assert_eq!(suffix.len(), 6);
        assert!(suffix.bytes().all(|b| b.is_ascii_hexdigit()), "{suffix}");
        assert!(container_name("").starts_with("warroom-sbx-agent-"));
        assert!(container_name("!!!").starts_with("warroom-sbx-agent-"));
    }

    #[test]
    fn profile_string_matches_join_contract() {
        assert_eq!(
            profile_string(&spec(false, false)),
            "docker:mem2048m,cpu2,pids256"
        );
        assert!(profile_string(&spec(false, false)).len() <= 64);
    }

    #[test]
    fn docker_paths_use_forward_slashes_without_unc_prefix() {
        assert_eq!(
            docker_path(Path::new(r"\\?\C:\Users\runner\ws")),
            "C:/Users/runner/ws"
        );
        assert_eq!(docker_path(Path::new("/tmp/ws")), "/tmp/ws");
    }
}
