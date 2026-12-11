//! Discord notifications: off by default, fixed payload allowlist, per-class
//! toggles, and `Retry-After` honoured on 429.
//!
//! The webhook is a secret: it is read from `WARROOM_DISCORD_WEBHOOK` or a `0600`
//! file, never from argv, and it is never logged or put in an event.

use std::{
    collections::BTreeSet,
    path::Path,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

/// Longest content Discord accepts (2000); leave room for the prefix.
const MAX_CONTENT: usize = 1900;

#[derive(Debug, Clone)]
pub struct Discord {
    webhook: Option<String>,
    classes: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostOutcome {
    Sent {
        status: u16,
        latency_ms: i64,
    },
    Failed {
        status: Option<u16>,
        error: String,
        retry_after_ms: Option<i64>,
    },
}

impl Discord {
    pub fn disabled() -> Self {
        Self {
            webhook: None,
            classes: BTreeSet::new(),
        }
    }

    /// Reads the webhook from the env var, then from `path` (0600), and the enabled
    /// classes from `WARROOM_DISCORD_CLASSES` (comma separated, default: alert).
    pub fn from_env_or_file(path: &Path) -> Self {
        let webhook = std::env::var("WARROOM_DISCORD_WEBHOOK")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                std::fs::read_to_string(path)
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            });
        let classes = std::env::var("WARROOM_DISCORD_CLASSES")
            .unwrap_or_else(|_| "alert".into())
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        Self { webhook, classes }
    }

    pub fn with_webhook(webhook: &str, classes: &[&str]) -> Self {
        Self {
            webhook: Some(webhook.to_string()),
            classes: classes.iter().map(|s| s.to_string()).collect(),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.webhook.is_some()
    }

    pub fn enabled_for(&self, class: &str) -> bool {
        self.webhook.is_some() && self.classes.contains(class)
    }

    /// The only payload shape this build can send: no embeds, no usernames, no
    /// mentions, no fields the caller controls beyond the text.
    pub fn payload(class: &str, text: &str) -> Value {
        let mut content = format!("[{class}] {text}");
        if content.chars().count() > MAX_CONTENT {
            content = content.chars().take(MAX_CONTENT - 1).collect::<String>() + "…";
        }
        json!({
            "content": content,
            "allowed_mentions": {"parse": []},
        })
    }

    /// Parses a 429's wait: the `Retry-After` header (seconds) or the JSON body
    /// (`retry_after`, seconds as a float).
    pub fn retry_after_ms(headers: Option<&str>, body: Option<&Value>) -> Option<i64> {
        if let Some(h) = headers.and_then(|h| h.trim().parse::<f64>().ok()) {
            return Some((h * 1000.0) as i64);
        }
        body.and_then(|b| b.get("retry_after"))
            .and_then(|v| v.as_f64())
            .map(|s| (s * 1000.0) as i64)
    }

    /// Posts once, retrying a 429 up to `max_retries` times, sleeping the requested
    /// wait (capped at 30 s so a hostile header cannot park the thread).
    pub fn post(&self, payload: &Value, max_retries: u32) -> PostOutcome {
        let Some(webhook) = &self.webhook else {
            return PostOutcome::Failed {
                status: None,
                error: "discord is not configured".into(),
                retry_after_ms: None,
            };
        };
        let mut attempt = 0;
        loop {
            let started = Instant::now();
            let res = reqwest::blocking::Client::new()
                .post(webhook)
                .json(payload)
                .send();
            let latency_ms = started.elapsed().as_millis() as i64;
            match res {
                Ok(r) if r.status().is_success() => {
                    return PostOutcome::Sent {
                        status: r.status().as_u16(),
                        latency_ms,
                    };
                }
                Ok(r) => {
                    let status = r.status().as_u16();
                    let header = r
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned);
                    let body: Option<Value> = r.json().ok();
                    if status == 429 && attempt < max_retries {
                        let wait = Self::retry_after_ms(header.as_deref(), body.as_ref())
                            .unwrap_or(1000)
                            .clamp(0, 30_000);
                        std::thread::sleep(Duration::from_millis(wait as u64));
                        attempt += 1;
                        continue;
                    }
                    return PostOutcome::Failed {
                        status: Some(status),
                        error: format!("HTTP {status}"),
                        retry_after_ms: Self::retry_after_ms(header.as_deref(), body.as_ref()),
                    };
                }
                Err(e) => {
                    return PostOutcome::Failed {
                        status: None,
                        error: e.to_string(),
                        retry_after_ms: None,
                    };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_has_a_fixed_allowlist_and_no_mentions() {
        let p = Discord::payload("alert", "hello @everyone <@123>");
        let obj = p.as_object().unwrap();
        assert_eq!(obj.len(), 2);
        assert!(obj.contains_key("content"));
        assert_eq!(obj["allowed_mentions"], json!({"parse": []}));
        assert!(p["content"].as_str().unwrap().starts_with("[alert] "));
        // Mentions remain text; the allowlist is what stops Discord acting on them.
        assert!(p["content"].as_str().unwrap().contains("@everyone"));
    }

    #[test]
    fn content_is_truncated_by_characters_not_bytes() {
        let long = "é".repeat(5000);
        let p = Discord::payload("alert", &long);
        let content = p["content"].as_str().unwrap();
        assert!(content.chars().count() <= MAX_CONTENT);
        assert!(content.ends_with('…'));
    }

    #[test]
    fn retry_after_prefers_the_header_then_the_body() {
        let body = json!({"retry_after": 2.5});
        assert_eq!(
            Discord::retry_after_ms(Some("1.5"), Some(&body)),
            Some(1500)
        );
        assert_eq!(Discord::retry_after_ms(None, Some(&body)), Some(2500));
        assert_eq!(Discord::retry_after_ms(None, None), None);
        assert_eq!(Discord::retry_after_ms(Some("nonsense"), None), None);
    }

    #[test]
    fn disabled_by_default_and_per_class() {
        let d = Discord::disabled();
        assert!(!d.is_enabled());
        assert!(!d.enabled_for("alert"));
        let d = Discord::with_webhook("https://example.invalid/hook", &["alert"]);
        assert!(d.enabled_for("alert"));
        assert!(!d.enabled_for("report"));
    }
}
