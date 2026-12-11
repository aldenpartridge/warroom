//! SSE with resume, reset and cancellation (architecture §5.1 I6, §7.1, §7.5).
//!
//! `Last-Event-ID` (or `?last=`) resumes from the durable log; an unknown or aged-out
//! cursor gets an explicit `stream.reset` frame carrying the oldest retained seq and a
//! snapshot seq, never a silent replay from zero and never a silent gap.

use std::{
    collections::VecDeque,
    convert::Infallible,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use axum::{
    extract::State,
    http::StatusCode,
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
};
use futures_util::{StreamExt, stream};
use tokio_stream::wrappers::{BroadcastStream, errors::BroadcastStreamRecvError};
use tokio_util::sync::CancellationToken;
use warroom_core::{Code, EventEnvelope};

use crate::{Hub, MAX_SSE_PER_TOKEN, api::TokenKey, auth::Role, error};

/// Decrements the subscriber gauge however the stream ends.
struct SubGuard {
    hub: Arc<Hub>,
    key: String,
}

impl Drop for SubGuard {
    fn drop(&mut self) {
        let mut subs = self.hub.subscribers.lock().unwrap();
        if let Some(n) = subs.get_mut(&self.key) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                subs.remove(&self.key);
            }
        }
        self.hub
            .metrics
            .sse_subscribers
            .fetch_sub(1, Ordering::Relaxed);
    }
}

struct SseState {
    replay: VecDeque<EventEnvelope>,
    live: BroadcastStream<EventEnvelope>,
    cursor: i64,
    cancel: CancellationToken,
    done: bool,
    /// Held for the life of the stream so the subscriber count is exact.
    _guard: SubGuard,
}

pub async fn events(State(hub): State<Arc<Hub>>, req: axum::extract::Request) -> Response {
    let role = req
        .extensions()
        .get::<Role>()
        .cloned()
        .unwrap_or(Role::Observer);
    let key = req
        .extensions()
        .get::<TokenKey>()
        .map(|k| k.0.clone())
        .unwrap_or_else(|| "anon".into());
    let last = req
        .headers()
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<i64>().ok())
        .or_else(|| {
            req.uri().query().and_then(|q| {
                q.split('&')
                    .find_map(|p| p.strip_prefix("last="))
                    .and_then(|v| v.parse::<i64>().ok())
            })
        })
        .unwrap_or(0);

    {
        let mut subs = hub.subscribers.lock().unwrap();
        let n = subs.entry(key.clone()).or_insert(0);
        if *n >= MAX_SSE_PER_TOKEN {
            return error(
                StatusCode::TOO_MANY_REQUESTS,
                Code::RateLimited,
                "too many concurrent event streams for this token",
            );
        }
        *n += 1;
    }
    hub.metrics.sse_subscribers.fetch_add(1, Ordering::Relaxed);
    let guard = SubGuard {
        hub: hub.clone(),
        key,
    };

    let max_seq = hub.seq.load(Ordering::SeqCst);
    let oldest = {
        let store = hub.store.lock().unwrap();
        store.min_seq().unwrap_or(0)
    };
    // Unknown or aged-out cursor: reset explicitly, then replay from the oldest event.
    let reset = if last < 0 || last > max_seq || (last > 0 && last + 1 < oldest) {
        Some(serde_json::json!({"oldest_seq": oldest, "snapshot_seq": max_seq}))
    } else {
        None
    };
    // Fresh connect (no cursor) tails live events only: the client already
    // loaded a snapshot, and replaying the whole log would flood it. A real
    // cursor (> 0) resumes from the durable log.
    let from = if reset.is_some() {
        oldest - 1
    } else if last == 0 {
        max_seq
    } else {
        last
    };
    // Subscribe BEFORE reading the log: everything after this point is also live, and
    // the seq filter dedupes; nothing can fall in the gap.
    let live = BroadcastStream::new(hub.tx.subscribe());
    let replay = {
        let store = hub.store.lock().unwrap();
        store.after(from, 100_000).unwrap_or_default()
    };
    let cancel = match &role {
        Role::Agent { agent_id } => hub
            .agent_cancel
            .lock()
            .unwrap()
            .get(agent_id)
            .cloned()
            .unwrap_or_default(),
        _ => hub.session_cancel.child_token(),
    };

    let state = SseState {
        replay: replay.into(),
        live,
        cursor: from,
        cancel,
        done: false,
        _guard: guard,
    };
    let ready = stream::once(async move {
        Ok::<_, Infallible>(
            Event::default().event("ready").data(
                serde_json::json!({"seq": max_seq, "protocol_major": warroom_core::PROTOCOL_MAJOR})
                    .to_string(),
            ),
        )
    });
    let reset =
        stream::iter(reset.map(|r| {
            Ok::<_, Infallible>(Event::default().event("stream.reset").data(r.to_string()))
        }));
    let body = stream::unfold(state, |mut st| async move {
        loop {
            if st.done {
                return None;
            }
            if let Some(ev) = st.replay.pop_front() {
                if ev.core.seq <= st.cursor {
                    continue;
                }
                st.cursor = ev.core.seq;
                return Some((Ok::<_, Infallible>(envelope_event(&ev)), st));
            }
            tokio::select! {
                _ = st.cancel.cancelled() => {
                    st.done = true;
                    return Some((Ok(Event::default().event("closed").data("{}")), st));
                }
                item = st.live.next() => match item {
                    Some(Ok(ev)) => {
                        if ev.core.seq <= st.cursor {
                            continue;
                        }
                        st.cursor = ev.core.seq;
                        return Some((Ok(envelope_event(&ev)), st));
                    }
                    Some(Err(BroadcastStreamRecvError::Lagged(n))) => {
                        st.done = true;
                        return Some((Ok(Event::default().event("gap").data(
                            serde_json::json!({"missed": n, "last_seq": st.cursor}).to_string(),
                        )), st));
                    }
                    None => return None,
                }
            }
        }
    });
    let stream = ready.chain(reset).chain(body);
    Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("hb"),
        )
        .into_response()
}

fn envelope_event(ev: &EventEnvelope) -> Event {
    Event::default()
        .event("envelope")
        .id(ev.core.seq.to_string())
        .data(serde_json::to_string(ev).unwrap_or_else(|_| "{}".into()))
}
