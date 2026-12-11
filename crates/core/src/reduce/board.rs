use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    Reduce,
    roster::{int_field, str_field},
};
use crate::event::{EventCore, EventType};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Column {
    #[default]
    Open,
    Claimed,
    InProgress,
    Blocked,
    Solved,
}

impl Column {
    pub fn as_str(self) -> &'static str {
        match self {
            Column::Open => "open",
            Column::Claimed => "claimed",
            Column::InProgress => "in_progress",
            Column::Blocked => "blocked",
            Column::Solved => "solved",
        }
    }

    #[allow(clippy::should_implement_trait)] // wire parser returns Option/Value, not the FromStr contract
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "open" => Some(Column::Open),
            "claimed" => Some(Column::Claimed),
            "in_progress" => Some(Column::InProgress),
            "blocked" => Some(Column::Blocked),
            "solved" => Some(Column::Solved),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claim {
    pub agent_id: String,
    pub claim_id: String,
    pub approach: String,
    pub expires_ms: Option<i64>,
    pub task_version: Option<i64>,
    pub note: Option<String>,
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    #[serde(default)]
    pub evidence_id: String,
    pub by: String,
    pub at_ms: i64,
    pub why: Option<String>,
    pub confidence: String,
    pub sources: Vec<String>,
    pub verdict: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Solution {
    pub by: String,
    pub evidence_id: Option<String>,
    pub at_ms: i64,
    pub summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskState {
    pub id: String,
    pub title: String,
    pub description: String,
    pub priority: String,
    pub done_when: Option<String>,
    pub platform_ref: Option<serde_json::Value>,
    pub paths: Vec<String>,
    pub state: Column,
    pub claims: Vec<Claim>,
    pub evidence: Vec<String>,
    pub proposed: Option<Proposal>,
    pub solution: Option<Solution>,
    pub blocked_on: Option<String>,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub version: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformChallenge {
    pub platform: String,
    pub ext_id: String,
    pub name: String,
    pub category: String,
    pub points: i64,
    pub solves: Option<i64>,
    pub state: String,
    pub task_id: Option<String>,
    pub updated_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    pub tasks: BTreeMap<String, TaskState>,
    pub challenges: BTreeMap<String, PlatformChallenge>,
}

impl Board {
    fn task(&mut self, id: &str, ev: &EventCore) -> &mut TaskState {
        self.tasks
            .entry(id.to_string())
            .or_insert_with(|| TaskState {
                id: id.to_string(),
                title: id.to_string(),
                description: String::new(),
                priority: "normal".into(),
                done_when: None,
                platform_ref: None,
                paths: Vec::new(),
                state: Column::Open,
                claims: Vec::new(),
                evidence: Vec::new(),
                proposed: None,
                solution: None,
                blocked_on: None,
                created_ms: ev.ts_ms,
                updated_ms: ev.ts_ms,
                version: 0,
            })
    }
}

impl Reduce for Board {
    fn apply(&mut self, ev: &EventCore) {
        let d = &ev.data;
        match ev.ty {
            EventType::TaskCreated => {
                let id = str_field(d, "task_id");
                let task = self.task(&id, ev);
                task.title = d
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&id)
                    .to_string();
                task.description = str_field(d, "description");
                task.priority = d
                    .get("priority")
                    .and_then(|v| v.as_str())
                    .unwrap_or("normal")
                    .to_string();
                task.done_when = d
                    .get("done_when")
                    .and_then(|v| v.as_str())
                    .map(str::to_owned);
                task.platform_ref = d.get("platform_ref").cloned();
                task.paths = string_array(d.get("paths"));
                task.created_ms = ev.ts_ms;
                task.updated_ms = ev.ts_ms;
                task.version += 1;
            }
            EventType::TaskUpdated => {
                let id = str_field(d, "task_id");
                let changed = d.get("changed").cloned().unwrap_or_default();
                let task = self.task(&id, ev);
                if let Some(t) = changed.get("title").and_then(|v| v.as_str()) {
                    task.title = t.to_string();
                }
                if let Some(t) = changed.get("description").and_then(|v| v.as_str()) {
                    task.description = t.to_string();
                }
                if let Some(t) = changed.get("priority").and_then(|v| v.as_str()) {
                    task.priority = t.to_string();
                }
                if let Some(paths) = changed.get("paths") {
                    task.paths = string_array(Some(paths));
                }
                if let Some(p) = changed.get("proposed") {
                    if p.get("verdict").is_some() && p.get("evidence_id").is_none() {
                        if let Some(proposal) = &mut task.proposed {
                            proposal.verdict =
                                p.get("verdict").and_then(|v| v.as_str()).map(str::to_owned);
                        }
                    } else {
                        task.proposed = Some(Proposal {
                            evidence_id: str_field(p, "evidence_id"),
                            by: str_field(p, "by"),
                            at_ms: ev.ts_ms,
                            why: p.get("why").and_then(|v| v.as_str()).map(str::to_owned),
                            confidence: p
                                .get("confidence")
                                .and_then(|v| v.as_str())
                                .unwrap_or("not reported")
                                .to_string(),
                            sources: string_array(p.get("sources")),
                            verdict: None,
                        });
                    }
                }
                if let Some(r) = changed.get("review")
                    && let Some(proposal) = &mut task.proposed
                {
                    proposal.verdict = r.get("verdict").and_then(|v| v.as_str()).map(str::to_owned);
                }
                task.updated_ms = ev.ts_ms;
                task.version += 1;
            }
            EventType::TaskClaimed => {
                let id = str_field(d, "task_id");
                let claim = Claim {
                    agent_id: str_field(d, "agent_id"),
                    claim_id: str_field(d, "claim_id"),
                    approach: str_field(d, "approach"),
                    expires_ms: int_field(d, "expires_ms"),
                    task_version: int_field(d, "task_version"),
                    note: d.get("note").and_then(|v| v.as_str()).map(str::to_owned),
                    at_ms: ev.ts_ms,
                };
                let task = self.task(&id, ev);
                task.claims.retain(|c| c.claim_id != claim.claim_id);
                task.claims.push(claim);
                if task.state == Column::Open {
                    task.state = Column::Claimed;
                }
                task.updated_ms = ev.ts_ms;
                task.version += 1;
            }
            EventType::TaskReleased => {
                let id = str_field(d, "task_id");
                let agent = str_field(d, "agent_id");
                let task = self.task(&id, ev);
                task.claims.retain(|c| c.agent_id != agent);
                if task.state != Column::Solved {
                    task.state = if task.claims.is_empty() {
                        Column::Open
                    } else {
                        Column::Claimed
                    };
                }
                task.updated_ms = ev.ts_ms;
                task.version += 1;
            }
            EventType::TaskStateChanged => {
                let id = str_field(d, "task_id");
                let to = str_field(d, "to");
                let task = self.task(&id, ev);
                if let Some(col) = Column::from_str(&to) {
                    task.state = col;
                }
                task.updated_ms = ev.ts_ms;
                task.version += 1;
            }
            EventType::TaskBlocked => {
                let id = str_field(d, "task_id");
                let blocked_on = str_field(d, "blocked_on");
                let task = self.task(&id, ev);
                task.state = Column::Blocked;
                task.blocked_on = Some(blocked_on);
                task.updated_ms = ev.ts_ms;
                task.version += 1;
            }
            EventType::TaskClaimExpired => {
                let id = str_field(d, "task_id");
                let claim_id = str_field(d, "claim_id");
                let task = self.task(&id, ev);
                task.claims.retain(|c| c.claim_id != claim_id);
                if task.state == Column::Claimed && task.claims.is_empty() {
                    task.state = Column::Open;
                }
                task.updated_ms = ev.ts_ms;
                task.version += 1;
            }
            EventType::TaskSolved => {
                let id = str_field(d, "task_id");
                let solution = Solution {
                    by: str_field(d, "by"),
                    evidence_id: d
                        .get("evidence_id")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                    at_ms: int_field(d, "at_ms").unwrap_or(ev.ts_ms),
                    summary: d.get("summary").and_then(|v| v.as_str()).map(str::to_owned),
                };
                let task = self.task(&id, ev);
                task.state = Column::Solved;
                task.solution = Some(solution);
                task.updated_ms = ev.ts_ms;
                task.version += 1;
            }
            EventType::TaskReopened => {
                let id = str_field(d, "task_id");
                let task = self.task(&id, ev);
                task.state = Column::Open;
                task.solution = None;
                task.updated_ms = ev.ts_ms;
                task.version += 1;
            }
            EventType::EvidenceAdded => {
                let task_id = str_field(d, "task_id");
                let evidence_id = str_field(d, "evidence_id");
                if !task_id.is_empty() {
                    let task = self.task(&task_id, ev);
                    task.evidence.push(evidence_id);
                    task.updated_ms = ev.ts_ms;
                }
            }
            EventType::PlatformChallengeUpserted => {
                let platform = str_field(d, "platform");
                let ext_id = str_field(d, "ext_id");
                let key = format!("{platform}:{ext_id}");
                let task_id = d.get("task_id").and_then(|v| v.as_str()).map(str::to_owned);
                self.challenges.insert(
                    key,
                    PlatformChallenge {
                        platform,
                        ext_id,
                        name: str_field(d, "name"),
                        category: str_field(d, "category"),
                        points: int_field(d, "points").unwrap_or(0),
                        solves: int_field(d, "solves"),
                        state: str_field(d, "state"),
                        task_id,
                        updated_ms: ev.ts_ms,
                    },
                );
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
