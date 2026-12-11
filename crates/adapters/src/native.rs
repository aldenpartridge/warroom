//! Native adapters for the harnesses this group actually runs: omp, Claude Code,
//! Codex and opencode. Capabilities are the design's `08 §2` matrix, and every
//! unproven bit stays `false` rather than being guessed.

use std::path::Path;

use warroom_core::capability::{CapabilitySet, Tier, WakeMechanism};

use crate::{
    HarnessAdapter,
    setup::{
        ConfigFormat, InstructionFormat, InstructionTarget, McpEntry, TelemetrySupport, WakeCtx,
        WakePlan,
    },
};

fn caps(
    can_receive_while_idle: bool,
    wake: WakeMechanism,
    hooks: bool,
    mcp: bool,
) -> CapabilitySet {
    CapabilitySet {
        tier: Tier::T1,
        can_receive_while_idle,
        wake_mechanism: wake,
        reports_status: true,
        reports_usage: true,
        supports_hooks: hooks,
        supports_mcp: mcp,
        supports_attachments: false,
    }
}

macro_rules! adapter {
    ($name:ident, $id:literal, $file:literal, $mcp:expr, $caps:expr, $wake:expr, $detail:literal) => {
        pub struct $name;

        impl HarnessAdapter for $name {
            fn id(&self) -> &'static str {
                $id
            }
            fn caps(&self) -> CapabilitySet {
                $caps
            }
            fn instruction_target(&self, root: &Path) -> InstructionTarget {
                InstructionTarget {
                    path: root.join($file),
                    format: InstructionFormat::Markdown,
                }
            }
            fn mcp_config(&self) -> Option<McpEntry> {
                $mcp
            }
            fn wake(&self, _ctx: &WakeCtx) -> WakePlan {
                WakePlan {
                    mechanism: $wake,
                    detail: $detail.into(),
                }
            }
            fn telemetry(&self) -> TelemetrySupport {
                TelemetrySupport {
                    status: true,
                    usage: true,
                    note: "status and usage come from the harness, never estimated",
                }
            }
        }
    };
}

adapter!(
    Omp,
    "omp",
    "AGENTS.md",
    Some(McpEntry {
        path: ".omp/mcp.json".into(),
        format: ConfigFormat::Json,
        server_name: "warroom",
        command: "warroom",
        args: &["mcp"],
    }),
    caps(true, WakeMechanism::HookTurn, true, true),
    WakeMechanism::HookTurn,
    "woken by the extension hook at the turn boundary"
);

adapter!(
    ClaudeCode,
    "claude",
    "CLAUDE.md",
    Some(McpEntry {
        path: ".mcp.json".into(),
        format: ConfigFormat::Json,
        server_name: "warroom",
        command: "warroom",
        args: &["mcp"],
    }),
    caps(true, WakeMechanism::HookTurn, true, true),
    WakeMechanism::HookTurn,
    "Stop/SessionStart/PostToolUse hooks deliver at the turn boundary"
);

adapter!(
    Codex,
    "codex",
    "AGENTS.md",
    Some(McpEntry {
        path: ".codex/config.toml".into(),
        format: ConfigFormat::Toml,
        server_name: "warroom",
        command: "warroom",
        args: &["mcp"],
    }),
    caps(true, WakeMechanism::Push, false, true),
    WakeMechanism::Push,
    "the app-server accepts a pushed prompt while idle"
);

adapter!(
    Opencode,
    "opencode",
    "AGENTS.md",
    Some(McpEntry {
        path: "opencode.json".into(),
        format: ConfigFormat::Json,
        server_name: "warroom",
        command: "warroom",
        args: &["mcp"],
    }),
    caps(true, WakeMechanism::Push, true, true),
    WakeMechanism::Push,
    "the plugin can push an HTTP prompt while idle"
);
