"use strict";
// warroom dashboard. Every dynamic string reaches the DOM through textContent;
// no HTML sink and no eval exist. All network calls are same-origin.

const state = {
  token: null,
  events: [],
  snapshot: null,
  selected: null,
  route: "board",
  replay: null,
  source: null,
};

let operatorOpen = localStorage.getItem("warroom.operators") === "1";
let operatorUnread = 0;
let operatorHistoryLoaded = false;
let operatorHistoryLoading = false;
let operatorBaselineSeq = 0;

let activityCache = {};
let activityStepCollapsed = new Set();
let activityCollapsed = new Set();
let activityLoaded = false;
let activityTimer = null;

const THEMES = ["factory", "fern", "glacier", "ember", "slate", "rose", "abyss", "matcha"];
function applyTheme(name) {
  const theme = THEMES.includes(name) ? name : "factory";
  document.documentElement.dataset.theme = theme;
  localStorage.setItem("warroom.theme", theme);
  const picker = $("theme-picker");
  if (picker) picker.value = theme;
}

const $ = (id) => document.getElementById(id);

function el(tag, cls, text) {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined && text !== null) node.textContent = String(text);
  return node;
}

function render(node, ...children) {
  node.replaceChildren(...children.filter((c) => c !== null && c !== undefined));
  return node;
}

function short(v, n = 120) {
  const s = typeof v === "string" ? v : JSON.stringify(v);
  if (!s) return "";
  return s.length > n ? s.slice(0, n - 1) + "…" : s;
}

async function api(path, opts = {}) {
  const headers = Object.assign({}, opts.headers || {});
  if (state.token) headers.Authorization = "Bearer " + state.token;
  headers["X-Warroom-Client"] = "0.1.0/1";
  const res = await fetch(path, Object.assign({}, opts, { headers, credentials: "same-origin" }));
  if (!res.ok) {
    let message = res.status + " " + res.statusText;
    try {
      const body = await res.json();
      if (body && body.error && body.error.message) message = body.error.message;
    } catch (_) { /* not JSON */ }
    const err = new Error(message);
    err.status = res.status;
    throw err;
  }
  return res.json();
}

function tokenFromInput(raw) {
  const s = raw.trim();
  if (!s) return "";
  if (s.startsWith("warroom://") || s.includes("token=")) {
    const m = s.match(/[?&]token=([^&\s]+)/);
    return m ? decodeURIComponent(m[1]) : "";
  }
  return s;
}

// ── views ────────────────────────────────────────────────────────────────────

const ROUTES = ["board", "feed", "roster", "chat", "alerts", "evidence", "proposals", "nudge", "replay", "settings"];

function show(route) {
  state.route = route;
  const landing = !state.snapshot && route !== "settings";
  $("view-landing").hidden = !landing;
  for (const r of ROUTES) {
    const view = $("view-" + r);
    if (view) view.hidden = landing || r !== route;
  }
  document.querySelectorAll(".side-nav button").forEach((b) => {
    const on = b.dataset.route === route;
    b.classList.toggle("on", on);
    b.setAttribute("aria-current", on ? "page" : "false");
  });
  if (route === "settings") renderSettings();
  if (route === "chat") renderChat();
}

function setConn(kind, text) {
  const dot = $("conn-dot");
  dot.className = "dot " + (kind === "live" ? "live" : kind === "connecting" ? "warn" : "dead");
  $("conn-text").textContent = text;
}

function spendCoverage() {
  const s = state.snapshot && state.snapshot.state && state.snapshot.state.spend;
  if (!s) return "usage 0/0";
  return `usage ${s.reporting}/${s.total}`;
}

function updateStatus() {
  const snap = state.snapshot;
  $("seq-chip").textContent = "seq " + (snap ? snap.through_seq : 0);
  $("status-seq").textContent = "seq " + (snap ? snap.through_seq : 0);
  const agents = snap && snap.state && snap.state.roster ? Object.keys(snap.state.roster.agents).length : 0;
  $("status-agents").textContent = agents + (agents === 1 ? " agent" : " agents");
  $("status-spend").textContent = spendCoverage();
  if (snap && snap.state && snap.state.roster && snap.state.roster.session) {
    $("session-name").textContent = snap.state.roster.session.session_id || "session";
    $("protocol").textContent = "protocol " + (snap.state.roster.session.protocol_major || "?");
  }
}

