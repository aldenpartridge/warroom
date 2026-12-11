//! Generic adapters: an instruction file only, with honest `false` capabilities.

use std::path::Path;

use warroom_core::capability::{CapabilitySet, WakeMechanism};

use crate::{
    HarnessAdapter,
    setup::{InstructionFormat, InstructionTarget, McpEntry, TelemetrySupport, WakeCtx, WakePlan},
};

pub struct GenericCli;
pub struct GenericMcp;

impl HarnessAdapter for GenericCli {
    fn id(&self) -> &'static str {
        "generic-cli"
    }
    fn caps(&self) -> CapabilitySet {
        CapabilitySet::generic_cli()
    }
    fn instruction_target(&self, root: &Path) -> InstructionTarget {
        InstructionTarget {
            path: root.join("AGENTS.md"),
            format: InstructionFormat::Markdown,
        }
    }
    fn mcp_config(&self) -> Option<McpEntry> {
        None
    }
    fn wake(&self, _ctx: &WakeCtx) -> WakePlan {
        WakePlan {
            mechanism: WakeMechanism::None,
            detail:
                "no push channel: messages wait for the next turn; poll with `warroom inbox --peek`"
                    .into(),
        }
    }
    fn telemetry(&self) -> TelemetrySupport {
        TelemetrySupport {
            status: false,
            usage: false,
            note: "unknown harness: no telemetry is invented",
        }
    }
}

impl HarnessAdapter for GenericMcp {
    fn id(&self) -> &'static str {
        "generic-mcp"
    }
    fn caps(&self) -> CapabilitySet {
        CapabilitySet::generic_mcp()
    }
    fn instruction_target(&self, root: &Path) -> InstructionTarget {
        InstructionTarget {
            path: root.join("AGENTS.md"),
            format: InstructionFormat::Markdown,
        }
    }
    fn mcp_config(&self) -> Option<McpEntry> {
        Some(McpEntry {
            path: "mcp.json".into(),
            format: crate::setup::ConfigFormat::Json,
            server_name: "warroom",
            command: "warroom",
            args: &["mcp"],
        })
    }
    fn wake(&self, _ctx: &WakeCtx) -> WakePlan {
        WakePlan {
            mechanism: WakeMechanism::Poll,
            detail: "MCP tools are pull-only: poll `warroom inbox` between turns".into(),
        }
    }
    fn telemetry(&self) -> TelemetrySupport {
        TelemetrySupport {
            status: false,
            usage: false,
            note: "MCP exposes no status or usage fields",
        }
    }
}
