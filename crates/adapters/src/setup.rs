//! Pure setup planning, diffing, apply and uninstall.
//!
//! `plan` never writes: it returns the exact edits the CLI prints as a diff and
//! applies only after the user confirms. `uninstall` restores the original bytes.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use warroom_core::capability::WakeMechanism;

use crate::find;

pub const BEGIN: &str = "<!-- warroom:begin protocol-1 -->";
pub const END: &str = "<!-- warroom:end -->";
pub const BEGIN_TOML: &str = "# warroom:begin protocol-1";
pub const END_TOML: &str = "# warroom:end";
pub const PROTOCOL_TEMPLATE: &str = include_str!("../assets/protocol.md");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstructionFormat {
    Markdown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstructionTarget {
    pub path: PathBuf,
    pub format: InstructionFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigFormat {
    Json,
    Toml,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpEntry {
    pub path: PathBuf,
    pub format: ConfigFormat,
    pub server_name: &'static str,
    pub command: &'static str,
    pub args: &'static [&'static str],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakeCtx {
    pub harness_running: bool,
    pub has_hook: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WakePlan {
    pub mechanism: WakeMechanism,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelemetrySupport {
    pub status: bool,
    pub usage: bool,
    pub note: &'static str,
}

#[derive(Debug, Clone)]
pub struct SetupOpts {
    pub root: PathBuf,
    pub harness: String,
    /// Rewrite even when the on-disk file was changed by hand since the last setup.
    pub force: bool,
    pub binary: String,
}

impl SetupOpts {
    pub fn new(root: impl Into<PathBuf>, harness: impl Into<String>) -> Self {
        Self {
            root: root.into(),
            harness: harness.into(),
            force: false,
            binary: "warroom".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FileEdit {
    pub path: PathBuf,
    pub before_sha256: String,
    pub after: String,
    /// Whether the file existed before (false = setup creates it; uninstall removes it).
    pub existed: bool,
    pub backup: PathBuf,
    pub kind: EditKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditKind {
    Instruction,
    McpConfig,
}

#[derive(Debug, Clone)]
pub struct SetupPlan {
    pub harness: String,
    pub edits: Vec<FileEdit>,
    pub manifest: PathBuf,
}

impl SetupPlan {
    pub fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    /// A unified diff of every planned edit, for the confirmation prompt.
    pub fn diff(&self) -> String {
        let mut out = String::new();
        for edit in &self.edits {
            let before = std::fs::read_to_string(&edit.path).unwrap_or_default();
            out.push_str(&unified_diff(&before, &edit.after, &edit.path));
        }
        out
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    #[error("unknown harness `{0}`; known: {1}")]
    UnknownHarness(String, String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{} is not valid JSON ({detail}); fix it or pass --force", path.display())]
    InvalidConfig { path: PathBuf, detail: String },
    #[error("backup manifest is corrupt: {0}")]
    Json(#[from] serde_json::Error),
    #[error("backup manifest {} is unsafe: {detail}", path.display())]
    UnsafeManifest { path: PathBuf, detail: String },
}

/// Computes the edits for one harness. Pure: reads files, writes nothing.
pub fn plan(opts: &SetupOpts) -> Result<SetupPlan, PlanError> {
    let adapter = find(&opts.harness).ok_or_else(|| {
        PlanError::UnknownHarness(opts.harness.clone(), crate::adapter_ids().join(", "))
    })?;
    let root = &opts.root;
    let manifest = root
        .join(".warroom/backups")
        .join(&opts.harness)
        .join("manifest.json");
    let mut edits = Vec::new();

    let target = adapter.instruction_target(root);
    let block = render_block(&opts.binary, &opts.harness);
    let edit = plan_edit(&target.path, &block, EditKind::Instruction, opts)?;
    if let Some(e) = edit {
        edits.push(e);
    }

    if let Some(mcp) = adapter.mcp_config() {
        let path = root.join(&mcp.path);
        let current = std::fs::read_to_string(&path).unwrap_or_default();
        let after = match mcp.format {
            ConfigFormat::Json => {
                if !current.trim().is_empty()
                    && serde_json::from_str::<serde_json::Value>(&current).is_err()
                {
                    if !opts.force {
                        return Err(PlanError::InvalidConfig {
                            path: path.clone(),
                            detail: "existing content is not a JSON object".into(),
                        });
                    }
                    String::new()
                } else {
                    current.clone()
                }
            }
            ConfigFormat::Toml => current.clone(),
        };
        let after = match mcp.format {
            ConfigFormat::Json => merge_mcp_json(&after, &mcp),
            ConfigFormat::Toml => merge_mcp_toml(&after, &mcp),
        };
        if after != current {
            edits.push(make_edit(
                path,
                current,
                after,
                EditKind::McpConfig,
                &manifest,
                opts,
            )?);
        }
    }
    Ok(SetupPlan {
        harness: opts.harness.clone(),
        edits,
        manifest,
    })
}

fn plan_edit(
    path: &Path,
    block: &str,
    kind: EditKind,
    opts: &SetupOpts,
) -> Result<Option<FileEdit>, PlanError> {
    let current = std::fs::read_to_string(path).unwrap_or_default();
    let after = merge_block(&current, block);
    if after == current {
        return Ok(None);
    }
    let manifest = opts
        .root
        .join(".warroom/backups")
        .join(&opts.harness)
        .join("manifest.json");
    Ok(Some(make_edit(
        path.to_path_buf(),
        current,
        after,
        kind,
        &manifest,
        opts,
    )?))
}

fn make_edit(
    path: PathBuf,
    before: String,
    after: String,
    kind: EditKind,
    manifest: &Path,
    _opts: &SetupOpts,
) -> Result<FileEdit, PlanError> {
    let existed = path.exists();
    let rel = path
        .strip_prefix(manifest_ancestor(manifest))
        .unwrap_or(&path)
        .to_string_lossy()
        .replace(['/', '\\'], "__");
    let backup = manifest
        .parent()
        .unwrap_or(Path::new("."))
        .join(format!("{rel}.orig"));
    Ok(FileEdit {
        path,
        before_sha256: sha256(&before),
        after,
        existed,
        backup,
        kind,
    })
}

fn manifest_ancestor(manifest: &Path) -> &Path {
    // .warroom/backups/<harness>/manifest.json -> the repo root
    manifest.ancestors().nth(4).unwrap_or_else(|| Path::new(""))
}

fn render_block(binary: &str, harness: &str) -> String {
    let body = PROTOCOL_TEMPLATE
        .replace("{{BINARY}}", binary)
        .replace("{{HARNESS}}", harness)
        .replace("{{PROTOCOL}}", &warroom_core::PROTOCOL_MAJOR.to_string());
    format!("{BEGIN}\n{}\n{END}\n", body.trim_end())
}

/// Idempotent merge of the marker block into an instruction file.
pub fn merge_block(current: &str, block: &str) -> String {
    if let Some(start) = current.find(BEGIN) {
        let end = current[start..]
            .find(END)
            .map(|i| start + i + END.len())
            .unwrap_or(current.len());
        let mut out = String::with_capacity(current.len() + block.len());
        out.push_str(&current[..start]);
        out.push_str(block.trim_end());
        out.push_str(&current[end..]);
        return out;
    }
    if current.is_empty() {
        return block.to_string();
    }
    let mut out = current.trim_end().to_string();
    out.push_str("\n\n");
    out.push_str(block);
    out
}

fn merge_mcp_json(current: &str, mcp: &McpEntry) -> String {
    let mut root: serde_json::Value = if current.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(current).unwrap_or_else(|_| serde_json::json!({}))
    };
    if !root.is_object() {
        root = serde_json::json!({});
    }
    let servers = root
        .as_object_mut()
        .unwrap()
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}));
    if !servers.is_object() {
        *servers = serde_json::json!({});
    }
    servers.as_object_mut().unwrap().insert(
        mcp.server_name.to_string(),
        serde_json::json!({"command": mcp.command, "args": mcp.args}),
    );
    let mut out = serde_json::to_string_pretty(&root).unwrap_or_default();
    out.push('\n');
    out
}

fn merge_mcp_toml(current: &str, mcp: &McpEntry) -> String {
    let mut out = current.to_string();
    if let Some(start) = out.find(BEGIN_TOML) {
        let end = out[start..]
            .find(END_TOML)
            .map(|i| start + i + END_TOML.len())
            .unwrap_or(out.len());
        out.replace_range(start..end, "");
    }
    let args = mcp
        .args
        .iter()
        .map(|a| format!("\"{a}\""))
        .collect::<Vec<_>>()
        .join(", ");
    let block = format!(
        "{BEGIN_TOML}\n[mcp_servers.{}]\ncommand = \"{}\"\nargs = [{args}]\n{END_TOML}\n",
        mcp.server_name, mcp.command
    );
    let mut out = out.trim_end().to_string();
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(&block);
    out
}

/// Writes the planned edits and the manifest. The caller has already confirmed.
pub fn apply(plan: &SetupPlan) -> Result<Vec<PathBuf>, PlanError> {
    let mut entries: BTreeMap<String, ManifestEntry> = BTreeMap::new();
    for edit in &plan.edits {
        if let Some(parent) = edit.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if let Some(bparent) = edit.backup.parent() {
            std::fs::create_dir_all(bparent)?;
        }
        if edit.existed {
            std::fs::copy(&edit.path, &edit.backup)?;
        }
        std::fs::write(&edit.path, &edit.after)?;
        entries.insert(
            edit.path.to_string_lossy().into_owned(),
            ManifestEntry {
                path: edit.path.clone(),
                existed: edit.existed,
                backup: if edit.existed {
                    Some(edit.backup.clone())
                } else {
                    None
                },
            },
        );
    }
    if !entries.is_empty() {
        if let Some(parent) = plan.manifest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let manifest = Manifest {
            harness: plan.harness.clone(),
            entries: entries.into_values().collect(),
        };
        std::fs::write(
            &plan.manifest,
            serde_json::to_string_pretty(&manifest).unwrap_or_default(),
        )?;
    }
    Ok(plan.edits.iter().map(|e| e.path.clone()).collect())
}

#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    harness: String,
    entries: Vec<ManifestEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ManifestEntry {
    path: PathBuf,
    existed: bool,
    backup: Option<PathBuf>,
}

/// True when `path` (following symlinks where they exist) stays inside `root`.
/// A backup manifest is repo-controlled data, not an authority on arbitrary
/// filesystem paths.
fn inside(root: &Path, path: &Path) -> bool {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let resolved = std::fs::canonicalize(path).or_else(|_| {
        let parent = path.parent().unwrap_or(Path::new("."));
        Ok::<_, std::io::Error>(
            std::fs::canonicalize(parent)?.join(path.file_name().unwrap_or_default()),
        )
    });
    resolved.map(|p| p.starts_with(&root)).unwrap_or(false)
}

/// Restores every file touched by `setup` byte-for-byte.
pub fn uninstall(harness: &str, root: &Path) -> Result<Vec<PathBuf>, PlanError> {
    let manifest_path = root
        .join(".warroom/backups")
        .join(harness)
        .join("manifest.json");
    let mut restored = Vec::new();
    if let Ok(raw) = std::fs::read_to_string(&manifest_path) {
        let manifest: Manifest = serde_json::from_str(&raw)?;
        for entry in manifest.entries {
            let backup_ok = entry.backup.as_deref().is_none_or(|b| inside(root, b));
            if !inside(root, &entry.path) || !backup_ok {
                return Err(PlanError::UnsafeManifest {
                    path: manifest_path.clone(),
                    detail: format!(
                        "entry {} -> {:?} points outside {}",
                        entry.path.display(),
                        entry.backup,
                        root.display()
                    ),
                });
            }
            if entry.existed {
                if let Some(backup) = entry.backup {
                    std::fs::copy(&backup, &entry.path)?;
                }
            } else if entry.path.exists() {
                std::fs::remove_file(&entry.path)?;
            }
            restored.push(entry.path);
        }
        let _ = std::fs::remove_dir_all(manifest_path.parent().unwrap_or(Path::new(".")));
        return Ok(restored);
    }
    // No manifest: remove the marker block in place (idempotent uninstall).
    if let Some(adapter) = find(harness) {
        let target = adapter.instruction_target(root);
        if let Ok(current) = std::fs::read_to_string(&target.path) {
            let stripped = strip_block(&current);
            if stripped != current {
                std::fs::write(&target.path, stripped)?;
                restored.push(target.path);
            }
        }
    }
    Ok(restored)
}

pub fn strip_block(current: &str) -> String {
    if let Some(start) = current.find(BEGIN) {
        let end = current[start..]
            .find(END)
            .map(|i| start + i + END.len())
            .unwrap_or(current.len());
        let mut out = current[..start].trim_end().to_string();
        let tail = current[end..].trim_start_matches('\n');
        if !tail.is_empty() {
            if !out.is_empty() {
                out.push_str("\n\n");
            }
            out.push_str(tail);
        }
        if !out.is_empty() {
            out.push('\n');
        }
        return out;
    }
    current.to_string()
}

fn sha256(s: &str) -> String {
    let d = Sha256::digest(s.as_bytes());
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// Minimal unified diff with 3 lines of context, enough for a setup prompt.
pub fn unified_diff(before: &str, after: &str, path: &Path) -> String {
    let a: Vec<&str> = before.lines().collect();
    let b: Vec<&str> = after.lines().collect();
    // LCS table.
    let mut dp = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    #[derive(PartialEq)]
    enum Op<'x> {
        Keep(&'x str),
        Del(&'x str),
        Add(&'x str),
    }
    let mut ops = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            ops.push(Op::Keep(a[i]));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            ops.push(Op::Del(a[i]));
            i += 1;
        } else {
            ops.push(Op::Add(b[j]));
            j += 1;
        }
    }
    while i < a.len() {
        ops.push(Op::Del(a[i]));
        i += 1;
    }
    while j < b.len() {
        ops.push(Op::Add(b[j]));
        j += 1;
    }
    let mut out = format!("--- a/{}\n+++ b/{}\n", path.display(), path.display());
    let mut idx = 0;
    while idx < ops.len() {
        if matches!(ops[idx], Op::Keep(_)) {
            idx += 1;
            continue;
        }
        let start = idx.saturating_sub(3);
        let mut end = idx;
        while end < ops.len() {
            if matches!(ops[end], Op::Keep(_)) {
                let run = ops[end..]
                    .iter()
                    .take_while(|o| matches!(o, Op::Keep(_)))
                    .count();
                if run > 6 {
                    break;
                }
                end += run;
            } else {
                end += 1;
            }
        }
        end = end.min(ops.len());
        let old_start = ops[..start]
            .iter()
            .filter(|o| !matches!(o, Op::Add(_)))
            .count()
            + 1;
        let new_start = ops[..start]
            .iter()
            .filter(|o| !matches!(o, Op::Del(_)))
            .count()
            + 1;
        let old_len = ops[start..end]
            .iter()
            .filter(|o| !matches!(o, Op::Add(_)))
            .count();
        let new_len = ops[start..end]
            .iter()
            .filter(|o| !matches!(o, Op::Del(_)))
            .count();
        out.push_str(&format!(
            "@@ -{old_start},{old_len} +{new_start},{new_len} @@\n"
        ));
        for op in &ops[start..end] {
            match op {
                Op::Keep(l) => out.push_str(&format!(" {l}\n")),
                Op::Del(l) => out.push_str(&format!("-{l}\n")),
                Op::Add(l) => out.push_str(&format!("+{l}\n")),
            }
        }
        idx = end;
    }
    out
}