function renderBoard(target, tasks, readOnly) {
  const columns = [
    ["open", "Open"],
    ["claimed", "Claimed"],
    ["in_progress", "In progress"],
    ["blocked", "Blocked"],
    ["solved", "Solved"],
  ];
  const byCol = new Map(columns.map(([k]) => [k, []]));
  for (const [id, t] of Object.entries(tasks || {})) {
    const col = byCol.has(t.state) ? t.state : "open";
    byCol.get(col).push([id, t]);
  }
  const cols = columns.map(([key, label]) => {
    const list = byCol.get(key).sort((a, b) => a[0].localeCompare(b[0]));
    const cards = list.map(([id, t]) => {
      const card = el("article", "card");
      const title = el("div", "title", t.title || id);
      const meta = el("div", "meta");
      meta.append(el("span", "mono", id));
      meta.append(el("span", null, t.state));
      if (t.claims && t.claims.length) meta.append(el("span", "badge accent", t.claims.length + " claim"));
      if (t.proposed) meta.append(el("span", "badge", "proposal"));
      card.append(title, meta);
      return card;
    });
    const col = el("div", "col");
    col.append(el("h2", null, `${label} · ${list.length}`), ...cards);
    return col;
  });
  const board = el("div", "board");
  board.append(...cols);
  render(target, board);
  if (readOnly) target.dataset.readonly = "true";
}

function renderRibbon() {
  const s = state.snapshot && state.snapshot.state;
  if (!s) return;
  const tasks = Object.values(s.board.tasks || {});
  const counts = {
    open: tasks.filter((t) => t.state === "open").length,
    claimed: tasks.filter((t) => t.state === "claimed").length,
    solved: tasks.filter((t) => t.state === "solved").length,
    alerts: Object.keys(s.alerts.open || {}).length,
    agents: Object.keys(s.roster.agents || {}).length,
  };
  const cells = [
    ["tasks", tasks.length],
    ["open", counts.open],
    ["claimed", counts.claimed],
    ["solved", counts.solved],
    ["alerts", counts.alerts],
    ["agents", counts.agents],
  ].map(([k, v]) => {
    const cell = el("div", "cell");
    cell.append(el("div", "k", k), el("div", "v", v));
    return cell;
  });
  const ribbon = el("div", "ribbon");
  ribbon.append(...cells);
  render($("board-ribbon"), ribbon);
}

function statusDot(s) {
  const map = { working: "sdot-working", idle: "sdot-idle", offline: "sdot-offline", stuck: "sdot-stuck" };
  return el("span", "sdot " + (map[s] || "sdot-idle"));
}

function renderSideAgents() {
  const box = $("side-agents");
  if (!box) return;
  const agents = (state.snapshot && state.snapshot.state.roster.agents) || {};
  const list = Object.entries(agents).sort((a, b) => a[0].localeCompare(b[0]));
  if (!list.length) {
    render(box, el("div", "side-agent-empty subtle", "No agents"));
    return;
  }
  const rows = list.map(([id, a]) => {
    const row = el("div", "side-agent");
    row.append(statusDot(a.status), el("span", "side-agent-name", a.name || id), el("span", "side-agent-harness subtle", (a.harness || "") + (a.sandbox_profile ? " · 🔒" : "")), el("span", "sr-only", a.status || ""));
    row.addEventListener("click", () => {
      show("roster");
      setTimeout(() => document.getElementById("agent-card-" + id)?.scrollIntoView({ block: "nearest" }), 50);
    });
    return row;
  });
  render(box, ...rows);
}

function actStep(ev) {
  const d = ev.data || {};
  const owner = [ev.actor, d.agent_id, d.by].find((x) => typeof x === "string" && x.startsWith("ag_"));
  if (!owner) return null;
  const task = d.task_id || "";
  const cut = (s, n) => (s && s.length > n ? s.slice(0, n - 1) + "…" : s || "");
  switch (ev.type) {
    case "agent.registered": return [owner, "Joined the session", d.harness ? (d.harness.name || "") + (d.harness.version ? " " + d.harness.version : "") : ""];
    case "agent.context_loaded": return [owner, "Loaded context", "Read scope, peers and board."];
    case "agent.status": return [owner, String(d.state || "Updated status").replace(/^./, (c) => c.toUpperCase()), cut(d.detail || "", 90)];
    case "agent.paused": return [owner, "Paused by the host", cut(d.reason || d.why || "", 90)];
    case "agent.resumed": return [owner, "Resumed", ""];
    case "agent.left": return [owner, "Left the session", ""];
    case "task.claimed": return [owner, "Claimed " + task, d.approach ? "Approach: " + d.approach : ""];
    case "task.released": return [owner, "Released " + task, cut(d.reason || "", 90)];
    case "task.blocked": return [owner, "Blocked on " + task, cut(d.blocked_on || "", 90)];
    case "task.solved": return [owner, "Solved " + task, cut(d.summary || "", 90)];
    case "task.updated": {
      const p = d.changed && d.changed.proposed;
      return p ? [owner, "Proposed an answer", cut((p.confidence || "") + (p.why ? " · " + p.why : ""), 90)] : null;
    }
    case "evidence.added": return [owner, "Added evidence", (d.kind || "") + (task ? " · " + task : "")];
    case "message.sent": return [owner, "Sent a message", cut(d.text || "", 90)];
    case "message.ack": return [owner, "Acknowledged a message", ""];
    default: return ev.type.includes("usage") ? [owner, "Reported usage", ""] : null;
  }
}

