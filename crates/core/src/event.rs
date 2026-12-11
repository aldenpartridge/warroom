use serde::{Deserialize, Serialize};

/// Declares the event vocabulary once: the variant, its wire name and the
/// `as_str`/`from_str`/serde mappings can never drift apart.
macro_rules! event_types {
    ($($variant:ident => $name:literal),* $(,)?) => {
        /// Event vocabulary. Past tense: commands are imperative, events are what happened.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub enum EventType {
            $(#[serde(rename = $name)] $variant,)*
        }

        impl EventType {
            /// Every event type, in catalog order.
            pub const ALL: &'static [EventType] = &[$(EventType::$variant),*];

            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $name,)* }
            }

            /// Parses the wire name. Unknown names are rejected, never guessed.
    #[allow(clippy::should_implement_trait)] // wire parser returns Option/Value, not the FromStr contract
            pub fn from_str(s: &str) -> Option<Self> {
                match s { $($name => Some(Self::$variant),)* _ => None }
            }
        }
    };
}

event_types![
    // session
    SessionCreated => "session.created",
    SessionScopeUpdated => "session.scope_updated",
    SessionPolicyUpdated => "session.policy_updated",
    SessionPaused => "session.paused",
    SessionResumed => "session.resumed",
    SessionEnded => "session.ended",
    SessionSnapshotCreated => "session.snapshot_created",
    // roster
    AgentRegistered => "agent.registered",
    AgentCapabilitiesUpdated => "agent.capabilities_updated",
    AgentContextLoaded => "agent.context_loaded",
    AgentStatus => "agent.status",
    AgentHeartbeat => "agent.heartbeat",
    AgentUsage => "agent.usage",
    AgentDeliveryPending => "agent.delivery_pending",
    AgentPaused => "agent.paused",
    AgentResumed => "agent.resumed",
    AgentLeft => "agent.left",
    AgentError => "agent.error",
    // messages
    MessageSent => "message.sent",
    MessageDelivered => "message.delivered",
    MessageAck => "message.ack",
    MessageFailed => "message.failed",
    MessageRedacted => "message.redacted",
    // nudge
    NudgeSent => "nudge.sent",
    // board
    TaskCreated => "task.created",
    TaskUpdated => "task.updated",
    TaskClaimed => "task.claimed",
    TaskReleased => "task.released",
    TaskStateChanged => "task.state_changed",
    TaskBlocked => "task.blocked",
    TaskClaimExpired => "task.claim_expired",
    TaskSolved => "task.solved",
    TaskReopened => "task.reopened",
    // evidence
    EvidenceAdded => "evidence.added",
    EvidenceRevealed => "evidence.revealed",
    EvidenceReviewed => "evidence.reviewed",
    // platforms
    PlatformSyncCompleted => "platform.sync_completed",
    PlatformChallengeUpserted => "platform.challenge_upserted",
    PlatformSubmitProposed => "platform.submit_proposed",
    PlatformSubmitResult => "platform.submit_result",
    PlatformKillswitch => "platform.killswitch",
    // alerts
    AlertRaised => "alert.raised",
    AlertResolved => "alert.resolved",
    LoopDetected => "loop.detected",
    DuplicateWorkDetected => "duplicate.work_detected",
    // notifications
    NotifyQueued => "notify.queued",
    NotifySent => "notify.sent",
    NotifyFailed => "notify.failed",
    // auth and audit
    AuthLogin => "auth.login",
    AuthFailed => "auth.failed",
    AuthLogout => "auth.logout",
    SecretMasked => "secret.masked",
    AuditReplayOpened => "audit.replay_opened",
    ReportGenerated => "report.generated",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Actor {
    Id(String),
    Marker { marker: String },
}

impl Actor {
    pub fn host() -> Self {
        Actor::Marker {
            marker: "host".into(),
        }
    }
    pub fn system() -> Self {
        Actor::Marker {
            marker: "system".into(),
        }
    }
    pub fn id(id: impl Into<String>) -> Self {
        Actor::Id(id.into())
    }
    pub fn as_str(&self) -> &str {
        match self {
            Actor::Id(s) => s,
            Actor::Marker { marker } => marker,
        }
    }

    /// Rebuilds an actor from its stored text form.
    pub fn from_stored(s: &str) -> Self {
        match s {
            "host" => Actor::host(),
            "system" => Actor::system(),
            other => Actor::id(other),
        }
    }
}

/// The reducer-visible event. `ext` is deliberately absent (architecture §5.2):
/// a projection cannot read it even by accident.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventCore {
    pub seq: i64,
    pub ts_ms: i64,
    #[serde(rename = "type")]
    pub ty: EventType,
    pub actor: Actor,
    pub data: serde_json::Value,
}

/// What is stored and streamed: the core plus a namespaced extension blob.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EventEnvelope {
    #[serde(flatten)]
    pub core: EventCore,
    #[serde(default)]
    pub ext: serde_json::Value,
}

impl EventEnvelope {
    pub fn core_only(&self) -> &EventCore {
        &self.core
    }
}
