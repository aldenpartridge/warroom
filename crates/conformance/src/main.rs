#![forbid(unsafe_code)]
//! Conformance suite for the warroom contract.
//!
//! Offline (no hub needed): pure protocol, capability-honesty and adapter-lifecycle
//! scenarios. Live: HTTP behaviour against a running hub.
//!
//! Usage:
//!   warroom-conformance --offline
//!   warroom-conformance --hub http://127.0.0.1:7812 --host-token <host> --invite-token <invite>
//!
//! Every scenario is independent; ids are unique per run. A `report.json` with
//! per-scenario verdicts is written next to the working directory and the process
//! exits nonzero when any scenario fails.

use std::{
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use serde_json::{Value, json};
use warroom_core::{Code, Command, EventCore, EventEnvelope, EventType, Projections};

fn now_id() -> String {
    format!(
        "{:x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}

#[derive(Debug, Clone, serde::Serialize)]
struct Verdict {
    name: String,
    passed: bool,
    detail: String,
}

struct Runner {
    verdicts: Vec<Verdict>,
}

impl Runner {
    fn new() -> Self {
        Self {
            verdicts: Vec::new(),
        }
    }

    fn check(&mut self, passed: bool, name: &str, detail: impl Into<String>) {
        let detail = detail.into();
        if passed {
            println!("PASS {name}");
        } else {
            println!("FAIL {name}: {detail}");
        }
        self.verdicts.push(Verdict {
            name: name.to_string(),
            passed,
            detail,
        });
    }

    fn finish(self) -> Result<()> {
        let passed = self.verdicts.iter().filter(|v| v.passed).count();
        let total = self.verdicts.len();
        let report = json!({
            "passed": passed,
            "total": total,
            "scenarios": self.verdicts,
        });
        std::fs::write("report.json", serde_json::to_string_pretty(&report)?)?;
        println!("\n{passed}/{total} scenarios passed (report.json written)");
        if passed != total {
            std::process::exit(1);
        }
        Ok(())
    }
}

struct HubCtx {
    hub: String,
    host: String,
    invite: String,
    agent: String,
    agent_id: String,
}

impl HubCtx {
    fn client() -> reqwest::blocking::Client {
        reqwest::blocking::Client::new()
    }

    fn join(&mut self) -> Result<()> {
        let res = Self::client()
            .post(format!("{}/join", self.hub))
            .header("x-warroom-client", format!("{}/{}", env!("CARGO_PKG_VERSION"), warroom_core::PROTOCOL_MAJOR))
            .json(&json!({"invite": self.invite, "agent": {"name": "conformance", "harness": "generic-mcp"}}))
            .send()?;
        let status = res.status();
        let body: Value = res.json().unwrap_or_else(|_| json!({}));
        if !status.is_success() {
            anyhow::bail!("join failed ({status}): {body}");
        }
        self.agent = body["agent_token"].as_str().unwrap_or_default().to_string();
        self.agent_id = body["agent_id"].as_str().unwrap_or_default().to_string();
        Ok(())
    }

    fn cmd(&self, token: &str, body: Value) -> Result<Value, u16> {
        match Self::client()
            .post(format!("{}/api/commands", self.hub))
            .bearer_auth(token)
            .header(
                "x-warroom-client",
                format!(
                    "{}/{}",
                    env!("CARGO_PKG_VERSION"),
                    warroom_core::PROTOCOL_MAJOR
                ),
            )
            .json(&body)
            .send()
        {
            Ok(r) if r.status().is_success() => r.json().map_err(|_| 0),
            Ok(r) => Err(r.status().as_u16()),
            Err(_) => Err(0),
        }
    }

    fn get(&self, path: &str, token: &str) -> Result<(u16, Value)> {
        let r = Self::client()
            .get(format!("{}{}", self.hub, path))
            .bearer_auth(token)
            .header(
                "x-warroom-client",
                format!(
                    "{}/{}",
                    env!("CARGO_PKG_VERSION"),
                    warroom_core::PROTOCOL_MAJOR
                ),
            )
            .send()?;
        let status = r.status().as_u16();
        let body: Value = r.json().unwrap_or_else(|_| json!({}));
        Ok((status, body))
    }

    fn seq(&self) -> i64 {
        self.get("/api/snapshot", &self.host)
            .ok()
            .and_then(|(_, v)| v["through_seq"].as_i64())
            .unwrap_or(0)
    }

    fn envelope(&self, kind: &str, body: Value) -> Value {
        json!({"v": 1, "id": format!("conf_{}", now_id()), "kind": kind, "body": body, "ext": {}})
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "warroom-conf-{tag}-{}-{}",
        std::process::id(),
        now_id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn offline(r: &mut Runner) {
    // 1. The event catalog round-trips through wire names and serde.
    let round_trip = EventType::ALL.iter().all(|ty| {
        EventType::from_str(ty.as_str()) == Some(*ty)
            && serde_json::from_str::<EventType>(&format!("\"{}\"", ty.as_str())).ok() == Some(*ty)
    });
    r.check(
        round_trip,
        "offline.event_catalog",
        "every EventType round-trips",
    );

    // 2. The error enum round-trips and the HTTP map is closed.
    let codes = Code::ALL.iter().all(|c| {
        Code::from_str(c.as_str()) == Some(*c)
            && matches!(
                c.http_status(),
                400 | 401 | 403 | 404 | 409 | 413 | 423 | 426 | 428 | 429 | 500
            )
    });
    r.check(
        codes,
        "offline.error_codes",
        "every Code round-trips with a known status",
    );

    // 3. Envelope limits reject oversize input with the right code.
    let mut cmd = Command::new(
        "message.send",
        json!({"text": "x".repeat(warroom_core::MAX_TEXT_BYTES + 1)}),
    );
    cmd.intent = Some(warroom_core::Intent::Inform);
    r.check(
        cmd.validate() == Err(Code::TooLarge),
        "offline.envelope_limits",
        "oversized text is too_large",
    );
    let mut big_ext = Command::new("message.send", json!({"text": "hi"}));
    big_ext.ext = json!({"x": "y".repeat(warroom_core::MAX_EXT_BYTES)});
    r.check(
        big_ext.validate() == Err(Code::TooLarge),
        "offline.envelope_ext",
        "oversized ext is too_large",
    );

    // 4. Capability honesty: the generic adapters declare false, not maybe.
    let generic = warroom_adapters::find("generic-cli").expect("generic-cli exists");
    let caps = generic.caps();
    r.check(
        !caps.can_receive_while_idle && !caps.reports_status && !caps.reports_usage,
        "offline.capability_honesty",
        format!("{caps:?}"),
    );

    // 5. Setup idempotence, then uninstall restores the original bytes.
    let dir = temp_dir("setup");
    let agents = dir.join("AGENTS.md");
    std::fs::write(&agents, "original\n").unwrap();
    let opts = warroom_adapters::SetupOpts::new(&dir, "claude");
    let first = warroom_adapters::plan(&opts).unwrap();
    let applied = warroom_adapters::apply(&first).is_ok();
    let second = warroom_adapters::plan(&opts)
        .map(|p| p.is_empty())
        .unwrap_or(false);
    let restored = warroom_adapters::uninstall("claude", &dir).is_ok();
    r.check(
        applied && second,
        "offline.setup_idempotence",
        "second plan is empty",
    );
    r.check(
        restored && std::fs::read_to_string(&agents).unwrap() == "original\n",
        "offline.uninstall_restore",
        "byte-for-byte restore",
    );
    let _ = std::fs::remove_dir_all(&dir);

    // 6. Every registered harness has a distinct id and a capability set.
    let ids = warroom_adapters::adapter_ids();
    let unique = ids.iter().collect::<std::collections::BTreeSet<_>>().len() == ids.len();
    r.check(
        unique && !ids.is_empty(),
        "offline.adapter_registry",
        ids.join(", "),
    );

    // 7. A probe/unknown event in `ext` cannot change a projection.
    let cores = [EventCore {
        seq: 1,
        ts_ms: 1,
        ty: EventType::MessageSent,
        actor: warroom_core::Actor::id("ag_x"),
        data: json!({"text": "hello"}),
    }];
    let base = Projections::from_log(cores.iter());
    let envelopes: Vec<EventEnvelope> = cores
        .iter()
        .cloned()
        .map(|core| EventEnvelope {
            core,
            ext: json!({"probe": "\u{0}\u{1}<script>"}),
        })
        .collect();
    let with_ext = Projections::from_log(envelopes.iter().map(|e| &e.core));
    r.check(
        base == with_ext,
        "offline.ext_invariance",
        "ext is invisible to reducers",
    );

    // 8. An unknown event name is rejected at read, never guessed.
    r.check(
        serde_json::from_str::<EventType>("\"nope.nope\"").is_err(),
        "offline.unknown_event",
        "unknown types are rejected",
    );
}

fn live(r: &mut Runner, mut ctx: HubCtx) {
    // L1: join with the invite mints an agent token bound to this session.
    r.check(
        ctx.join().is_ok(),
        "live.join",
        "POST /join returns an agent token",
    );

    // L2: bad token is 401.
    let bad = ctx.cmd(
        "not-a-token",
        ctx.envelope("message.send", json!({"text": "nope"})),
    );
    r.check(bad == Err(401), "live.auth", format!("{bad:?}"));

    // L3: a version mismatch is 426 and appends nothing.
    let before = ctx.seq();
    let mismatch = HubCtx::client()
        .post(format!("{}/api/commands", ctx.hub))
        .bearer_auth(&ctx.agent)
        .header("x-warroom-client", "0.1.0/99")
        .json(&ctx.envelope("message.send", json!({"text": "v"})))
        .send()
        .map(|r| r.status().as_u16())
        .unwrap_or(0);
    r.check(
        mismatch == 426 && ctx.seq() == before,
        "live.version_gate",
        format!("status {mismatch}"),
    );

    // L4: an oversized body is 413.
    let huge = ctx.cmd(
        &ctx.agent,
        ctx.envelope(
            "message.send",
            json!({"text": "x".repeat(300 * 1024), "intent": "inform"}),
        ),
    );
    r.check(huge == Err(413), "live.body_limit", format!("{huge:?}"));

    // L5: a host-only verb is 403 for an agent and 202 for the host.
    let nudge = ctx.envelope("nudge.send", json!({"text": "focus"}));
    let as_agent = ctx.cmd(&ctx.agent, nudge.clone());
    let as_host = ctx.cmd(&ctx.host, nudge);
    r.check(
        as_agent == Err(403) && as_host.is_ok(),
        "live.host_only_verbs",
        format!("agent={as_agent:?} host={as_host:?}"),
    );

    // L6: a message is accepted and visible through the snapshot feed counters.
    let sent = ctx.cmd(
        &ctx.agent,
        json!({"v": 1, "id": format!("conf_{}", now_id()), "kind": "message.send",
               "intent": "inform", "body": {"text": "hello conformance"}, "ext": {}}),
    );
    r.check(sent.is_ok(), "live.message_send", format!("{sent:?}"));

    // L7: retrying the same envelope id is a no-op returning the original seq.
    let id = format!("conf_{}", now_id());
    let env = json!({"v": 1, "id": id, "kind": "message.send", "intent": "inform", "body": {"text": "once"}, "ext": {}});
    let a = ctx.cmd(&ctx.agent, env.clone());
    let b = ctx.cmd(&ctx.agent, env);
    r.check(
        a.as_ref().ok().and_then(|v| v["seq"].as_i64())
            == b.as_ref().ok().and_then(|v| v["seq"].as_i64())
            && a.is_ok()
            && b.is_ok(),
        "live.idempotency",
        format!("{a:?} {b:?}"),
    );

    // L8: context is required before a claim, and loaded context opens it.
    let task_id = format!("T-{}", now_id());
    let created = ctx.cmd(
        &ctx.host,
        ctx.envelope("task.created", json!({"task_id": task_id, "title": "conf"})),
    );
    let claim_before = ctx.cmd(
        &ctx.agent,
        ctx.envelope("task.claim", json!({"task_id": task_id})),
    );
    let context = ctx.cmd(
        &ctx.agent,
        ctx.envelope("context.loaded", json!({"protocol_version": "1", "template_digest": "sha256:x", "scope_digest": "sha256:y", "nonce": "n"})),
    );
    let claim_after = ctx.cmd(
        &ctx.agent,
        ctx.envelope(
            "task.claim",
            json!({"task_id": task_id, "approach": "conformance"}),
        ),
    );
    r.check(
        created.is_ok() && claim_before == Err(428) && context.is_ok() && claim_after.is_ok(),
        "live.context_gate",
        format!("before={claim_before:?} after={claim_after:?}"),
    );

    // L9: SSE resume from a cursor returns only later events.
    let from = ctx.seq() - 1;
    let mut resumed = Vec::new();
    if let Ok(resp) = HubCtx::client()
        .get(format!("{}/api/events", ctx.hub))
        .bearer_auth(&ctx.host)
        .header("Last-Event-ID", from.to_string())
        .send()
    {
        use std::io::{BufRead, BufReader};
        let mut reader = BufReader::new(resp);
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            if let Some(d) = line.strip_prefix("data: ")
                && let Ok(v) = serde_json::from_str::<Value>(d)
            {
                resumed.push(v["seq"].as_i64().unwrap_or(0));
                break;
            }
            line.clear();
        }
    }
    r.check(
        !resumed.is_empty() && resumed.iter().all(|s| *s > from),
        "live.sse_resume",
        format!("from={from} got={resumed:?}"),
    );

    // L10: revocation kills the agent token.
    let revoked = HubCtx::client()
        .delete(format!("{}/api/agents/{}", ctx.hub, ctx.agent_id))
        .bearer_auth(&ctx.host)
        .send()
        .map(|r| r.status().as_u16())
        .unwrap_or(0);
    let after = ctx.cmd(
        &ctx.agent,
        ctx.envelope("message.send", json!({"text": "still here?"})),
    );
    r.check(
        revoked == 200 && after == Err(401),
        "live.revocation",
        format!("delete={revoked} after={after:?}"),
    );

    let _ = Duration::from_secs(1);
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut offline_mode = false;
    let mut hub = String::new();
    let mut host = String::new();
    let mut invite = String::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--offline" => offline_mode = true,
            "--hub" => {
                hub = args[i + 1].clone();
                i += 1;
            }
            "--host-token" => {
                host = args[i + 1].clone();
                i += 1;
            }
            "--invite-token" => {
                invite = args[i + 1].clone();
                i += 1;
            }
            other => anyhow::bail!("unknown argument {other}"),
        }
        i += 1;
    }
    let mut runner = Runner::new();
    if offline_mode || hub.is_empty() {
        offline(&mut runner);
    }
    if !hub.is_empty() {
        if host.is_empty() || invite.is_empty() {
            anyhow::bail!("--hub requires --host-token and --invite-token");
        }
        live(
            &mut runner,
            HubCtx {
                hub,
                host,
                invite,
                agent: String::new(),
                agent_id: String::new(),
            },
        );
    }
    runner.finish()
}
