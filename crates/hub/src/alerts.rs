//! Alert detection: no progress, ping-pong loops, spend thresholds and duplicate
//! work. Pure functions over events and projections; the hub appends what they emit.
//!
//! Rules that keep this honest:
//! - unknown usage never becomes a number (`Amount::Unknown` is not a zero);
//! - a detection is deduplicated by a stable key, so a restart does not re-alert;
//! - auto-pause is an event plus a flag, never a hidden mute.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use serde_json::json;
use warroom_core::{
    EventCore, EventType, Projections,
    reduce::{Amount, Column},
};

#[derive(Debug, Clone)]
pub struct DetectorConfig {
    pub soft_no_progress_ms: i64,
    pub hard_no_progress_ms: i64,
    pub loop_window_ms: i64,
    pub loop_messages: usize,
    pub loop_similarity: f64,
    pub duplicate_similarity: f64,
    pub spend_warn_minor: i64,
}

impl Default for DetectorConfig {
    fn default() -> Self {
        Self {
            soft_no_progress_ms: 10 * 60 * 1000,
            hard_no_progress_ms: 25 * 60 * 1000,
            loop_window_ms: 5 * 60 * 1000,
            loop_messages: 6,
            loop_similarity: 0.85,
            duplicate_similarity: 0.6,
            spend_warn_minor: 500,
        }
    }
}

/// An action the hub turns into an event. Nothing here is applied silently.
#[derive(Debug, Clone, PartialEq)]
pub enum Detection {
    AlertRaised {
        alert_id: String,
        kind: &'static str,
        severity: &'static str,
        subject: serde_json::Value,
        evidence: serde_json::Value,
        explain: String,
    },
    AlertResolved {
        alert_id: String,
        resolution: String,
    },
    LoopDetected {
        agents: Vec<String>,
        window_ms: i64,
        messages: usize,
        similarity: f64,
        sample_seqs: Vec<i64>,
    },
    DuplicateWork {
        agents: Vec<String>,
        tasks: Vec<String>,
        features: Vec<&'static str>,
        score: f64,
        explain: String,
    },
    AgentPaused {
        agent_id: String,
        reason: String,
    },
}

/// The fields of one alert, grouped so `raise` stays readable.
struct AlertSpec {
    kind: &'static str,
    severity: &'static str,
    subject: serde_json::Value,
    evidence: serde_json::Value,
    explain: String,
}

#[derive(Debug)]
struct RecentMessage {
    seq: i64,
    ts_ms: i64,
    from: String,
    text: String,
}

#[derive(Debug, Default)]
pub struct Detector {
    cfg: DetectorConfig,
    last_progress: HashMap<String, i64>,
    raised: HashSet<String>,
    recent: VecDeque<RecentMessage>,
    claims: VecDeque<(i64, String, String, String)>, // ts, task, agent, approach
    seen_seqs: HashSet<i64>,
}

fn stable_id(key: &str) -> String {
    format!("al_{}", &warroom_store::sha256_hex(key.as_bytes())[..12])
}

impl Detector {
    pub fn new(cfg: DetectorConfig) -> Self {
        Self {
            cfg,
            ..Default::default()
        }
    }

