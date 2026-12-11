use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    Reduce,
    roster::{int_field, str_field},
};
use crate::event::{EventCore, EventType};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertState {
    pub alert_id: String,
    pub kind: String,
    pub severity: String,
    pub subject: serde_json::Value,
    pub evidence: serde_json::Value,
    pub explain: String,
    pub raised_ms: i64,
    pub resolved_ms: Option<i64>,
    pub resolution: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoopDetection {
    pub agents: Vec<String>,
    pub window_ms: i64,
    pub messages: i64,
    pub similarity: f64,
    pub sample_seqs: Vec<i64>,
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DuplicateDetection {
    pub agents: Vec<String>,
    pub tasks: Vec<String>,
    pub features: Vec<String>,
    pub score: f64,
    pub explain: String,
    pub at_ms: i64,
}

/// Open and resolved alerts plus the detector inputs that produced them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Alerts {
    pub open: BTreeMap<String, AlertState>,
    pub resolved: BTreeMap<String, AlertState>,
    pub loops: Vec<LoopDetection>,
    pub duplicates: Vec<DuplicateDetection>,
    /// Last usage observation per agent; only for agents that report usage.
    pub last_usage_ms: BTreeMap<String, i64>,
    /// Consecutive rate-limit errors per agent, reset on success.
    pub rate_limit_streak: BTreeMap<String, u32>,
}

/// Keep the projection bounded: a replay of a long session must not grow without limit.
const MAX_HISTORY: usize = 256;

impl Reduce for Alerts {
    fn apply(&mut self, ev: &EventCore) {
        let d = &ev.data;
        match ev.ty {
            EventType::AlertRaised => {
                let alert_id = str_field(d, "alert_id");
                self.open.insert(
                    alert_id.clone(),
                    AlertState {
                        alert_id,
                        kind: str_field(d, "kind"),
                        severity: str_field(d, "severity"),
                        subject: d.get("subject").cloned().unwrap_or_default(),
                        evidence: d.get("evidence").cloned().unwrap_or_default(),
                        explain: str_field(d, "explain"),
                        raised_ms: ev.ts_ms,
                        resolved_ms: None,
                        resolution: None,
                    },
                );
            }
            EventType::AlertResolved => {
                let alert_id = str_field(d, "alert_id");
                if let Some(mut alert) = self.open.remove(&alert_id) {
                    alert.resolved_ms = Some(ev.ts_ms);
                    alert.resolution = Some(str_field(d, "resolution"));
                    self.resolved.insert(alert_id, alert);
                    while self.resolved.len() > MAX_HISTORY {
                        let oldest = self.resolved.keys().next().cloned();
                        match oldest {
                            Some(k) => {
                                self.resolved.remove(&k);
                            }
                            None => break,
                        }
                    }
                }
            }
            EventType::LoopDetected => {
                self.loops.push(LoopDetection {
                    agents: string_array(d.get("agents")),
                    window_ms: int_field(d, "window_ms").unwrap_or(0),
                    messages: int_field(d, "messages").unwrap_or(0),
                    similarity: d.get("similarity").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    sample_seqs: d
                        .get("sample_seqs")
                        .and_then(|v| v.as_array())
                        .map(|a| a.iter().filter_map(|x| x.as_i64()).collect())
                        .unwrap_or_default(),
                    at_ms: ev.ts_ms,
                });
                if self.loops.len() > MAX_HISTORY {
                    self.loops.remove(0);
                }
            }
            EventType::DuplicateWorkDetected => {
                self.duplicates.push(DuplicateDetection {
                    agents: string_array(d.get("agents")),
                    tasks: string_array(d.get("tasks")),
                    features: string_array(d.get("features")),
                    score: d.get("score").and_then(|v| v.as_f64()).unwrap_or(0.0),
                    explain: str_field(d, "explain"),
                    at_ms: ev.ts_ms,
                });
                if self.duplicates.len() > MAX_HISTORY {
                    self.duplicates.remove(0);
                }
            }
            EventType::AgentUsage => {
                let agent_id = str_field(d, "agent_id");
                self.last_usage_ms.insert(agent_id, ev.ts_ms);
            }
            EventType::AgentError => {
                let agent_id = str_field(d, "agent_id");
                let code = str_field(d, "code");
                if code == "rate_limited" {
                    *self.rate_limit_streak.entry(agent_id).or_default() += 1;
                }
            }
            EventType::MessageDelivered => {
                let agent_id = str_field(d, "agent_id");
                self.rate_limit_streak.remove(&agent_id);
            }
            _ => {}
        }
    }
}

fn string_array(v: Option<&serde_json::Value>) -> Vec<String> {
    v.and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}
