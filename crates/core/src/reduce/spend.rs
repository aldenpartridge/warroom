use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Reduce, roster::str_field};
use crate::event::{EventCore, EventType};

/// A quantity that either has a measured value or is honestly unknown.
/// Unknown never decays into a number: an estimate would be fake telemetry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Amount {
    Known(i64),
    #[default]
    Unknown,
}

impl Amount {
    #[allow(clippy::should_implement_trait)] // wire parser returns Option/Value, not the FromStr contract
    pub fn add(self, delta: Option<i64>) -> Amount {
        match (self, delta) {
            (Amount::Known(a), Some(d)) => Amount::Known(a + d),
            (_, Some(d)) => Amount::Known(d),
            (a, None) => a,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSpend {
    pub tokens_in: Amount,
    pub tokens_out: Amount,
    pub cache_read: Amount,
    pub cache_write: Amount,
    /// Cost in minor units (cents) to keep the report integer-only.
    pub cost_minor: Amount,
    pub currency: Option<String>,
    pub source: String,
    pub updated_ms: i64,
}

impl Default for AgentSpend {
    fn default() -> Self {
        Self {
            tokens_in: Amount::Unknown,
            tokens_out: Amount::Unknown,
            cache_read: Amount::Unknown,
            cache_write: Amount::Unknown,
            cost_minor: Amount::Unknown,
            currency: None,
            source: "unknown".into(),
            updated_ms: 0,
        }
    }
}

/// Per-agent spend plus coverage `(reporting, total)`: how many agents actually
/// report usage out of how many are registered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spend {
    pub by_agent: BTreeMap<String, AgentSpend>,
    pub reporting: u32,
    pub total: u32,
}

impl Spend {
    pub fn coverage(&self) -> (u32, u32) {
        (self.reporting, self.total)
    }
}

impl Reduce for Spend {
    fn apply(&mut self, ev: &EventCore) {
        let d = &ev.data;
        match ev.ty {
            EventType::AgentRegistered => {
                let id = str_field(d, "agent_id");
                if self.by_agent.insert(id, AgentSpend::default()).is_none() {
                    self.total += 1;
                }
            }
            EventType::AgentUsage => {
                let id = str_field(d, "agent_id");
                let source = d
                    .get("source")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let entry = self.by_agent.entry(id).or_default();
                if source == "unknown" {
                    *entry = AgentSpend {
                        source,
                        updated_ms: ev.ts_ms,
                        ..Default::default()
                    };
                    self.recount();
                    return;
                }
                entry.tokens_in = entry
                    .tokens_in
                    .add(d.get("tokens_in").and_then(|v| v.as_i64()));
                entry.tokens_out = entry
                    .tokens_out
                    .add(d.get("tokens_out").and_then(|v| v.as_i64()));
                entry.cache_read = entry
                    .cache_read
                    .add(d.get("cache_read").and_then(|v| v.as_i64()));
                entry.cache_write = entry
                    .cache_write
                    .add(d.get("cache_write").and_then(|v| v.as_i64()));
                if let Some(usd) = d.get("cost_usd").and_then(|v| v.as_f64()) {
                    // Minor units, rounded once, integer-only downstream.
                    entry.cost_minor = entry.cost_minor.add(Some((usd * 100.0).round() as i64));
                }
                if let Some(cur) = d.get("currency").and_then(|v| v.as_str()) {
                    entry.currency = Some(cur.to_string());
                }
                entry.source = source;
                entry.updated_ms = ev.ts_ms;
                self.recount();
            }
            _ => {}
        }
    }
}

impl Spend {
    fn recount(&mut self) {
        self.reporting = self
            .by_agent
            .values()
            .filter(|s| s.source != "unknown")
            .count() as u32;
    }
}
