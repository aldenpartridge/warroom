use serde::{Deserialize, Serialize};

/// Closed error enum (architecture §7.4). Clients branch on the code, never on prose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    Unauthorized,
    HostOnly,
    RateLimited,
    TooLarge,
    ContextRequired,
    ConflictClaim,
    NotFound,
    Invalid,
    UnknownEvent,
    VersionMismatch,
    Paused,
    Killswitch,
    Internal,
}

impl Code {
    pub const ALL: &'static [Code] = &[
        Code::Unauthorized,
        Code::HostOnly,
        Code::RateLimited,
        Code::TooLarge,
        Code::ContextRequired,
        Code::ConflictClaim,
        Code::NotFound,
        Code::Invalid,
        Code::UnknownEvent,
        Code::VersionMismatch,
        Code::Paused,
        Code::Killswitch,
        Code::Internal,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Code::Unauthorized => "unauthorized",
            Code::HostOnly => "host_only",
            Code::RateLimited => "rate_limited",
            Code::TooLarge => "too_large",
            Code::ContextRequired => "context_required",
            Code::ConflictClaim => "conflict_claim",
            Code::NotFound => "not_found",
            Code::Invalid => "invalid",
            Code::UnknownEvent => "unknown_event",
            Code::VersionMismatch => "version_mismatch",
            Code::Paused => "paused",
            Code::Killswitch => "killswitch",
            Code::Internal => "internal",
        }
    }

    #[allow(clippy::should_implement_trait)] // wire parser returns Option/Value, not the FromStr contract
    pub fn from_str(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|c| c.as_str() == s)
    }

    /// HTTP status the hub uses for this code.
    pub fn http_status(self) -> u16 {
        match self {
            Code::Unauthorized => 401,
            Code::HostOnly => 403,
            Code::RateLimited => 429,
            Code::TooLarge => 413,
            Code::ContextRequired => 428,
            Code::ConflictClaim => 409,
            Code::NotFound => 404,
            Code::Invalid => 400,
            Code::UnknownEvent => 400,
            Code::VersionMismatch => 426,
            Code::Paused => 423,
            Code::Killswitch => 423,
            Code::Internal => 500,
        }
    }
}

/// The body of an error response: `{"error": {code, message, retryable, docs?}}`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ErrorBody {
    pub code: Code,
    pub message: String,
    #[serde(default)]
    pub retryable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub docs: Option<String>,
}

impl ErrorBody {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: false,
            docs: None,
        }
    }

    pub fn retryable(mut self) -> Self {
        self.retryable = true;
        self
    }
}
