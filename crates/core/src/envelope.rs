use serde::{Deserialize, Serialize};

use crate::{error::Code, version::PROTOCOL_MAJOR};

/// Longest `text` field a command may carry.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;
/// Largest `ext` object a command may carry.
pub const MAX_EXT_BYTES: usize = 4 * 1024;
/// Largest serialized `body` a command may carry.
pub const MAX_BODY_BYTES: usize = 256 * 1024;
/// Largest command id.
pub const MAX_ID_BYTES: usize = 128;

/// What a message asks of its receiver (protocol §7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Intent {
    Inform,
    Request,
    Propose,
    Accept,
    Reject,
    Ask,
    Done,
}

impl Intent {
    pub fn as_str(self) -> &'static str {
        match self {
            Intent::Inform => "inform",
            Intent::Request => "request",
            Intent::Propose => "propose",
            Intent::Accept => "accept",
            Intent::Reject => "reject",
            Intent::Ask => "ask",
            Intent::Done => "done",
        }
    }

    #[allow(clippy::should_implement_trait)] // wire parser returns Option/Value, not the FromStr contract
    pub fn from_str(s: &str) -> Option<Self> {
        [
            Intent::Inform,
            Intent::Request,
            Intent::Propose,
            Intent::Accept,
            Intent::Reject,
            Intent::Ask,
            Intent::Done,
        ]
        .into_iter()
        .find(|i| i.as_str() == s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Target {
    Agent { id: String },
    Room,
    Task { id: String },
}

/// Client -> hub command. Commands are never stored; only the events they append.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Command {
    pub v: u8,
    pub id: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Target>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<Intent>,
    #[serde(default)]
    pub body: serde_json::Value,
    #[serde(default)]
    pub ext: serde_json::Value,
}

impl Command {
    pub fn new(kind: &str, body: serde_json::Value) -> Self {
        Self {
            v: PROTOCOL_MAJOR,
            id: crate::ids::new_id("cmd"),
            kind: kind.to_string(),
            to: None,
            thread: None,
            reply_to: None,
            intent: None,
            body,
            ext: serde_json::Value::Object(Default::default()),
        }
    }

    /// Rejects anything the hub must not accept from an agent, with the exact
    /// error code the client will see.
    pub fn validate(&self) -> Result<(), Code> {
        if self.v != PROTOCOL_MAJOR {
            return Err(Code::VersionMismatch);
        }
        if self.id.is_empty() || self.id.len() > MAX_ID_BYTES {
            return Err(Code::Invalid);
        }
        if self.kind.is_empty() {
            return Err(Code::Invalid);
        }
        if let Some(thread) = &self.thread
            && thread.len() > MAX_ID_BYTES
        {
            return Err(Code::Invalid);
        }
        if let Some(reply_to) = &self.reply_to
            && reply_to.len() > MAX_ID_BYTES
        {
            return Err(Code::Invalid);
        }
        let ext_len = serde_json::to_vec(&self.ext)
            .map(|v| v.len())
            .unwrap_or(usize::MAX);
        if ext_len > MAX_EXT_BYTES {
            return Err(Code::TooLarge);
        }
        let body_len = serde_json::to_vec(&self.body)
            .map(|v| v.len())
            .unwrap_or(usize::MAX);
        if body_len > MAX_BODY_BYTES {
            return Err(Code::TooLarge);
        }
        if let Some(text) = self.body.get("text").and_then(|t| t.as_str())
            && text.len() > MAX_TEXT_BYTES
        {
            return Err(Code::TooLarge);
        }
        Ok(())
    }
}
