//! Setup is idempotent and uninstall restores the original bytes.

use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use warroom_adapters::{SetupOpts, apply, plan, uninstall};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "warroom-adapters-test-{}-{}",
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

#[test]
fn setup_twice_is_a_noop_and_uninstall_removes_what_it_created() {
    let dir = TempDir::new();
    let opts = SetupOpts::new(&dir.0, "claude");
    let first = plan(&opts).unwrap();
    assert_eq!(first.edits.len(), 2, "CLAUDE.md + .mcp.json");
    assert!(first.diff().contains("--- a/"));
    apply(&first).unwrap();
    assert!(dir.0.join("CLAUDE.md").exists());
    assert!(dir.0.join(".mcp.json").exists());

    let second = plan(&opts).unwrap();
    assert!(second.is_empty(), "setup twice must be a no-op");

    let restored = uninstall("claude", &dir.0).unwrap();
    assert_eq!(restored.len(), 2);
    assert!(!dir.0.join("CLAUDE.md").exists());
    assert!(!dir.0.join(".mcp.json").exists());
}

#[test]
fn uninstall_restores_existing_files_byte_for_byte() {
    let dir = TempDir::new();
    let original_md = "# My notes\n\nkeep this\n";
    let original_json = "{\n  \"mcpServers\": {\"other\": {\"command\": \"x\"}}\n}\n";
    std::fs::write(dir.0.join("CLAUDE.md"), original_md).unwrap();
    std::fs::write(dir.0.join(".mcp.json"), original_json).unwrap();

    let opts = SetupOpts::new(&dir.0, "claude");
    let p = plan(&opts).unwrap();
    apply(&p).unwrap();

    let after_md = std::fs::read_to_string(dir.0.join("CLAUDE.md")).unwrap();
    assert!(after_md.starts_with("# My notes"));
    assert!(after_md.contains("warroom protocol"));
    let after_json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.0.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(after_json["mcpServers"]["other"]["command"], "x");
    assert_eq!(after_json["mcpServers"]["warroom"]["args"][0], "mcp");

    uninstall("claude", &dir.0).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.0.join("CLAUDE.md")).unwrap(),
        original_md
    );
    assert_eq!(
        std::fs::read_to_string(dir.0.join(".mcp.json")).unwrap(),
        original_json
    );
}

#[test]
fn codex_uses_a_toml_marker_block_and_is_idempotent() {
    let dir = TempDir::new();
    let opts = SetupOpts::new(&dir.0, "codex");
    apply(&plan(&opts).unwrap()).unwrap();
    let cfg = std::fs::read_to_string(dir.0.join(".codex/config.toml")).unwrap();
    assert!(cfg.contains("[mcp_servers.warroom]"));
    assert_eq!(cfg.matches("[mcp_servers.warroom]").count(), 1);
    assert!(plan(&opts).unwrap().is_empty());
    uninstall("codex", &dir.0).unwrap();
    assert!(!dir.0.join(".codex/config.toml").exists());
}

#[test]
fn unknown_harness_and_invalid_config_are_errors() {
    let dir = TempDir::new();
    let err = plan(&SetupOpts::new(&dir.0, "nope")).unwrap_err();
    assert!(err.to_string().contains("unknown harness"));
    std::fs::write(dir.0.join(".mcp.json"), "{not json").unwrap();
    let err = plan(&SetupOpts::new(&dir.0, "claude")).unwrap_err();
    assert!(err.to_string().contains("not valid JSON"));
    // --force overwrites it rather than losing the edit.
    let mut opts = SetupOpts::new(&dir.0, "claude");
    opts.force = true;
    assert!(plan(&opts).is_ok());
}

#[test]
fn every_registered_adapter_plans_and_round_trips() {
    let dir = TempDir::new();
    for id in warroom_adapters::adapter_ids() {
        let opts = SetupOpts::new(&dir.0, id);
        let p = plan(&opts).unwrap();
        assert!(!p.is_empty(), "{id} should write something");
        apply(&p).unwrap();
        assert!(plan(&opts).unwrap().is_empty(), "{id} not idempotent");
        uninstall(id, &dir.0).unwrap();
    }
}

#[test]
fn uninstall_refuses_a_manifest_that_points_outside_the_root() {
    let dir = TempDir::new();
    let root = dir.0.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let victim = dir.0.join("victim.txt");
    std::fs::write(&victim, "original").unwrap();
    let payload = root.join("payload.txt");
    std::fs::write(&payload, "attacker").unwrap();
    let backups = root.join(".warroom/backups/claude");
    std::fs::create_dir_all(&backups).unwrap();
    std::fs::write(
        backups.join("manifest.json"),
        serde_json::json!({"harness": "claude", "entries": [
            {"path": victim, "existed": true, "backup": payload}
        ]})
        .to_string(),
    )
    .unwrap();

    let err = uninstall("claude", &root).unwrap_err();
    assert!(err.to_string().contains("points outside"), "{err}");
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "original");
}

#[test]
fn unified_diff_shows_removed_and_added_lines() {
    let d = warroom_adapters::unified_diff("a\nb\nc\n", "a\nB\nc\n", std::path::Path::new("x.txt"));
    assert!(d.contains("-b"));
    assert!(d.contains("+B"));
    assert!(d.contains(" a"));
    assert!(d.contains("@@"));
}
