//! Protocol invariants: vocabulary round-trips, error-code round-trips, deterministic
//! reduction of a golden log, and the rule that `ext` can never change a projection.

use warroom_core::{
    Actor, Code, EventCore, EventEnvelope, EventType, Origin, Projections, Provenance, Taint,
    taint_out,
};

const GOLDEN_LOG: &str = include_str!("fixtures/golden_log.json");

fn golden_log() -> Vec<EventCore> {
    serde_json::from_str(GOLDEN_LOG).expect("golden log fixture parses")
}

#[test]
fn every_event_type_round_trips_through_wire_and_serde() {
    for ty in EventType::ALL {
        let wire = ty.as_str();
        assert_eq!(EventType::from_str(wire), Some(*ty), "from_str({wire})");
        let json = serde_json::to_string(ty).unwrap();
        assert_eq!(json, format!("\"{wire}\""));
        let back: EventType = serde_json::from_str(&json).unwrap();
        assert_eq!(back, *ty);
    }
    assert_eq!(EventType::from_str("not.an.event"), None);
    let err = serde_json::from_str::<EventType>("\"not.an.event\"");
    assert!(err.is_err(), "unknown event types are rejected at read");
}

#[test]
fn golden_log_covers_the_whole_catalog() {
    let covered: std::collections::BTreeSet<EventType> =
        golden_log().iter().map(|e| e.ty).collect();
    for ty in EventType::ALL {
        assert!(
            covered.contains(ty),
            "golden log is missing {}",
            ty.as_str()
        );
    }
}

#[test]
fn every_error_code_round_trips_to_its_wire_string() {
    for code in Code::ALL {
        let wire = code.as_str();
        assert_eq!(Code::from_str(wire), Some(*code));
        assert_eq!(serde_json::to_string(code).unwrap(), format!("\"{wire}\""));
        let back: Code = serde_json::from_str(&format!("\"{wire}\"")).unwrap();
        assert_eq!(back, *code);
        assert_eq!(back.http_status(), code.http_status());
        // Unique wire names and statuses are consistent with the documented map.
        assert!(
            Code::ALL.iter().filter(|c| c.as_str() == wire).count() == 1,
            "duplicate wire string {wire}"
        );
    }
    assert_eq!(Code::from_str("nope"), None);
    assert_eq!(Code::Unauthorized.http_status(), 401);
    assert_eq!(Code::HostOnly.http_status(), 403);
    assert_eq!(Code::RateLimited.http_status(), 429);
    assert_eq!(Code::TooLarge.http_status(), 413);
    assert_eq!(Code::ContextRequired.http_status(), 428);
    assert_eq!(Code::ConflictClaim.http_status(), 409);
    assert_eq!(Code::NotFound.http_status(), 404);
    assert_eq!(Code::VersionMismatch.http_status(), 426);
    assert_eq!(Code::Paused.http_status(), 423);
    assert_eq!(Code::Killswitch.http_status(), 423);
    assert_eq!(Code::Internal.http_status(), 500);
}

#[test]
fn golden_log_reduces_to_golden_state() {
    let log = golden_log();
    let got = serde_json::to_value(Projections::from_log(log.iter())).unwrap();
    let want: serde_json::Value = serde_json::from_str(include_str!("fixtures/golden_state.json"))
        .expect("golden state fixture parses");
    assert_eq!(got, want, "reducer output changed");
}

/// A small deterministic PRNG so a failing case is reproducible from its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn string(&mut self) -> String {
        let len = (self.next() % 40) as usize;
        (0..len)
            .map(|_| {
                // Arbitrary bytes, including control characters and lone surrogates avoided.
                let c = (self.next() % 0xFFFF) as u32;
                char::from_u32(c).unwrap_or('\u{FFFD}')
            })
            .collect()
    }
    fn json(&mut self, depth: u32) -> serde_json::Value {
        match self.next() % 6 {
            0 => serde_json::Value::Null,
            1 => serde_json::Value::Bool(self.next().is_multiple_of(2)),
            2 => serde_json::json!((self.next() as i64) - (1 << 40)),
            3 => serde_json::Value::String(self.string()),
            4 if depth > 0 => {
                let n = self.next() % 3;
                serde_json::Value::Array((0..n).map(|_| self.json(depth - 1)).collect())
            }
            5 if depth > 0 => {
                let n = self.next() % 3;
                serde_json::Value::Object(
                    (0..n)
                        .map(|_| (self.string(), self.json(depth - 1)))
                        .collect(),
                )
            }
            _ => serde_json::Value::String(self.string()),
        }
    }
}

#[test]
fn arbitrary_ext_bytes_never_change_a_projection() {
    let log = golden_log();
    let baseline = Projections::from_log(log.iter());
    let mut rng = Rng(0xdead_beef_1234_5678);
    for _ in 0..64 {
        let envelopes: Vec<EventEnvelope> = log
            .iter()
            .cloned()
            .map(|core| EventEnvelope {
                core,
                ext: rng.json(2),
            })
            .collect();
        let projected = Projections::from_log(envelopes.iter().map(|e| &e.core));
        assert_eq!(baseline, projected, "ext leaked into a projection");
    }
}

#[test]
fn taint_is_monotone_and_union_is_the_only_assignment() {
    use Taint::*;
    assert_eq!(taint_out(Clean, false), Clean);
    assert_eq!(taint_out(Clean, true), Tainted);
    assert_eq!(taint_out(Tainted, false), Tainted);
    assert_eq!(taint_out(Unknown, false), Unknown);
    assert_eq!(taint_out(Unknown, true), Tainted);
    // Summarizing can never clear taint: union is idempotent and monotone.
    for a in [Clean, Tainted, Unknown] {
        assert_eq!(a.union(a), a);
        for b in [Clean, Tainted, Unknown] {
            assert_eq!(a.union(b), b.union(a));
            if a != Clean || b != Clean {
                assert_ne!(
                    a.union(b),
                    Clean,
                    "union of {a:?} and {b:?} must not be clean"
                );
            }
        }
    }
    let p = Provenance::new(Origin::Peer);
    assert_eq!(p.taint, Tainted, "default is the safe value, never clean");
    let j = serde_json::to_string(&p).unwrap();
    let back: Provenance = serde_json::from_str(&j).unwrap();
    assert_eq!(p, back);
}

#[test]
fn actor_stored_form_round_trips() {
    for actor in [Actor::host(), Actor::system(), Actor::id("ag_1")] {
        assert_eq!(Actor::from_stored(actor.as_str()), actor);
    }
}
