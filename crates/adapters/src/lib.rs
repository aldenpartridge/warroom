//! Harness adapters: one implementation per coding harness plus generic fallbacks.
//!
//! Adapters are a daemon-side concern (architecture §11.1). A new harness adds a
//! module here and an asset directory; it never changes the core or the hub.

pub mod generic;
pub mod native;
mod setup;

use std::path::{Path, PathBuf};

use warroom_core::capability::{CapabilitySet, WakeMechanism};

pub use setup::{
    FileEdit, InstructionFormat, InstructionTarget, McpEntry, PlanError, SetupOpts, SetupPlan,
    TelemetrySupport, WakeCtx, WakePlan, apply, plan, unified_diff, uninstall,
};

/// The adapter contract (architecture §11.3).
pub trait HarnessAdapter: Send + Sync {
    fn id(&self) -> &'static str;
    fn caps(&self) -> CapabilitySet;
    fn instruction_target(&self, root: &Path) -> InstructionTarget;
    fn mcp_config(&self) -> Option<McpEntry>;
    fn wake(&self, ctx: &WakeCtx) -> WakePlan;
    fn telemetry(&self) -> TelemetrySupport;
}

/// Every adapter this build knows, native first.
pub fn registry() -> Vec<Box<dyn HarnessAdapter>> {
    vec![
        Box::new(native::Omp),
        Box::new(native::ClaudeCode),
        Box::new(native::Codex),
        Box::new(native::Opencode),
        Box::new(generic::GenericMcp),
        Box::new(generic::GenericCli),
    ]
}

pub fn find(id: &str) -> Option<Box<dyn HarnessAdapter>> {
    registry().into_iter().find(|a| a.id() == id)
}

pub fn adapter_ids() -> Vec<&'static str> {
    registry().iter().map(|a| a.id()).collect()
}

/// A detected harness on this machine: id plus the config root it uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detection {
    pub id: &'static str,
    pub instruction_path: PathBuf,
    pub mcp_path: Option<PathBuf>,
    pub caps: CapabilitySet,
}

/// Detects harnesses from files that already exist under `root`.
pub fn detect(root: &Path) -> Vec<Detection> {
    registry()
        .into_iter()
        .filter_map(|a| {
            let target = a.instruction_target(root);
            let mcp = a.mcp_config().map(|m| root.join(m.path));
            let hit = target.path.exists() || mcp.as_ref().is_some_and(|p| p.exists());
            if !hit && a.id().starts_with("generic") {
                return None;
            }
            Some(Detection {
                id: a.id(),
                instruction_path: target.path,
                mcp_path: mcp,
                caps: a.caps(),
            })
        })
        .collect()
}

/// The one capability bit that matters most: can this harness receive while idle?
pub fn can_receive_while_idle(id: &str) -> bool {
    find(id)
        .map(|a| a.caps().can_receive_while_idle)
        .unwrap_or(false)
}

pub fn wake_mechanism(id: &str) -> WakeMechanism {
    find(id)
        .map(|a| a.caps().wake_mechanism)
        .unwrap_or(WakeMechanism::None)
}
