//! Tokens and roles.
//!
//! Only SHA-256 digests are ever stored or compared, and the comparison is
//! constant-time (`subtle`). The raw secret exists in the client's file and in memory
//! when presented; it is never written to the log or to a URL.

use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use warroom_core::{Code, ids::now_ms};

pub const TOKEN_BYTES: usize = 32;

pub fn hash_token(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

/// 32 bytes from the OS CSPRNG, base64url without padding.
pub fn random_token() -> String {
    use rand::Rng;
    let mut bytes = [0u8; TOKEN_BYTES];
    rand::rng().fill_bytes(&mut bytes);
    base64url(&bytes)
}

pub fn base64url(bytes: &[u8]) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    URL_SAFE_NO_PAD.encode(bytes)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Invite,
    Agent,
    Dashboard,
    Observer,
    Operator,
}

impl TokenKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TokenKind::Invite => "invite",
            TokenKind::Agent => "agent",
            TokenKind::Dashboard => "dashboard",
            TokenKind::Observer => "observer",
            TokenKind::Operator => "operator",
        }
    }
    #[allow(clippy::should_implement_trait)] // wire parser returns Option, not the FromStr contract
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "invite" => Some(TokenKind::Invite),
            "agent" => Some(TokenKind::Agent),
            "dashboard" => Some(TokenKind::Dashboard),
            "observer" => Some(TokenKind::Observer),
            "operator" => Some(TokenKind::Operator),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenRecord {
    pub kind: TokenKind,
    pub agent_id: Option<String>,
    pub name: Option<String>,
    /// `(login, node)` observed at join; the token is bound to it.
    pub owner: Option<(String, String)>,
    pub expires_ms: Option<i64>,
    pub uses_left: Option<u32>,
    pub revoked_ms: Option<i64>,
}

