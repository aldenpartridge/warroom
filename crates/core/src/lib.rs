#![forbid(unsafe_code)]
//! warroom protocol types. No I/O lives here.

pub mod capability;
pub mod envelope;
pub mod error;
pub mod event;
pub mod ids;
pub mod provenance;
pub mod reduce;
pub mod version;

pub use capability::{
    Capability, CapabilitySet, Provenance as CapabilityProvenance, Tier, WakeMechanism,
};
pub use envelope::{Command, Intent, MAX_BODY_BYTES, MAX_EXT_BYTES, MAX_TEXT_BYTES, Target};
pub use error::{Code, ErrorBody};
pub use event::{Actor, EventCore, EventEnvelope, EventType};
pub use provenance::{DerivedRef, Origin, Provenance, Taint, taint_out};
pub use reduce::Projections;
pub use version::PROTOCOL_MAJOR;
