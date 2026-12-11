/* Live dashboard for the walking skeleton. All agent content goes through
   textContent: never innerHTML. */
(function () {
  'use strict';
  var params = new URLSearchParams(location.search);
  var token = params.get('token') || '';
  var feed = document.getElementById('feed');
  var agents = document.getElementById('agents');
  var agentCount = document.getElementById('agent-count');
  var conn = document.getElementById('conn');
  var status = document.getElementById('status');
  var notice = document.getElementById('notice');
  var seen = new Set();
  var count = 0;

  function el(tag, cls, text) {
    var n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text !== undefined) n.textContent = text;
    return n;
  }

  function summarize(ev) {
    var d = ev.data || {};
    if (ev.type === 'message.sent') return (d.from || '?') + ': ' + (d.text || '');
    if (ev.type === 'task.created') return 'new task ' + (d.task_id || '') + ' ' + (d.title || '');
    if (ev.type === 'task.claimed') return (d.agent_id || '?') + ' claimed ' + (d.task_id || '') + ' via ' + (d.approach || '');
    if (ev.type === 'task.solved') return (d.by || '?') + ' solved ' + (d.task_id || '');
    if (ev.type === 'session.created') return 'session ' + (d.session_id || '') + ' started';
    return ev.type;
  }

  function addAgent(name, harness) {
    if (agents.querySelector('[data-name="' + CSS.escape(name) + '"]')) return;
    var li = el('li', 'agent');
    li.setAttribute('data-name', name);
    li.appendChild(el('span', 'dot'));
    li.appendChild(el('span', 'aname', name));
    li.appendChild(el('span', 'aharness', harness || ''));
    agents.appendChild(li);
    agentCount.textContent = String(agents.children.length);
  }

  function addEvent(ev) {
    if (seen.has(ev.seq)) return;
    seen.add(ev.seq);
    count += 1;
    var row = el('li', 'ev');
    row.setAttribute('data-seq', String(ev.seq));
    row.appendChild(el('span', 'seq', String(ev.seq)));
    row.appendChild(el('span', 'type', ev.type));
    row.appendChild(el('span', 'actor', ev.actor));
    var text = summarize(ev);
    row.appendChild(el('span', 'text', text));
    if (ev.data && ev.data.provenance && ev.data.provenance.taint === 'tainted') {
      row.appendChild(el('span', 'taint', 'tainted'));
    }
    feed.insertBefore(row, feed.firstChild);
    while (feed.children.length > 200) feed.removeChild(feed.lastChild);
    status.textContent = 'events ' + count;
    if (ev.type === 'message.sent' && ev.data && ev.data.from) {
      addAgent(ev.data.from, ev.data.from.split('/')[1] || '');
    }
  }

  if (!token) {
    notice.textContent = 'Append ?token=<invite or host token> to this URL.';
    return;
  }

  fetch('/api/board?token=' + encodeURIComponent(token))
    .then(function (r) { if (!r.ok) throw new Error('board ' + r.status); return r.json(); })
    .then(function (b) {
      document.getElementById('session').textContent = 'seq ' + b.seq;
      (b.agents || []).forEach(function (a) { addAgent(a.name, a.harness); });
    })
    .catch(function (e) { notice.textContent = 'Could not load the board: ' + e.message; });

  var es = new EventSource('/api/events?token=' + encodeURIComponent(token));
  es.onopen = function () { conn.textContent = 'live'; conn.className = 'conn live'; };
  es.onerror = function () { conn.textContent = 'disconnected'; conn.className = 'conn off'; };
  es.onmessage = function (m) {
    try { addEvent(JSON.parse(m.data)); } catch (e) { /* ignore malformed frame */ }
  };
})();
