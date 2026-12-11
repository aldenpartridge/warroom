use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    Reduce,
    roster::{int_field, str_field},
};
use crate::event::{EventCore, EventType};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reveal {
    pub by: String,
    pub field: String,
    pub reason: String,
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub by: String,
    pub verdict: String,
    pub note: Option<String>,
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceState {
    pub evidence_id: String,
    pub task_id: String,
    pub agent_id: String,
    pub kind: String,
    pub blob_sha256: String,
    pub size: i64,
    pub mime: String,
    pub encrypted: bool,
    pub masked: Vec<serde_json::Value>,
    pub sources: Vec<serde_json::Value>,
    pub added_ms: i64,
    pub reveals: Vec<Reveal>,
    pub review: Option<Review>,
}

/// Evidence index: hashes and metadata only; the plaintext never enters the log.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub items: BTreeMap<String, EvidenceState>,
}

impl Reduce for Evidence {
    fn apply(&mut self, ev: &EventCore) {
        let d = &ev.data;
        match ev.ty {
            EventType::EvidenceAdded => {
                let evidence_id = str_field(d, "evidence_id");
                self.items.insert(
                    evidence_id.clone(),
                    EvidenceState {
                        evidence_id,
                        task_id: str_field(d, "task_id"),
                        agent_id: str_field(d, "agent_id"),
                        kind: str_field(d, "kind"),
                        blob_sha256: str_field(d, "blob_sha256"),
                        size: int_field(d, "size").unwrap_or(0),
                        mime: str_field(d, "mime"),
                        encrypted: d
                            .get("encrypted")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false),
                        masked: array(d.get("masked")),
                        sources: array(d.get("sources")),
                        added_ms: ev.ts_ms,
                        reveals: Vec::new(),
                        review: None,
                    },
                );
            }
            EventType::EvidenceRevealed => {
                let evidence_id = str_field(d, "evidence_id");
                if let Some(item) = self.items.get_mut(&evidence_id) {
                    item.reveals.push(Reveal {
                        by: str_field(d, "by"),
                        field: str_field(d, "field"),
                        reason: str_field(d, "reason"),
                        at_ms: ev.ts_ms,
                    });
                }
            }
            EventType::EvidenceReviewed => {
                let evidence_id = str_field(d, "evidence_id");
                if let Some(item) = self.items.get_mut(&evidence_id) {
                    item.review = Some(Review {
                        by: str_field(d, "by"),
                        verdict: str_field(d, "verdict"),
                        note: d.get("note").and_then(|v| v.as_str()).map(str::to_owned),
                        at_ms: ev.ts_ms,
                    });
                }
            }
            _ => {}
        }
    }
}

fn array(v: Option<&serde_json::Value>) -> Vec<serde_json::Value> {
    v.and_then(|v| v.as_array()).cloned().unwrap_or_default()
}
