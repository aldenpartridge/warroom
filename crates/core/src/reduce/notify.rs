use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    Reduce,
    roster::{int_field, str_field},
};
use crate::event::{EventCore, EventType};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum NotifyState {
    Queued,
    Sent {
        status_code: i64,
        latency_ms: i64,
    },
    Failed {
        status_code: Option<i64>,
        error_class: String,
        retry_in_ms: Option<i64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotifyEntry {
    pub id: i64,
    pub seq: i64,
    pub class: String,
    pub dedupe_key: String,
    pub created_ms: i64,
    pub state: NotifyState,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notify {
    pub outbox: BTreeMap<i64, NotifyEntry>,
    /// dedupe key -> outbox id, so one class of notification is never sent twice.
    pub by_dedupe: BTreeMap<String, i64>,
}

/// Bound the outbox the same way the alert history is bounded.
const MAX_OUTBOX: usize = 512;

impl Reduce for Notify {
    fn apply(&mut self, ev: &EventCore) {
        let d = &ev.data;
        match ev.ty {
            EventType::NotifyQueued => {
                let dedupe_key = str_field(d, "dedupe_key");
                if self.by_dedupe.contains_key(&dedupe_key) {
                    return;
                }
                let id = self.outbox.keys().next_back().map(|k| k + 1).unwrap_or(1);
                self.outbox.insert(
                    id,
                    NotifyEntry {
                        id,
                        seq: ev.seq,
                        class: str_field(d, "class"),
                        dedupe_key: dedupe_key.clone(),
                        created_ms: ev.ts_ms,
                        state: NotifyState::Queued,
                    },
                );
                self.by_dedupe.insert(dedupe_key, id);
                while self.outbox.len() > MAX_OUTBOX {
                    let oldest = self.outbox.keys().next().copied();
                    match oldest {
                        Some(k) => {
                            if let Some(entry) = self.outbox.remove(&k) {
                                self.by_dedupe.remove(&entry.dedupe_key);
                            }
                        }
                        None => break,
                    }
                }
            }
            EventType::NotifySent | EventType::NotifyFailed => {
                let class = str_field(d, "class");
                let Some(entry) = self.outbox.values_mut().find(|e| e.class == class) else {
                    return;
                };
                entry.state = if ev.ty == EventType::NotifySent {
                    NotifyState::Sent {
                        status_code: int_field(d, "status_code").unwrap_or(0),
                        latency_ms: int_field(d, "latency_ms").unwrap_or(0),
                    }
                } else {
                    NotifyState::Failed {
                        status_code: int_field(d, "status_code"),
                        error_class: str_field(d, "error_class"),
                        retry_in_ms: int_field(d, "retry_in_ms"),
                    }
                };
            }
            _ => {}
        }
    }
}
