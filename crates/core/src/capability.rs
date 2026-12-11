use serde::{Deserialize, Serialize};

/// How an adapter is integrated (architecture §11.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tier {
    #[serde(rename = "T1")]
    T1,
    #[serde(rename = "T2")]
    T2,
    #[serde(rename = "T3")]
    T3,
}

/// How an idle harness can be woken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WakeMechanism {
    /// The harness has a push channel (HTTP prompt, app-server, hook).
    Push,
    /// The harness must poll (e.g. `warroom inbox --peek`).
    Poll,
    /// Woken at the next turn boundary by a hook.
    HookTurn,
    /// Cannot be woken; messages wait for the next human turn.
    None,
}

/// Whether a capability bit was declared by the adapter or proven by conformance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provenance {
    Declared,
    Verified,
}

/// The capability set: declared by the adapter, then verified by conformance.
/// `can_receive_while_idle` is the load-bearing bit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilitySet {
    pub tier: Tier,
    pub can_receive_while_idle: bool,
    pub wake_mechanism: WakeMechanism,
    pub reports_status: bool,
    pub reports_usage: bool,
    pub supports_hooks: bool,
    pub supports_mcp: bool,
    pub supports_attachments: bool,
}

impl CapabilitySet {
    /// The honest baseline for a harness we know nothing about: it can only
    /// receive at its next turn, and it reports nothing.
    pub fn generic_cli() -> Self {
        Self {
            tier: Tier::T1,
            can_receive_while_idle: false,
            wake_mechanism: WakeMechanism::None,
            reports_status: false,
            reports_usage: false,
            supports_hooks: false,
            supports_mcp: false,
            supports_attachments: false,
        }
    }

    /// A harness that speaks MCP but has no push channel.
    pub fn generic_mcp() -> Self {
        Self {
            supports_mcp: true,
            ..Self::generic_cli()
        }
    }
}

impl Default for CapabilitySet {
    fn default() -> Self {
        Self::generic_cli()
    }
}

/// A capability bit together with how it was established.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capability {
    pub value: bool,
    pub provenance: Provenance,
}