impl TokenRecord {
    pub fn usable(&self, now: i64) -> bool {
        self.revoked_ms.is_none()
            && self.expires_ms.is_none_or(|exp| now < exp)
            && self.uses_left != Some(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    Host,
    Agent {
        agent_id: String,
    },
    /// The browser dashboard: read-only.
    Dashboard,
    /// An invite token or an observer token: read-only.
    Observer,
    /// A named human operator (chat only).
    Operator {
        id: String,
    },
}

impl Role {
    pub fn is_host(&self) -> bool {
        matches!(self, Role::Host)
    }
    /// Whether this role may append commands at all.
    pub fn can_write(&self) -> bool {
        matches!(
            self,
            Role::Host | Role::Agent { .. } | Role::Operator { .. }
        )
    }
    pub fn agent_id(&self) -> Option<&str> {
        match self {
            Role::Agent { agent_id } => Some(agent_id),
            _ => None,
        }
    }
    pub fn operator_id(&self) -> Option<&str> {
        match self {
            Role::Operator { id } => Some(id),
            _ => None,
        }
    }
}

pub struct Auth {
    host_hash: [u8; 32],
    /// Set by `revoke_all` when the session ends: the host token dies too.
    host_revoked: AtomicBool,
    tokens: Mutex<HashMap<[u8; 32], TokenRecord>>,
    session_ms: i64,
}

impl Auth {
    /// `invite_uses` is how many joins the initial invite allows.
    pub fn new(host_token: &str, invite_token: &str, invite_uses: u32, session_ms: i64) -> Self {
        let mut tokens = HashMap::new();
        tokens.insert(
            hash_token(invite_token),
            TokenRecord {
                kind: TokenKind::Invite,
                agent_id: None,
                name: None,
                owner: None,
                expires_ms: Some(now_ms() + session_ms),
                uses_left: Some(invite_uses),
                revoked_ms: None,
            },
        );
        Self {
            host_hash: hash_token(host_token),
            host_revoked: AtomicBool::new(false),
            tokens: Mutex::new(tokens),
            session_ms,
        }
    }

    pub fn host_hash(&self) -> [u8; 32] {
        self.host_hash
    }

    pub fn set_host_hash(&mut self, hash: [u8; 32]) {
        self.host_hash = hash;
    }

    /// Resolves a raw token to a role. Comparison is constant-time over every digest.
    pub fn role_for(&self, token: &str) -> Option<Role> {
        let hash = hash_token(token);
        let now = now_ms();
        if bool::from(self.host_hash.ct_eq(&hash)) {
            return (!self.host_revoked.load(Ordering::SeqCst)).then_some(Role::Host);
        }
        let tokens = self.tokens.lock().unwrap();
        for (digest, record) in tokens.iter() {
            if bool::from(digest.ct_eq(&hash)) && record.usable(now) {
                return Some(match record.kind {
                    TokenKind::Agent => Role::Agent {
                        agent_id: record.agent_id.clone().unwrap_or_default(),
                    },
                    TokenKind::Dashboard => Role::Dashboard,
                    TokenKind::Operator => Role::Operator {
                        id: record.agent_id.clone().unwrap_or_default(),
                    },
                    TokenKind::Invite | TokenKind::Observer => Role::Observer,
                });
            }
        }
        None
    }

    /// Mints a token and returns the raw secret once. The caller persists the digest.
    pub fn mint(
        &self,
        kind: TokenKind,
        agent_id: Option<String>,
        owner: Option<(String, String)>,
        expires_ms: Option<i64>,
    ) -> (String, [u8; 32]) {
        let token = random_token();
        let hash = hash_token(&token);
        self.tokens.lock().unwrap().insert(
            hash,
            TokenRecord {
                kind,
                agent_id,
                owner,
                name: None,
                expires_ms,
                uses_left: None,
                revoked_ms: None,
            },
        );
        (token, hash)
    }

    pub fn mint_operator(&self, display_name: &str) -> (String, String, [u8; 32]) {
        let operator_id = format!("op_{}", &random_token()[..12]);
        let token = random_token();
        let hash = hash_token(&token);
        self.tokens.lock().unwrap().insert(
            hash,
            TokenRecord {
                kind: TokenKind::Operator,
                agent_id: Some(operator_id.clone()),
                name: Some(display_name.to_string()),
                owner: None,
                expires_ms: Some(now_ms() + self.session_ms),
                uses_left: None,
                revoked_ms: None,
            },
        );
        (operator_id, token, hash)
    }

    pub fn operator_name(&self, operator_id: &str) -> Option<String> {
        self.tokens
            .lock()
            .unwrap()
            .values()
            .find(|r| r.kind == TokenKind::Operator && r.agent_id.as_deref() == Some(operator_id))
            .and_then(|r| r.name.clone())
    }

    /// Inserts an already-hashed record (startup load from the tokens table).
    pub fn insert_hashed(&self, hash: [u8; 32], record: TokenRecord) {
        self.tokens.lock().unwrap().insert(hash, record);
    }

    /// Spends one invite use. Exhausted, expired or revoked invites are `unauthorized`.
    pub fn consume_invite(&self, token: &str) -> Result<TokenRecord, Code> {
        let hash = hash_token(token);
        let now = now_ms();
        let mut tokens = self.tokens.lock().unwrap();
        for (digest, record) in tokens.iter_mut() {
            if bool::from(digest.ct_eq(&hash)) {
                if record.kind != TokenKind::Invite || !record.usable(now) {
                    return Err(Code::Unauthorized);
                }
                match &mut record.uses_left {
                    Some(n) if *n > 0 => *n -= 1,
                    _ => return Err(Code::Unauthorized),
                }
                return Ok(record.clone());
            }
        }
        Err(Code::Unauthorized)
    }

    /// Revokes every token of an agent. Returns how many were revoked.
    pub fn revoke_agent(&self, agent_id: &str) -> usize {
        let mut n = 0;
        for record in self.tokens.lock().unwrap().values_mut() {
            if record.agent_id.as_deref() == Some(agent_id) && record.revoked_ms.is_none() {
                record.revoked_ms = Some(now_ms());
                n += 1;
            }
        }
        n
    }

    pub fn revoke_all(&self) {
        self.host_revoked.store(true, Ordering::SeqCst);
        let now = now_ms();
        for record in self.tokens.lock().unwrap().values_mut() {
            record.revoked_ms.get_or_insert(now);
        }
    }

    /// Every live record with its digest, for persistence and the dashboard.
    pub fn snapshot(&self) -> Vec<([u8; 32], TokenRecord)> {
        self.tokens
            .lock()
            .unwrap()
            .iter()
            .map(|(h, r)| (*h, r.clone()))
            .collect()
    }

    pub fn owner_of_agent(&self, agent_id: &str) -> Option<(String, String)> {
        self.tokens
            .lock()
            .unwrap()
            .values()
            .find(|r| r.agent_id.as_deref() == Some(agent_id))
            .and_then(|r| r.owner.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_tokens_are_never_kept_and_roles_come_from_digests() {
        let auth = Auth::new("host-secret", "invite-secret", 2, 60_000);
        assert_eq!(auth.role_for("host-secret"), Some(Role::Host));
        assert_eq!(auth.role_for("invite-secret"), Some(Role::Observer));
        assert_eq!(auth.role_for("wrong"), None);
        assert!(
            !auth
                .snapshot()
                .iter()
                .any(|(_, r)| r.kind == TokenKind::Agent)
        );
        auth.consume_invite("invite-secret").unwrap();
        auth.consume_invite("invite-secret").unwrap();
        assert_eq!(
            auth.consume_invite("invite-secret"),
            Err(Code::Unauthorized)
        );
    }

    #[test]
    fn ending_the_session_revokes_the_host_token_too() {
        let auth = Auth::new("host-secret", "invite-secret", 2, 60_000);
        assert_eq!(auth.role_for("host-secret"), Some(Role::Host));
        auth.revoke_all();
        assert_eq!(auth.role_for("host-secret"), None);
        assert_eq!(auth.role_for("invite-secret"), None);
    }
}
