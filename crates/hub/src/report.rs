//! Deterministic session report: Markdown, single-file HTML, and a manifest.
//!
//! Byte-determinism rules (architecture §5.4): events ordered by seq, no generation
//! timestamp in the body, no absolute paths, no map iteration without sorting, and
//! money in integer minor units with a fixed locale.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use warroom_core::{EventEnvelope, Projections, reduce::Amount};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redaction {
    /// Flags masked, evidence metadata only.
    Default,
    /// Include everything the host has already revealed in this log.
    Revealed,
}

impl Redaction {
    pub fn as_str(self) -> &'static str {
        match self {
            Redaction::Default => "default",
            Redaction::Revealed => "revealed",
        }
    }
}

pub struct ReportInput<'a> {
    pub projections: &'a Projections,
    pub events: &'a [EventEnvelope],
    pub through_seq: i64,
    pub redaction: Redaction,
}

#[derive(Debug, Clone)]
pub struct ReportOutput {
    pub markdown: String,
    pub html: String,
    pub manifest: Value,
}

fn esc(s: &str) -> String {
    warroom_dashboard::escape_html(s)
}

fn amount(a: Amount) -> String {
    match a {
        Amount::Known(n) => n.to_string(),
        Amount::Unknown => "unknown".into(),
    }
}

