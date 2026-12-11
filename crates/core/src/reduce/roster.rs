use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::Reduce;
use crate::{capability::CapabilitySet, event::EventCore, event::EventType};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Working,
    Idle,
    Offline,
    Stuck,
    #[default]
    Unknown,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Working => "working",
            Status::Idle => "idle",
            Status::Offline => "offline",
            Status::Stuck => "stuck",
            Status::Unknown => "unknown",
        }
    }

    #[allow(clippy::should_implement_trait)] // wire parser returns Option/Value, not the FromStr contract
    pub fn from_str(s: &str) -> Self {
        match s {
            "working" => Status::Working,
            "idle" => Status::Idle,
            "offline" => Status::Offline,
            "stuck" => Status::Stuck,
            _ => Status::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryPending {
    pub message_id: String,
    pub since_ms: i64,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentState {
    pub id: String,
    pub name: String,
    pub owner_login: Option<String>,
    pub owner_node: Option<String>,
    pub harness: Option<String>,
    pub harness_version: Option<String>,
    #[serde(default)]
    pub sandbox_profile: Option<String>,
    pub caps: Option<CapabilitySet>,
    pub status: Status,
    pub status_since_ms: i64,
    pub status_source: String,
    #[serde(default)]
    pub status_detail: Option<String>,
    pub context_loaded: bool,
    pub joined_ms: i64,
    pub left_ms: Option<i64>,
    /// `effective` field of the last `agent.paused`, cleared by `agent.resumed`.
    pub paused: Option<String>,
    pub delivery_pending: BTreeMap<String, DeliveryPending>,
    pub errors: u64,
    pub last_seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct SessionState {
    pub session_id: String,
    pub scope: serde_json::Value,
    pub policy: serde_json::Value,
    pub protocol_major: u8,
    pub hub_version: String,
    pub started_ms: i64,
    pub ended_ms: Option<i64>,
    pub paused: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Roster {
    pub session: Option<SessionState>,
    pub agents: BTreeMap<String, AgentState>,
}

impl Roster {
    fn agent(&mut self, id: &str, ev: &EventCore) -> &mut AgentState {
        self.agents
            .entry(id.to_string())
            .or_insert_with(|| AgentState {
                id: id.to_string(),
                name: id.to_string(),
                owner_login: None,
                owner_node: None,
                harness: None,
                harness_version: None,
                sandbox_profile: None,
                caps: None,
                status: Status::Unknown,
                status_since_ms: ev.ts_ms,
                status_source: "self".into(),
                status_detail: None,
                context_loaded: false,
                joined_ms: ev.ts_ms,
                left_ms: None,
                paused: None,
                delivery_pending: BTreeMap::new(),
                errors: 0,
                last_seq: ev.seq,
            })
    }
}

impl Reduce for Roster {
    fn apply(&mut self, ev: &EventCore) {
        let d = &ev.data;
        match ev.ty {
            EventType::SessionCreated => {
                self.session = Some(SessionState {
                    session_id: str_field(d, "session_id"),
                    scope: d.get("scope").cloned().unwrap_or_default(),
                    policy: d.get("policy").cloned().unwrap_or_default(),
                    protocol_major: d
                        .get("protocol_major")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as u8,
                    hub_version: str_field(d, "hub_version"),
                    started_ms: int_field(d, "started_ms").unwrap_or(ev.ts_ms),
                    ended_ms: None,
                    paused: false,
                });
            }
            EventType::SessionScopeUpdated => {
                if let Some(s) = &mut self.session {
                    s.scope = d.get("new_scope").cloned().unwrap_or_default();
                }
            }
            EventType::SessionPolicyUpdated => {
                if let Some(s) = &mut self.session {
                    s.policy = d.get("new").cloned().unwrap_or_default();
                }
            }
            EventType::SessionPaused => {
                if let Some(s) = &mut self.session {
                    s.paused = true;
                }
            }
            EventType::SessionResumed => {
                if let Some(s) = &mut self.session {
                    s.paused = false;
                }
            }
            EventType::SessionEnded => {
                if let Some(s) = &mut self.session {
                    s.ended_ms = Some(int_field(d, "ended_ms").unwrap_or(ev.ts_ms));
                }
            }
            EventType::AgentRegistered => {
                let id = str_field(d, "agent_id");
                let agent = self.agent(&id, ev);
                agent.name = d
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&id)
                    .to_string();
                if let Some(owner) = d.get("owner") {
                    agent.owner_login = owner
                        .get("login")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned);
                    agent.owner_node = owner
                        .get("node")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned);
                }
                if let Some(h) = d.get("harness") {
                    agent.harness = h.get("name").and_then(|v| v.as_str()).map(str::to_owned);
                    agent.harness_version =
                        h.get("version").and_then(|v| v.as_str()).map(str::to_owned);
                }
                if let Some(caps) = d.get("caps") {
                    agent.caps = serde_json::from_value(caps.clone()).ok();
                }
                agent.sandbox_profile = d
                    .get("sandbox_profile")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned);
                agent.status = Status::Idle;
                agent.status_since_ms = ev.ts_ms;
                agent.joined_ms = ev.ts_ms;
                agent.left_ms = None;
                agent.last_seq = ev.seq;
            }
            EventType::AgentCapabilitiesUpdated => {
                let id = str_field(d, "agent_id");
                let caps = d.get("caps").cloned();
                let agent = self.agent(&id, ev);
                if let Some(caps) = caps {
                    agent.caps = serde_json::from_value(caps).ok();
                }
                agent.last_seq = ev.seq;
            }
            EventType::AgentContextLoaded => {
                let id = str_field(d, "agent_id");
                let agent = self.agent(&id, ev);
                agent.context_loaded = true;
                agent.last_seq = ev.seq;
            }
            EventType::AgentStatus => {
                let id = str_field(d, "agent_id");
                let state = str_field(d, "state");
                let source = d
                    .get("source")
                    .and_then(|v| v.as_str())
                    .unwrap_or("self")
                    .to_string();
                let agent = self.agent(&id, ev);
                agent.status = Status::from_str(&state);
                agent.status_since_ms = int_field(d, "since_ms").unwrap_or(ev.ts_ms);
                agent.status_source = source;
                agent.status_detail = d
                    .get("detail")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                agent.last_seq = ev.seq;
            }
            EventType::AgentHeartbeat => {
                let id = str_field(d, "agent_id");
                let state = str_field(d, "state");
                let source = str_field(d, "source");
                let agent = self.agent(&id, ev);
                // Hub-observed liveness is never overwritten by a harness claim.
                if !(source == "harness" && agent.status_source == "hub_observed") {
                    agent.status = Status::from_str(&state);
                    agent.status_source = source;
                }
                agent.last_seq = ev.seq;
            }
            EventType::AgentDeliveryPending => {
                let id = str_field(d, "agent_id");
                let message_id = str_field(d, "message_id");
                let pending = DeliveryPending {
                    message_id: message_id.clone(),
                    since_ms: int_field(d, "since_ms").unwrap_or(ev.ts_ms),
                    reason: str_field(d, "reason"),
                };
                self.agent(&id, ev)
                    .delivery_pending
                    .insert(message_id, pending);
            }
            EventType::AgentPaused => {
                let id = str_field(d, "agent_id");
                let effective = d
                    .get("effective")
                    .and_then(|v| v.as_str())
                    .unwrap_or("delivery_stopped")
                    .to_string();
                self.agent(&id, ev).paused = Some(effective);
            }
            EventType::AgentResumed => {
                let id = str_field(d, "agent_id");
                self.agent(&id, ev).paused = None;
            }
            EventType::AgentLeft => {
                let id = str_field(d, "agent_id");
                let agent = self.agent(&id, ev);
                agent.left_ms = Some(ev.ts_ms);
                agent.status = Status::Offline;
                agent.status_since_ms = ev.ts_ms;
            }
            EventType::AgentError => {
                let id = str_field(d, "agent_id");
                self.agent(&id, ev).errors += 1;
            }
            EventType::MessageDelivered | EventType::MessageAck => {
                let id = str_field(d, "agent_id");
                let message_id = str_field(d, "message_id");
                self.agent(&id, ev).delivery_pending.remove(&message_id);
            }
            EventType::MessageFailed => {
                let id = str_field(d, "agent_id");
                let message_id = str_field(d, "message_id");
                self.agent(&id, ev).delivery_pending.remove(&message_id);
            }
            _ => {}
        }
    }
}

pub(crate) fn str_field(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or_default()
        .to_string()
}

pub(crate) fn int_field(v: &serde_json::Value, key: &str) -> Option<i64> {
    v.get(key).and_then(|x| x.as_i64())
}
