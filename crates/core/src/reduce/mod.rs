//! Deterministic projections (architecture §5.2).
//!
//! Every reducer implements [`apply`](Reduce::apply) over [`EventCore`], which has no
//! `ext` field: a projection cannot read adapter extensions even by accident.
//! Reducers never touch the clock, randomness, locale or I/O: all non-derivable
//! values arrive as events first.

mod alerts;
mod board;
mod evidence;
mod notify;
mod roster;
mod spend;

use serde::{Deserialize, Serialize};

pub use alerts::{AlertState, Alerts, DuplicateDetection, LoopDetection};
pub use board::{Board, Claim, Column, PlatformChallenge, Proposal, Solution, TaskState};
pub use evidence::{Evidence, EvidenceState, Reveal, Review};
pub use notify::{Notify, NotifyEntry, NotifyState};
pub use roster::{AgentState, DeliveryPending, Roster, SessionState, Status};
pub use spend::{AgentSpend, Amount, Spend};

use crate::event::EventCore;

pub trait Reduce {
    fn apply(&mut self, ev: &EventCore);
}

/// All projections, reduced together. This is the snapshot payload.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Projections {
    pub roster: Roster,
    pub board: Board,
    pub alerts: Alerts,
    pub spend: Spend,
    pub evidence: Evidence,
    pub notify: Notify,
}

impl Projections {
    pub fn apply(&mut self, ev: &EventCore) {
        self.roster.apply(ev);
        self.board.apply(ev);
        self.alerts.apply(ev);
        self.spend.apply(ev);
        self.evidence.apply(ev);
        self.notify.apply(ev);
    }

    /// Folds a log. `reduce(log[0..n])` is bit-identical across runs and machines.
    pub fn from_log<'a>(events: impl IntoIterator<Item = &'a EventCore>) -> Self {
        let mut p = Projections::default();
        for ev in events {
            p.apply(ev);
        }
        p
    }
}