pub fn build(input: &ReportInput<'_>) -> ReportOutput {
    let p = input.projections;
    let session = p.roster.session.clone().unwrap_or_default();
    let mut md = String::new();
    md.push_str("# warroom session report\n\n");
    md.push_str(&format!("- session: `{}`\n", session.session_id));
    md.push_str(&format!("- protocol: {}\n", session.protocol_major));
    md.push_str(&format!("- through seq: {}\n", input.through_seq));
    md.push_str(&format!("- redaction: {}\n\n", input.redaction.as_str()));
    md.push_str(&format!(
        "## Scope\n\n{}\n\n",
        session.scope["statement"].as_str().unwrap_or("(none)")
    ));
    let targets = session.scope["targets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| t.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    if !targets.is_empty() {
        md.push_str(&format!("Targets: {targets}\n\n"));
    }

    md.push_str("## Roster\n\n| agent | harness | status | errors |\n|---|---|---|---|\n");
    for (id, a) in &p.roster.agents {
        md.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            id,
            a.harness.as_deref().unwrap_or("unknown"),
            a.status.as_str(),
            a.errors
        ));
    }

    md.push_str("\n## Board\n\n| task | state | title | claims |\n|---|---|---|---|\n");
    for (id, t) in &p.board.tasks {
        md.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            id,
            t.state.as_str(),
            t.title.replace('|', "\\|"),
            t.claims.len()
        ));
    }
    md.push_str("\n## Evidence\n\n");
    if p.evidence.items.is_empty() {
        md.push_str("No evidence recorded.\n");
    } else {
        md.push_str("| evidence | task | kind | size | sha256 | encrypted | review |\n|---|---|---|---|---|---|---|\n");
        for (id, e) in &p.evidence.items {
            md.push_str(&format!(
                "| {} | {} | {} | {} | `{}` | {} | {} |\n",
                id,
                e.task_id,
                e.kind,
                e.size,
                e.blob_sha256,
                e.encrypted,
                e.review
                    .as_ref()
                    .map(|r| r.verdict.as_str())
                    .unwrap_or("pending")
            ));
        }
        if input.redaction == Redaction::Revealed {
            md.push_str("\nRevealed fields (host-only):\n\n");
            for (id, e) in &p.evidence.items {
                for r in &e.reveals {
                    md.push_str(&format!(
                        "- {} `{}` revealed by {} ({})\n",
                        id, r.field, r.by, r.reason
                    ));
                }
            }
        }
    }

    md.push_str("\n## Spend\n\n");
    md.push_str(&format!(
        "Coverage: {}/{} agents report usage.\n\n| agent | tokens in | tokens out | cost (minor units) | source |\n|---|---|---|---|---|\n",
        p.spend.reporting, p.spend.total
    ));
    for (id, s) in &p.spend.by_agent {
        md.push_str(&format!(
            "| {} | {} | {} | {} | {} |\n",
            id,
            amount(s.tokens_in),
            amount(s.tokens_out),
            amount(s.cost_minor),
            s.source
        ));
    }

    md.push_str("\n## Alerts\n\n");
    md.push_str(&format!(
        "{} open, {} resolved, {} loop detections, {} duplicate-work detections.\n",
        p.alerts.open.len(),
        p.alerts.resolved.len(),
        p.alerts.loops.len(),
        p.alerts.duplicates.len()
    ));
    for (id, a) in &p.alerts.open {
        md.push_str(&format!("- {} · {} · {}\n", id, a.kind, a.explain));
    }

    // HTML: one offline file, no scripts, inline styles only.
    let mut html = String::new();
    html.push_str("<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">");
    html.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">");
    html.push_str("<title>warroom session report</title><style>");
    html.push_str(
        "body{font:14px/1.5 ui-sans-serif,system-ui,sans-serif;max-width:960px;margin:2rem auto;padding:0 1rem;color:#18181B;background:#fff}\
         h1{font-size:24px}h2{font-size:18px;margin-top:2rem;border-bottom:1px solid #E4E4E7;padding-bottom:.25rem}\
         table{border-collapse:collapse;width:100%;margin:.5rem 0}th,td{border:1px solid #E4E4E7;padding:4px 8px;text-align:left;vertical-align:top}\
         th{background:#FAFAFA}code{font-family:ui-monospace,monospace;font-size:12.5px}\
         @media (prefers-color-scheme:dark){body{color:#E6E6F0;background:#0B0B10}th{background:#121218}th,td{border-color:#26262F}h2{border-color:#26262F}}",
    );
    html.push_str("</style></head><body>\n");
    html.push_str(&markdown_to_html(&md));
    html.push_str("</body></html>\n");

    let blob_hashes: BTreeSet<String> = p
        .evidence
        .items
        .values()
        .map(|e| e.blob_sha256.clone())
        .collect();
    let manifest = json!({
        "session_id": session.session_id,
        "through_seq": input.through_seq,
        "event_range": [input.events.first().map(|e| e.core.seq).unwrap_or(0),
                         input.events.last().map(|e| e.core.seq).unwrap_or(0)],
        "events": input.events.len(),
        "blob_hashes": blob_hashes,
        "redaction": input.redaction.as_str(),
        "outputs": {
            "markdown_sha256": warroom_store::sha256_hex(md.as_bytes()),
            "html_sha256": warroom_store::sha256_hex(html.as_bytes()),
        }
    });
    ReportOutput {
        markdown: md,
        html,
        manifest,
    }
}

/// A tiny Markdown renderer for the report's own output (headings, tables, lists,
/// paragraphs). Input is escaped first, so it cannot introduce markup.
fn markdown_to_html(md: &str) -> String {
    let mut out = String::new();
    let mut table: Vec<Vec<String>> = Vec::new();
    let flush = |out: &mut String, table: &mut Vec<Vec<String>>| {
        if table.is_empty() {
            return;
        }
        out.push_str("<table>");
        for (i, row) in table.iter().enumerate() {
            out.push_str("<tr>");
            for cell in row {
                let tag = if i == 0 { "th" } else { "td" };
                out.push_str(&format!("<{tag}>{cell}</{tag}>"));
            }
            out.push_str("</tr>");
        }
        out.push_str("</table>\n");
        table.clear();
    };
    for line in md.lines() {
        if line.starts_with('|') {
            let cells: Vec<String> = line
                .trim_matches('|')
                .split('|')
                .map(|c| inline(c.trim()))
                .collect();
            if !cells
                .iter()
                .all(|c| c.chars().all(|ch| ch == '-' || ch == ':'))
            {
                table.push(cells);
            }
            continue;
        }
        flush(&mut out, &mut table);
        if let Some(h) = line.strip_prefix("### ") {
            out.push_str(&format!("<h3>{}</h3>\n", inline(h)));
        } else if let Some(h) = line.strip_prefix("## ") {
            out.push_str(&format!("<h2>{}</h2>\n", inline(h)));
        } else if let Some(h) = line.strip_prefix("# ") {
            out.push_str(&format!("<h1>{}</h1>\n", inline(h)));
        } else if let Some(li) = line.strip_prefix("- ") {
            out.push_str(&format!("<li>{}</li>\n", inline(li)));
        } else if line.is_empty() {
            out.push('\n');
        } else {
            out.push_str(&format!("<p>{}</p>\n", inline(line)));
        }
    }
    flush(&mut out, &mut table);
    out
}