    /// Feeds one event. Only content-bearing events move the no-progress clock.
    pub fn observe(&mut self, ev: &EventCore) {
        if !self.seen_seqs.insert(ev.seq) {
            return;
        }
        let agent = ev
            .data
            .get("agent_id")
            .and_then(|v| v.as_str())
            .unwrap_or_else(|| ev.actor.as_str());
        match ev.ty {
            EventType::MessageSent => {
                let from = ev
                    .data
                    .get("from")
                    .and_then(|v| v.as_str())
                    .unwrap_or(ev.actor.as_str())
                    .to_string();
                let text = ev
                    .data
                    .get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if !text.is_empty() {
                    self.recent.push_back(RecentMessage {
                        seq: ev.seq,
                        ts_ms: ev.ts_ms,
                        from: from.clone(),
                        text,
                    });
                }
                self.last_progress.insert(from, ev.ts_ms);
            }
            EventType::TaskClaimed => {
                self.claims.push_back((
                    ev.ts_ms,
                    ev.data
                        .get("task_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    ev.data
                        .get("agent_id")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    ev.data
                        .get("approach")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                ));
                self.last_progress.insert(agent.to_string(), ev.ts_ms);
            }
            EventType::AgentRegistered
            | EventType::AgentHeartbeat
            | EventType::AgentUsage
            | EventType::AgentStatus
            | EventType::TaskSolved
            | EventType::TaskCreated
            | EventType::EvidenceAdded => {
                self.last_progress.insert(agent.to_string(), ev.ts_ms);
            }
            _ => {}
        }
    }

    /// Evaluates every rule at `now_ms`. Deduplicated by stable key.
    pub fn evaluate(&mut self, p: &Projections, now_ms: i64) -> Vec<Detection> {
        let mut out = Vec::new();
        self.trim(now_ms);
        self.no_progress(p, now_ms, &mut out);
        self.loops(now_ms, &mut out);
        self.spend(p, &mut out);
        self.duplicates(p, &mut out);
        out
    }

    fn trim(&mut self, now_ms: i64) {
        let cutoff = now_ms - self.cfg.loop_window_ms;
        while self.recent.front().is_some_and(|m| m.ts_ms < cutoff) {
            self.recent.pop_front();
        }
        let claim_cutoff = now_ms - self.cfg.loop_window_ms;
        while self.claims.front().is_some_and(|c| c.0 < claim_cutoff) {
            self.claims.pop_front();
        }
    }

    fn raise(&mut self, out: &mut Vec<Detection>, key: &str, spec: AlertSpec) -> bool {
        if !self.raised.insert(key.to_string()) {
            return false;
        }
        out.push(Detection::AlertRaised {
            alert_id: stable_id(key),
            kind: spec.kind,
            severity: spec.severity,
            subject: spec.subject,
            evidence: spec.evidence,
            explain: spec.explain,
        });
        true
    }

    fn no_progress(&mut self, p: &Projections, now_ms: i64, out: &mut Vec<Detection>) {
        for (id, agent) in &p.roster.agents {
            if agent.left_ms.is_some() || agent.paused.is_some() {
                continue;
            }
            let since = self
                .last_progress
                .get(id)
                .copied()
                .unwrap_or(agent.status_since_ms.max(agent.joined_ms));
            let idle = now_ms - since;
            if idle >= self.cfg.hard_no_progress_ms {
                let key = format!("stuck:hard:{id}");
                if self.raise(
                    out,
                    &key,
                    AlertSpec {
                        kind: "stuck",
                        severity: "hard",
                        subject: json!({"agent_id": id}),
                        evidence: json!({"idle_ms": idle}),
                        explain: format!("{id} has made no progress for {} min", idle / 60_000),
                    },
                ) {
                    out.push(Detection::AgentPaused {
                        agent_id: id.clone(),
                        reason: "no progress (hard threshold)".into(),
                    });
                }
            } else if idle >= self.cfg.soft_no_progress_ms {
                self.raise(
                    out,
                    &format!("stuck:soft:{id}"),
                    AlertSpec {
                        kind: "stuck",
                        severity: "warn",
                        subject: json!({"agent_id": id}),
                        evidence: json!({"idle_ms": idle}),
                        explain: format!("{id} has made no progress for {} min", idle / 60_000),
                    },
                );
            }
        }
    }

    fn loops(&mut self, now_ms: i64, out: &mut Vec<Detection>) {
        let msgs: Vec<&RecentMessage> = self.recent.iter().collect();
        if msgs.len() < self.cfg.loop_messages {
            return;
        }
        let tail = &msgs[msgs.len() - self.cfg.loop_messages..];
        let agents: BTreeSet<&str> = tail.iter().map(|m| m.from.as_str()).collect();
        if agents.len() < 2 {
            return;
        }
        let sim = average_similarity(tail.iter().map(|m| m.text.as_str()));
        if sim < self.cfg.loop_similarity {
            return;
        }
        let key = format!(
            "loop:{}:{}",
            tail.first().map(|m| m.seq).unwrap_or(0),
            tail.last().map(|m| m.seq).unwrap_or(0)
        );
        if !self.raised.insert(key.clone()) {
            return;
        }
        let samples: Vec<i64> = tail.iter().map(|m| m.seq).collect();
        out.push(Detection::LoopDetected {
            agents: agents.iter().map(|s| s.to_string()).collect(),
            window_ms: now_ms - tail[0].ts_ms,
            messages: tail.len(),
            similarity: sim,
            sample_seqs: samples,
        });
        out.push(Detection::AlertRaised {
            alert_id: stable_id(&key),
            kind: "loop",
            severity: "warn",
            subject: json!({"agents": agents}),
            evidence: json!({"similarity": sim}),
            explain: format!(
                "{} messages in a row between {} with {:.0}% similarity",
                self.cfg.loop_messages,
                agents.iter().copied().collect::<Vec<_>>().join(" and "),
                sim * 100.0
            ),
        });
    }

    fn spend(&mut self, p: &Projections, out: &mut Vec<Detection>) {
        for (id, s) in &p.spend.by_agent {
            // Only a measured number can cross a threshold.
            let Amount::Known(minor) = s.cost_minor else {
                continue;
            };
            if minor >= self.cfg.spend_warn_minor {
                self.raise(
                    out,
                    &format!("spend:{id}:{}", minor / self.cfg.spend_warn_minor),
                    AlertSpec {
                        kind: "spend",
                        severity: "warn",
                        subject: json!({"agent_id": id}),
                        evidence: json!({"cost_minor": minor, "source": s.source}),
                        explain: format!("{id} reports {} minor units of spend", minor),
                    },
                );
            }
        }
    }

    fn duplicates(&mut self, p: &Projections, out: &mut Vec<Detection>) {
        let claims: Vec<(String, String, String)> = self
            .claims
            .iter()
            .map(|(_, task, agent, approach)| (task.clone(), agent.clone(), approach.clone()))
            .filter(|(task, agent, _)| {
                p.board
                    .tasks
                    .get(task)
                    .map(|t| {
                        t.state != Column::Solved && t.claims.iter().any(|c| &c.agent_id == agent)
                    })
                    .unwrap_or(false)
            })
            .collect();
        for i in 0..claims.len() {
            for j in i + 1..claims.len() {
                let (ta, aa, pa) = &claims[i];
                let (tb, ab, pb) = &claims[j];
                if aa == ab {
                    continue;
                }
                let sim = similarity(pa, pb);
                let same_task = ta == tb;
                if sim < self.cfg.duplicate_similarity && !same_task {
                    continue;
                }
                let score = if same_task { (sim + 0.5).min(1.0) } else { sim };
                if score < self.cfg.duplicate_similarity {
                    continue;
                }
                let key = format!(
                    "dup:{:?}:{:?}:{}",
                    sorted(aa, ab),
                    sorted(ta, tb),
                    (score * 100.0) as i64 / 10
                );
                if !self.raised.insert(key.clone()) {
                    continue;
                }
                let mut features = Vec::new();
                if same_task {
                    features.push("target");
                }
                if sim >= self.cfg.duplicate_similarity {
                    features.push("approach");
                }
                out.push(Detection::DuplicateWork {
                    agents: sorted(aa, ab),
                    tasks: sorted(ta, tb),
                    features,
                    score,
                    explain: format!(
                        "{} and {} are working on {} with {}% similar approaches",
                        aa,
                        ab,
                        if same_task {
                            ta.as_str()
                        } else {
                            "overlapping tasks"
                        },
                        (sim * 100.0) as i64
                    ),
                });
                out.push(Detection::AlertRaised {
                    alert_id: stable_id(&key),
                    kind: "duplicate_work",
                    severity: "info",
                    subject: json!({"agents": sorted(aa, ab)}),
                    evidence: json!({"score": score}),
                    explain: format!("{} and {} may be duplicating work", aa, ab),
                });
            }
        }
    }
}

fn sorted(a: &str, b: &str) -> Vec<String> {
    let mut v = vec![a.to_string(), b.to_string()];
    v.sort();
    v
}

fn shingles(text: &str) -> HashSet<String> {
    let words: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let mut set = HashSet::new();
    if words.len() < 3 {
        for w in words {
            set.insert(w);
        }
        return set;
    }
    for w in words.windows(3) {
        set.insert(w.join(" "));
    }
    set
}

fn words(text: &str) -> HashSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Word overlap catches short paraphrases; shingle overlap catches reordered prose.
fn similarity(a: &str, b: &str) -> f64 {
    jaccard(&shingles(a), &shingles(b)).max(jaccard(&words(a), &words(b)))
}

fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let inter = a.intersection(b).count() as f64;
    let union = a.union(b).count() as f64;
    if union == 0.0 { 0.0 } else { inter / union }
}

