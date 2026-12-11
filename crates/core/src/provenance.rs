use serde::{Deserialize, Serialize};

/// Where content came from. Set by the hub from the authenticated session,
/// never by the client (architecture §6.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Host,
    Agent,
    Peer,
    External,
    System,
}

/// How much untrusted input the content's context includes.
///
/// Monotone: once tainted, always tainted. `Unknown` is not "clean"; it is
/// "the harness cannot say", and the UI treats it as untrusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Taint {
    Clean,
    #[default]
    Tainted,
    Unknown,
}

impl Taint {
    /// The join of two taints: tainted > unknown > clean. Summarizing or
    /// paraphrasing never removes taint, which is exactly this operation.
    pub fn union(self, other: Taint) -> Taint {
        use Taint::*;
        match (self, other) {
            (Tainted, _) | (_, Tainted) => Tainted,
            (Unknown, _) | (_, Unknown) => Unknown,
            (Clean, Clean) => Clean,
        }
    }

    /// Whether this taint is safe to omit from a warning marker.
    pub fn is_clean(self) -> bool {
        self == Taint::Clean
    }
}

/// A bounded reference to what content was derived from (≤8 entries, each ≤256 chars).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum DerivedRef {
    Message { id: String },
    Url { value: String },
    Tool { value: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    pub origin: Origin,
    pub taint: Taint,
    #[serde(default)]
    pub derived_from: Vec<DerivedRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Provenance {
    pub fn new(origin: Origin) -> Self {
        Self {
            origin,
            taint: Taint::default(),
            derived_from: Vec::new(),
            note: None,
        }
    }
}

/// The one assignment path for outbound taint (architecture §6.3):
/// `taint_out = union(taint_in, external_touched)`.
///
/// The hub computes it; a client-supplied `taint` is never read.
pub fn taint_out(taint_in: Taint, external_touched: bool) -> Taint {
    let external = if external_touched {
        Taint::Tainted
    } else {
        Taint::Clean
    };
    taint_in.union(external)
}