function formatElapsed(ms) {
  const s = Math.max(0, Math.floor((ms || 0) / 1000));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = s % 60;
  const p2 = (n) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${p2(m)}:${p2(sec)}` : `${m}:${p2(sec)}`;
}

function ensureActivityTimer() {
  if (activityTimer) return;
  activityTimer = setInterval(() => {
    document.querySelectorAll(".act-elapsed[data-since]").forEach((t) => {
      t.textContent = formatElapsed(Date.now() - Number(t.dataset.since));
    });
  }, 1000);
}

function agentCard(id, a) {
  const card = el("div", "agent-card");
  card.id = "agent-card-" + id;
  const steps = activityCache[id] || [];
  const last = steps[steps.length - 1];
  const head = el("div", "act-head");
  const elapsed = el("span", "act-elapsed mono", a.status_since_ms ? formatElapsed(Date.now() - a.status_since_ms) : "");
  if (a.status_since_ms) elapsed.dataset.since = String(a.status_since_ms);
  head.append(
    statusDot(a.status),
    el("span", "act-title", a.name || id),
    elapsed,
    el("span", "subtle", a.status + (a.harness ? " · " + a.harness : "")),
  );
  card.append(head, el("div", "subtle mono", id));
  const caps = el("div", "caps");
  const c = a.caps || {};
  for (const bit of ["can_receive_while_idle", "reports_status", "reports_usage", "supports_mcp", "supports_hooks"]) {
    if (c[bit]) caps.append(el("span", "badge", bit.replace(/_/g, " ")));
  }
  if (a.context_loaded) caps.append(el("span", "badge accent", "context loaded"));
  if (a.paused) caps.append(el("span", "badge", "paused: " + a.paused));
  if (a.sandbox_profile) caps.append(el("span", "badge", "🔒 " + a.sandbox_profile));
  if (caps.children.length) card.append(caps);
  card.append(el("p", "act-sub", last ? last.desc || last.title : a.status));
  const collapsed = activityCollapsed.has(id);
  const toggle = el("button", "btn btn-ghost act-toggle", collapsed ? "View activity" : "Hide activity");
  toggle.type = "button";
  toggle.setAttribute("aria-expanded", String(!collapsed));
  toggle.addEventListener("click", () => {
    if (collapsed) activityCollapsed.delete(id); else activityCollapsed.add(id);
    renderRoster();
  });
  card.append(toggle);
  if (!collapsed) {
    if (!steps.length) {
      card.append(el("p", "act-empty", "No activity recorded yet."));
    } else {
      const ol = el("ol", "act-steps");
      steps.forEach((step, i) => {
        const current = i === steps.length - 1 && !a.left_ms;
        const key = id + ":" + step.seq;
        const stepCollapsed = activityStepCollapsed.has(key);
        const li = el("li", (current ? "current" : "done") + (stepCollapsed ? " collapsed" : ""));
        const marker = el("span", "act-marker", current ? "" : "✓");
        marker.setAttribute("aria-hidden", "true");
        const head = el("button", "act-step-head", "");
        head.type = "button";
        head.setAttribute("aria-expanded", String(!stepCollapsed));
        head.append(marker, el("span", "act-step-title", step.title));
        head.addEventListener("click", () => {
          if (stepCollapsed) activityStepCollapsed.delete(key); else activityStepCollapsed.add(key);
          renderRoster();
        });
        li.append(head);
        if (step.desc) li.append(el("div", "act-step-desc", step.desc));
        ol.append(li);
      });
      card.append(ol);
    }
  }
  return card;
}

function renderRoster() {
  const agents = (state.snapshot && state.snapshot.state.roster.agents) || {};
  const list = Object.entries(agents).sort((a, b) => a[0].localeCompare(b[0]));
  if (!list.length) {
    render($("roster"), el("p", "muted", "No agents yet."));
    return;
  }
  render($("roster"), ...list.map(([id, a]) => agentCard(id, a)));
  ensureActivityTimer();
  if (!activityLoaded) {
    activityLoaded = true;
    loadAllActivity().catch(() => { activityLoaded = false; });
  }
}

async function loadAllActivity() {
  const through = state.snapshot ? state.snapshot.through_seq : 0;
  let cursor = 0;
  const buckets = {};
  for (let page = 0; page < 10; page++) {
    const body = await api("/api/events/range?after=" + cursor + "&through=" + through + "&limit=1000");
    const events = (body && body.events) || [];
    for (const ev of events) {
      const s = actStep(ev);
      if (s) (buckets[s[0]] = buckets[s[0]] || []).push({ seq: ev.seq, title: s[1], desc: s[2] });
    }
    if (events.length < 1000) break;
    cursor = events[events.length - 1].seq;
  }
  activityCache = buckets;
  renderRoster();
}

function renderAlerts() {
  const a = (state.snapshot && state.snapshot.state.alerts) || {};
  const parts = [];
  for (const [id, alert] of Object.entries(a.open || {}).sort()) {
    const item = el("div", "item");
    const head = el("div", "head");
    head.append(el("span", "badge accent", alert.severity), el("strong", null, alert.kind), el("span", "mono", id));
    item.append(head, el("p", null, alert.explain));
    parts.push(item);
  }
  for (const loop of a.loops || []) {
    const item = el("div", "item");
    item.append(el("div", "head", "loop detected"), el("p", null,
      `${loop.agents.join(" ↔ ")} · ${loop.messages} messages · similarity ${loop.similarity}`));
    parts.push(item);
  }
  for (const dup of a.duplicates || []) {
    const item = el("div", "item");
    item.append(el("div", "head", "duplicate work"), el("p", null, dup.explain));
    parts.push(item);
  }
  const alertCount = Object.keys(a.open || {}).length + (a.loops || []).length + (a.duplicates || []).length;
  const badge = $("badge-alerts");
  if (badge) {
    badge.hidden = alertCount === 0;
    badge.textContent = alertCount > 99 ? "99+" : String(alertCount);
  }
  if (!parts.length) parts.push(el("p", "muted", "No alerts."));
  const wrap = el("div", "list");
  wrap.append(...parts);
  render($("alerts"), wrap);
}

function renderEvidence() {
  const items = (state.snapshot && state.snapshot.state.evidence.items) || {};
  const list = Object.entries(items).sort();
  const wrap = el("div", "list");
  if (!list.length) wrap.append(el("p", "muted", "No evidence yet."));
  for (const [id, e] of list) {
    const item = el("div", "item");
    const head = el("div", "head");
    head.append(el("span", "badge", e.kind), el("span", "mono", id), el("span", "subtle", e.task_id));
    if (e.encrypted) head.append(el("span", "badge accent", "encrypted"));
    if (e.review) head.append(el("span", "badge", "review: " + e.review.verdict));
    item.append(head);
    item.append(el("p", "mono", "sha256 " + e.blob_sha256));
    item.append(el("p", "subtle", `${e.size} bytes · ${e.mime} · reveals ${e.reveals.length}`));
    wrap.append(item);
  }
  render($("evidence"), wrap);
}

function renderProposals() {
  const tasks = (state.snapshot && state.snapshot.state.board.tasks) || {};
  const wrap = el("div", "list");
  let n = 0;
  for (const [id, t] of Object.entries(tasks).sort()) {
    if (!t.proposed) continue;
    n++;
    const p = t.proposed;
    const item = el("div", "item");
    const head = el("div", "head");
    head.append(el("strong", null, t.title || id), el("span", "mono", id), el("span", "badge", p.confidence || ""));
    item.append(head);
    item.append(el("p", "muted", "by " + (p.by || "") + " · " + (p.confidence || "not reported")));
    if (p.why) item.append(el("p", null, p.why));
    if (p.verdict) item.append(el("span", "badge accent", p.verdict));
    if (p.evidence_id) {
      item.append(el("p", "mono subtle", p.evidence_id));
      const reveal = el("button", "btn", "Reveal");
      reveal.type = "button";
      const box = el("div");
      reveal.addEventListener("click", async () => {
        try {
          const body = await api("/api/evidence/" + p.evidence_id + "?reveal=flag");
          const bin = atob(body.plaintext_base64 || "");
          const bytes = Uint8Array.from(bin, (c) => c.charCodeAt(0));
          box.append(el("pre", "mono", new TextDecoder().decode(bytes)));
          reveal.disabled = true;
        } catch (err) {
          reveal.textContent = err.message;
        }
      });
      item.append(reveal, box);
    } else {
      item.append(el("p", "muted", "legacy plaintext proposal — see Feed event"));
    }
    wrap.append(item);
  }
  if (!n) wrap.append(el("p", "muted", "No proposals."));
  render($("proposals"), wrap);
}

function renderSettings() {
  $("set-hub").textContent = location.origin;
  $("set-agent").textContent = "browser session";
  $("set-protocol").textContent = state.snapshot ? String(state.snapshot.state.roster.session.protocol_major) : "?";
  const picker = $("theme-picker");
  if (picker) picker.value = document.documentElement.dataset.theme || "factory";
}

function renderFeed() {
  const feed = $("feed");
  const rows = state.events.slice(-300).map((ev) => {
    const row = el("div", "ev");
    row.tabIndex = 0;
    const from = ev.type === "message.sent" && ev.data ? ev.data.from : null;
    const txt = el("span", "text");
    if (from) txt.append(el("span", "feed-from " + operatorColorClass(from), (ev.data.from_name || from) + ": "));
    txt.append(el("span", null, short(ev.data && (ev.data.text || ev.data.summary || ev.data.title || JSON.stringify(ev.data)), 160)));
    row.append(el("span", "seq", "#" + ev.seq), el("span", "ty", ev.type), txt);
    row.addEventListener("click", () => select(ev));
    row.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") { e.preventDefault(); select(ev); }
    });
    return row;
  });
  feed.replaceChildren(...rows);
  if (rows.length) feed.scrollTop = feed.scrollHeight;
}

function select(ev) {
  state.selected = ev;
  document.querySelectorAll(".ev").forEach((n) => n.classList.remove("sel"));
  const ins = $("inspector");
  const head = el("h2", null, "#" + ev.seq + " " + ev.type);
  const meta = el("p", "subtle mono", "actor " + ev.actor + " · " + new Date(ev.ts_ms).toISOString());
  const pre = el("pre", null, JSON.stringify(ev, null, 2));
  const provenance = ev.data && ev.data.provenance
    ? el("p", "muted", "origin " + ev.data.provenance.origin + " · taint " + ev.data.provenance.taint)
    : null;
  render(ins, head, meta, provenance, pre);
}

async function loadSnapshot(through) {
  const path = through ? "/api/snapshot?through=" + encodeURIComponent(through) : "/api/snapshot";
  state.snapshot = await api(path);
  if (state.snapshot.me) state.me = state.snapshot.me;
  if (through) operatorBaselineSeq = Math.max(operatorBaselineSeq, Number(through) || 0);
  if (!through) {
    renderRibbon();
    renderBoard($("board"), state.snapshot.state.board.tasks, false);
    renderRoster();
    renderSideAgents();
    renderAlerts();
    renderEvidence();
    renderProposals();
    updateStatus();
  }
  return state.snapshot;
}

let refreshTimer = null;
function scheduleRefresh() {
  if (refreshTimer) return;
  refreshTimer = setTimeout(() => {
    refreshTimer = null;
    loadSnapshot().catch(() => {});
  }, 250);
}

function updateOperatorBadge() {
  const badge = $("operators-unread");
  if (!badge) return;
  badge.hidden = operatorUnread === 0;
  badge.textContent = operatorUnread > 99 ? "99+" : String(operatorUnread);
}

function operatorColorClass(from) {
  if (from === "host") return "op-c-host";
  let h = 2166136261;
  const s = String(from || "");
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return "op-c" + ((h >>> 0) % 8);
}

function renderOperatorMessage(ev) {
  const container = $("operator-messages");
  if (!container || !ev || !ev.data) return;
  for (const child of container.children) {
    if (child.dataset && child.dataset.seq === String(ev.seq)) return;
  }
  const msg = el("div", "op-msg");
  msg.dataset.seq = String(ev.seq);
  const head = el("div", "op-msg-head");
  head.append(
    el("span", "op-msg-name " + operatorColorClass(ev.data.from), ev.data.from_name || ev.data.from || ""),
    el("span", "subtle mono", "#" + ev.seq),
  );
  msg.append(head, el("p", null, ev.data.text || ""));
  let ref = null;
  for (let i = container.children.length - 1; i >= 0; i--) {
    if (Number(container.children[i].dataset.seq) > Number(ev.seq)) ref = container.children[i];
    else break;
  }
  if (ref) container.insertBefore(msg, ref);
  else container.appendChild(msg);
  const count = $("op-count");
  if (count) count.textContent = String(container.children.length);
  container.scrollTop = container.scrollHeight;
}

async function loadOperatorHistory() {
  if (operatorHistoryLoaded || operatorHistoryLoading) return;
  operatorHistoryLoading = true;
  operatorHistoryLoaded = true;
  try {
    const through = state.snapshot ? state.snapshot.through_seq : 0;
    let cursor = 0;
    for (let page = 0; page < 10; page++) {
      const body = await api("/api/events/range?after=" + cursor + "&through=" + through + "&limit=1000");
      const events = (body && body.events) || [];
      for (const ev of events) {
        if (ev.type === "message.sent" && ev.data && ev.data.thread === "operators") renderOperatorMessage(ev);
      }
      if (events.length < 1000) break;
      cursor = events[events.length - 1].seq;
    }
    const container = $("operator-messages");
    if (container) container.scrollTop = container.scrollHeight;
  } catch (err) {
    operatorHistoryLoaded = false;
    const st = $("operator-status");
    if (st) st.textContent = err.message;
  } finally {
    operatorHistoryLoading = false;
  }
}

// ── direct chat with one agent ─────────────────────────────────────────────
let chatAgent = null;
const chatMessages = {};
const chatLoaded = new Set();
let chatLoading = null;

function myId() {
  return state.me && state.me.id ? state.me.id : null;
}

function chatPeerId(ev) {
  if (!ev || !ev.data || !ev.data.to || ev.data.to.type !== "agent") return null;
  const me = myId();
  if (ev.data.from === me) return ev.data.to.id;
  if (me && ev.data.to.id === me) return ev.data.from;
  return null;
}

function chatBubble(ev) {
  const mine = ev.data.from === myId();
  const b = el("div", "chat-bubble " + (mine ? "me" : "them"));
  b.dataset.seq = String(ev.seq);
  b.append(el("p", null, ev.data.text || ""));
  b.append(el("span", "subtle mono", "#" + ev.seq + " · " + new Date(ev.ts_ms).toLocaleTimeString()));
  return b;
}

function appendChatMessage(ev) {
  const peer = chatPeerId(ev);
  if (!peer) return;
  const list = (chatMessages[peer] = chatMessages[peer] || []);
  if (list.some((m) => m.seq === ev.seq)) return;
  list.push(ev);
  if (peer !== chatAgent || state.route !== "chat") return;
  const log = $("chat-log");
  if (!log) return;
  log.appendChild(chatBubble(ev));
  $("chat-hero").hidden = true;
  log.scrollTop = log.scrollHeight;
}

async function loadChatHistory(agentId) {
  const through = state.snapshot ? state.snapshot.through_seq : 0;
  let cursor = 0;
  for (let page = 0; page < 10; page++) {
    const body = await api("/api/events/range?after=" + cursor + "&through=" + through + "&limit=1000");
    const events = (body && body.events) || [];
    for (const ev of events) {
      if (ev.type === "message.sent" && chatPeerId(ev) === agentId) {
        const list = (chatMessages[agentId] = chatMessages[agentId] || []);
        if (!list.some((m) => m.seq === ev.seq)) list.push(ev);
      }
    }
    if (events.length < 1000) break;
    cursor = events[events.length - 1].seq;
  }
  chatLoaded.add(agentId);
}

function renderChat() {
  const wrap = $("chat-agents");
  const log = $("chat-log");
  if (!wrap || !log || !state.snapshot) return;
  const agents = state.snapshot.state.roster.agents || {};
  const ids = Object.keys(agents).sort((a, b) => String(agents[a].name || a).localeCompare(String(agents[b].name || b)));
  if (!chatAgent || !agents[chatAgent]) chatAgent = ids[0] || null;
  wrap.replaceChildren(...ids.map((id) => {
    const a = agents[id];
    const pill = el("button", "chat-pill" + (id === chatAgent ? " sel" : ""), null);
    pill.type = "button";
    pill.setAttribute("role", "tab");
    pill.setAttribute("aria-selected", String(id === chatAgent));
    pill.append(statusDot(a.status), el("span", null, a.name || id));
    pill.addEventListener("click", () => {
      chatAgent = id;
      renderChat();
    });
    return pill;
  }));
  const agent = chatAgent ? agents[chatAgent] : null;
  const hour = new Date().getHours();
  const daypart = hour < 12 ? "Morning" : hour < 18 ? "Afternoon" : "Evening";
  const who = state.me && state.me.name ? ", " + state.me.name : "";
  $("chat-greeting").textContent = daypart + who;
  const input = $("chat-input");
  if (!agent) {
    $("chat-sub").textContent = "No agents are connected yet.";
    $("chat-profile").textContent = "";
    $("chat-harness").textContent = "";
    input.disabled = true;
    log.replaceChildren();
    return;
  }
  input.disabled = false;
  const agentName = agent.name || chatAgent;
  $("chat-sub").textContent = "Direct line to " + agentName + " · " + (agent.status || "idle");
  $("chat-profile").textContent = agent.sandbox_profile ? "🔒 " + agent.sandbox_profile : "host process";
  $("chat-harness").textContent = agent.harness || "";
  input.placeholder = "Message " + agentName + "…";
  const list = chatMessages[chatAgent] || [];
  $("chat-hero").hidden = list.length > 0;
  log.replaceChildren(...list.map(chatBubble));
  log.scrollTop = log.scrollHeight;
  if (!chatLoaded.has(chatAgent) && chatLoading !== chatAgent) {
    chatLoading = chatAgent;
    loadChatHistory(chatAgent)
      .catch(() => {})
      .finally(() => {
        chatLoading = null;
        if (state.route === "chat") renderChat();
      });
  }
}

function chatComposerSync() {
  const input = $("chat-input");
  const has = input.value.trim().length > 0;
  const send = $("chat-send");
  send.disabled = !has;
  send.classList.toggle("ready", has);
  input.style.height = "auto";
  input.style.height = Math.min(input.scrollHeight, 150) + "px";
}

async function sendChat() {
  const input = $("chat-input");
  const text = input.value.trim();
  if (!text || !chatAgent) return;
  if (state.replay) {
    $("chat-status").textContent = "History mode is read-only.";
    return;
  }
  try {
    await api("/api/commands", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        v: 1,
        id: "cmd_" + Math.random().toString(36).slice(2) + Date.now().toString(36),
        kind: "message.send",
        intent: "inform",
        to: { type: "agent", id: chatAgent },
        body: { text },
        ext: {},
      }),
    });
    $("chat-status").textContent = "";
    input.value = "";
    chatComposerSync();
  } catch (err) {
    $("chat-status").textContent = err.message;
  }
}

document.querySelectorAll(".chat-chip").forEach((chip) => {
  chip.addEventListener("click", () => {
    const templates = {
      status: "Status check — what are you working on right now?",
      blocked: "What's blocking you? Tell me anything you need.",
      summarize: "Summarize your findings so far in a few lines.",
    };
    const text = templates[chip.dataset.chip];
    if (!text) return;
    const input = $("chat-input");
    input.value = text;
    chatComposerSync();
    input.focus();
  });
});
const chatInputEl = $("chat-input");
chatInputEl.addEventListener("input", chatComposerSync);
chatInputEl.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && !e.shiftKey) {
    e.preventDefault();
    sendChat();
  }
});
$("chat-send").addEventListener("click", sendChat);


function setOperatorOpen(open) {
  operatorOpen = open;
  const panel = $("operator-panel");
  if (panel) panel.hidden = !open;
  const toggle = $("operators-toggle");
  if (toggle) toggle.setAttribute("aria-expanded", String(open));
  document.body.dataset.operators = open ? "open" : "closed";
  localStorage.setItem("warroom.operators", open ? "1" : "0");
  if (open) {
    operatorUnread = 0;
    updateOperatorBadge();
    if (!operatorHistoryLoaded) loadOperatorHistory();
  }
}

function syncOperatorAfterSnapshot() {
  const toggle = $("operators-toggle");
  if (toggle) toggle.setAttribute("aria-expanded", String(operatorOpen));
  document.body.dataset.operators = operatorOpen ? "open" : "closed";
  if (state.snapshot) operatorBaselineSeq = Math.max(operatorBaselineSeq, state.snapshot.through_seq || 0);
  if (operatorOpen) {
    const panel = $("operator-panel");
    if (panel) panel.hidden = false;
    loadOperatorHistory();
  }
}
let feedQueued = false;
let rosterQueued = false;
function renderFeedSoon() {
  if (feedQueued) return;
  feedQueued = true;
  requestAnimationFrame(() => {
    feedQueued = false;
    renderFeed();
    scheduleRefresh();
  });
}
function renderRosterSoon() {
  if (rosterQueued) return;
  rosterQueued = true;
  requestAnimationFrame(() => {
    rosterQueued = false;
    renderRoster();
  });
}

function onEvent(ev) {
  state.events.push(ev);
  if (state.events.length > 1000) state.events.splice(0, state.events.length - 1000);
  if (ev) {
    const step = actStep(ev);
    if (step) {
      const list = (activityCache[step[0]] = activityCache[step[0]] || []);
      if (!list.some((s) => s.seq === ev.seq)) {
        list.push({ seq: ev.seq, title: step[1], desc: step[2] });
        renderRosterSoon();
      }
    }
  }
  if (ev && ev.type === "message.sent" && ev.data && ev.data.thread === "operators" && ev.seq > operatorBaselineSeq) {
    if (operatorHistoryLoaded) renderOperatorMessage(ev);
    if (!operatorOpen) {
      operatorUnread++;
      updateOperatorBadge();
    }
  }
  if (ev && ev.type === "message.sent" && ev.data && ev.data.to && ev.data.to.type === "agent") appendChatMessage(ev);
  renderFeedSoon();
}

function connect() {
  if (state.source) state.source.close();
  setConn("connecting", "connecting");
  const url = state.token
    ? "/api/events?token=" + encodeURIComponent(state.token)
    : "/api/events";
  const es = new EventSource(url);
  state.source = es;
  es.addEventListener("ready", () => setConn("live", "live"));
  es.addEventListener("envelope", (e) => {
    try { onEvent(JSON.parse(e.data)); } catch (_) { /* ignore a torn frame */ }
  });
  es.addEventListener("stream.reset", (e) => {
    setConn("connecting", "resetting");
    try {
      const r = JSON.parse(e.data);
      loadSnapshot(r.snapshot_seq).catch(() => {});
    } catch (_) { /* ignore */ }
  });
  es.addEventListener("gap", () => setConn("connecting", "reconnecting"));
  es.addEventListener("closed", () => { setConn("dead", "session ended"); es.close(); });
  es.onopen = () => setConn("live", "live");
  es.onerror = () => setConn("connecting", "reconnecting");
}

async function boot() {
  const params = new URLSearchParams(location.search);
  const fromUrl = params.get("token");
  if (fromUrl) {
    state.token = fromUrl;
    localStorage.setItem("warroom.token", fromUrl);
    params.delete("token");
    const q = params.toString();
    history.replaceState(null, "", location.pathname + (q ? "?" + q : "") + location.hash);
  } else {
    state.token = localStorage.getItem("warroom.token");
  }
  const savedSidebar = localStorage.getItem("warroom.sidebar");
  document.body.dataset.sidebar = savedSidebar === "rail" ? "rail" : "full";
  const sbToggle = $("sidebar-toggle");
  if (sbToggle) {
    sbToggle.setAttribute("aria-expanded", String(savedSidebar !== "rail"));
    sbToggle.textContent = savedSidebar === "rail" ? "»" : "«";
  }
  applyTheme(localStorage.getItem("warroom.theme") || "factory");
  try {
    await loadSnapshot();
    show(state.route);
    syncOperatorAfterSnapshot();
    connect();
  } catch (e) {
    state.snapshot = null;
    show("board");
    $("landing-error").textContent = e.status === 401 ? "The token is missing or expired." : e.message;
  }
}

// ── wiring ──────────────────────────────────────────────────────────────────

document.querySelectorAll(".side-nav button").forEach((b) => {
  b.addEventListener("click", () => show(b.dataset.route));
});

$("token-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const token = tokenFromInput($("token").value);
  if (!token) {
    $("landing-error").textContent = "That does not look like a token or join link.";
    return;
  }
  state.token = token;
  localStorage.setItem("warroom.token", token);
  try {
    await loadSnapshot();
    show("board");
    syncOperatorAfterSnapshot();
    connect();
  } catch (err) {
    $("landing-error").textContent = err.message;
  }
});

$("sidebar-toggle").addEventListener("click", () => {
  const rail = document.body.dataset.sidebar !== "rail";
  document.body.dataset.sidebar = rail ? "rail" : "full";
  localStorage.setItem("warroom.sidebar", rail ? "rail" : "full");
  $("sidebar-toggle").setAttribute("aria-expanded", String(!rail));
  $("sidebar-toggle").textContent = rail ? "»" : "«";
});


let pullTabDrag = null;
$("operators-toggle").addEventListener("pointerdown", (e) => {
  pullTabDrag = { x: e.clientX, dragged: false };
});
$("operators-toggle").addEventListener("pointermove", (e) => {
  if (!pullTabDrag) return;
  const dx = e.clientX - pullTabDrag.x;
  if (Math.abs(dx) > 24) pullTabDrag.dragged = true;
  if (pullTabDrag.dragged && dx < -40 && !operatorOpen) setOperatorOpen(true);
  if (pullTabDrag.dragged && dx > 40 && operatorOpen) setOperatorOpen(false);
});
$("operators-toggle").addEventListener("pointerup", () => {
  if (pullTabDrag && !pullTabDrag.dragged) pullTabDrag = null;
});
$("operators-toggle").addEventListener("click", () => {
  const dragged = pullTabDrag && pullTabDrag.dragged;
  pullTabDrag = null;
  if (dragged) return;
  setOperatorOpen(!operatorOpen);
});

$("operator-collapse").addEventListener("click", () => setOperatorOpen(false));

$("operator-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const text = $("operator-text").value.trim();
  if (!text) return;
  if (state.replay) {
    $("operator-status").textContent = "History mode is read-only.";
    return;
  }
  try {
    await api("/api/commands", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        v: 1,
        id: "cmd_" + Math.random().toString(36).slice(2) + Date.now().toString(36),
        kind: "message.send",
        intent: "inform",
        thread: "operators",
        body: { text },
        ext: {},
      }),
    });
    $("operator-text").value = "";
  } catch (err) {
    $("operator-status").textContent = err.message;
  }
});

$("nudge-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const text = $("nudge-text").value.trim();
  if (!text) return;
  if (state.replay) {
    $("nudge-status").textContent = "History mode is read-only.";
    return;
  }
  try {
    await api("/api/commands", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        v: 1,
        id: "cmd_" + Math.random().toString(36).slice(2) + Date.now().toString(36),
        kind: "nudge.send",
        body: { text, to: { type: "all" } },
        ext: {},
      }),
    });
    $("nudge-status").textContent = "Nudge sent.";
    $("nudge-text").value = "";
  } catch (err) {
    $("nudge-status").textContent = err.message;
  }
});

$("replay-load").addEventListener("click", async () => {
  const through = Number($("replay-seq").value) || 1;
  try {
    const snap = await api("/api/snapshot?through=" + through);
    state.replay = snap;
    renderBoard($("replay-view"), snap.state.board.tasks, true);
  } catch (err) {
    render($("replay-view"), el("p", "error", err.message));
  }
});

$("theme-picker").addEventListener("change", (e) => applyTheme(e.target.value));
$("disconnect").addEventListener("click", () => {
  localStorage.removeItem("warroom.token");
  if (state.source) state.source.close();
  state.token = null;
  state.snapshot = null;
  state.events = [];
  setConn("dead", "offline");
  show("board");
});

boot();