fn average_similarity<'a>(texts: impl Iterator<Item = &'a str>) -> f64 {
    let sets: Vec<HashSet<String>> = texts.map(shingles).collect();
    let mut total = 0.0;
    let mut n = 0;
    for i in 1..sets.len() {
        total += jaccard(&sets[i - 1], &sets[i]);
        n += 1;
    }
    if n == 0 { 0.0 } else { total / n as f64 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use warroom_core::{Actor, reduce::Projections};

    fn ev(seq: i64, ts: i64, ty: EventType, data: serde_json::Value) -> EventCore {
        EventCore {
            seq,
            ts_ms: ts,
            ty,
            actor: Actor::id("ag_a"),
            data,
        }
    }

    fn projections(events: &[EventCore]) -> Projections {
        Projections::from_log(events.iter())
    }

    #[test]
    fn no_progress_soft_then_hard_then_pause_is_deduplicated() {
        let start = 1_000_000;
        let registered = ev(
            1,
            start,
            EventType::AgentRegistered,
            json!({"agent_id": "ag_a", "name": "a"}),
        );
        let status = ev(
            2,
            start,
            EventType::AgentStatus,
            json!({"agent_id": "ag_a", "state": "working"}),
        );
        let p = projections(&[registered.clone(), status.clone()]);
        let mut d = Detector::new(DetectorConfig::default());
        d.observe(&registered);
        d.observe(&status);
        assert!(d.evaluate(&p, start + 9 * 60_000).is_empty());
        let soft = d.evaluate(&p, start + 11 * 60_000);
        assert_eq!(soft.len(), 1);
        assert!(matches!(
            &soft[0],
            Detection::AlertRaised {
                severity: "warn",
                ..
            }
        ));
        assert!(
            d.evaluate(&p, start + 12 * 60_000).is_empty(),
            "soft alert is raised once"
        );
        let hard = d.evaluate(&p, start + 26 * 60_000);
        assert!(
            hard.iter()
                .any(|x| matches!(x, Detection::AgentPaused { .. }))
        );
    }

    #[test]
    fn ping_pong_loop_is_detected_once() {
        let mut d = Detector::new(DetectorConfig::default());
        let mut events = vec![
            ev(
                1,
                0,
                EventType::AgentRegistered,
                json!({"agent_id": "ag_a"}),
            ),
            ev(
                2,
                0,
                EventType::AgentRegistered,
                json!({"agent_id": "ag_b"}),
            ),
        ];
        for i in 0..6 {
            let from = if i % 2 == 0 { "ag_a" } else { "ag_b" };
            let e = ev(
                10 + i,
                1000 + i,
                EventType::MessageSent,
                json!({"from": from, "text": "can you check the login page again please"}),
            );
            d.observe(&e);
            events.push(e);
        }
        let p = projections(&events);
        let found = d.evaluate(&p, 2000);
        assert!(
            found
                .iter()
                .any(|x| matches!(x, Detection::LoopDetected { .. }))
        );
        assert!(
            d.evaluate(&p, 2100)
                .iter()
                .all(|x| !matches!(x, Detection::LoopDetected { .. }))
        );
    }

    #[test]
    fn unknown_spend_never_crosses_a_threshold() {
        let events = vec![
            ev(
                1,
                0,
                EventType::AgentRegistered,
                json!({"agent_id": "ag_a"}),
            ),
            ev(
                2,
                0,
                EventType::AgentUsage,
                json!({"agent_id": "ag_a", "source": "unknown"}),
            ),
        ];
        let p = projections(&events);
        let mut d = Detector::new(DetectorConfig::default());
        for e in &events {
            d.observe(e);
        }
        assert!(d.evaluate(&p, 1000).is_empty());

        let events = vec![
            ev(
                1,
                0,
                EventType::AgentRegistered,
                json!({"agent_id": "ag_a"}),
            ),
            ev(
                2,
                0,
                EventType::AgentUsage,
                json!({"agent_id": "ag_a", "source": "harness", "cost_usd": 9.0}),
            ),
        ];
        let p = projections(&events);
        let mut d = Detector::new(DetectorConfig::default());
        for e in &events {
            d.observe(e);
        }
        assert!(
            d.evaluate(&p, 1000)
                .iter()
                .any(|x| matches!(x, Detection::AlertRaised { kind: "spend", .. }))
        );
    }

    #[test]
    fn similar_claims_on_the_same_task_are_duplicate_work() {
        let mut d = Detector::new(DetectorConfig::default());
        let events = vec![
            ev(
                1,
                0,
                EventType::TaskCreated,
                json!({"task_id": "T-1", "title": "login"}),
            ),
            ev(
                2,
                1,
                EventType::TaskClaimed,
                json!({"task_id": "T-1", "agent_id": "ag_a", "claim_id": "c1", "approach": "sql injection on the login form"}),
            ),
            ev(
                3,
                2,
                EventType::TaskClaimed,
                json!({"task_id": "T-1", "agent_id": "ag_b", "claim_id": "c2", "approach": "sql injection on login form"}),
            ),
        ];
        for e in &events {
            d.observe(e);
        }
        let p = projections(&events);
        let found = d.evaluate(&p, 100);
        assert!(found.iter().any(|x| matches!(x, Detection::DuplicateWork { features, .. } if features.contains(&"approach"))));
    }
}