fn inline(s: &str) -> String {
    let escaped = esc(s);
    // Only backtick spans, and only from already-escaped text.
    let mut out = String::new();
    let mut rest = escaped.as_str();
    while let Some(start) = rest.find('`') {
        let Some(end) = rest[start + 1..].find('`') else {
            break;
        };
        out.push_str(&rest[..start]);
        out.push_str(&format!(
            "<code>{}</code>",
            &rest[start + 1..start + 1 + end]
        ));
        rest = &rest[start + 1 + end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use warroom_core::{EventCore, EventType, Projections};

    fn sample() -> (Projections, Vec<EventEnvelope>) {
        let cores = [
            EventCore {
                seq: 1,
                ts_ms: 1,
                ty: EventType::SessionCreated,
                actor: warroom_core::Actor::host(),
                data: json!({"session_id": "s_1", "scope": {"statement": "test", "targets": ["https://x"]}, "protocol_major": 1}),
            },
            EventCore {
                seq: 2,
                ts_ms: 2,
                ty: EventType::TaskCreated,
                actor: warroom_core::Actor::host(),
                data: json!({"task_id": "T-1", "title": "a | b"}),
            },
            EventCore {
                seq: 3,
                ts_ms: 3,
                ty: EventType::EvidenceAdded,
                actor: warroom_core::Actor::id("ag_a"),
                data: json!({"evidence_id": "ev_1", "task_id": "T-1", "kind": "flag", "blob_sha256": "aa", "size": 3, "encrypted": true}),
            },
        ];
        let events: Vec<EventEnvelope> = cores
            .iter()
            .cloned()
            .map(|core| EventEnvelope {
                core,
                ext: json!({}),
            })
            .collect();
        (Projections::from_log(cores.iter()), events)
    }

    #[test]
    fn report_is_byte_identical_across_runs() {
        let (p, events) = sample();
        let input = ReportInput {
            projections: &p,
            events: &events,
            through_seq: 3,
            redaction: Redaction::Default,
        };
        let a = build(&input);
        let b = build(&input);
        let c = build(&input);
        assert_eq!(a.markdown, b.markdown);
        assert_eq!(a.markdown, c.markdown);
        assert_eq!(a.html, b.html);
        assert_eq!(a.manifest, b.manifest);
        assert_eq!(a.manifest["redaction"], "default");
        assert_eq!(a.manifest["event_range"], json!([1, 3]));
        assert!(a.markdown.contains("| T-1 |"));
        assert!(!a.html.contains("<script"));
    }

    #[test]
    fn manifest_tracks_output_hashes_and_evidence() {
        let (p, events) = sample();
        let out = build(&ReportInput {
            projections: &p,
            events: &events,
            through_seq: 3,
            redaction: Redaction::Revealed,
        });
        assert_eq!(out.manifest["redaction"], "revealed");
        assert_eq!(out.manifest["blob_hashes"], json!(["aa"]));
        assert_eq!(
            out.manifest["outputs"]["markdown_sha256"],
            warroom_store::sha256_hex(out.markdown.as_bytes())
        );
    }
}
