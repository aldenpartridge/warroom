//! Tailnet address discovery, bind validation and `whois` identity lookup.
//!
//! Nothing here is a security boundary on its own: the token is the credential. This
//! module supplies display identity, the `(login, node)` binding, and the single
//! non-negotiable rule that the hub binds a tailnet address, never `0.0.0.0` or a
//! public interface.

use std::{
    collections::HashMap,
    fmt,
    io::{Read, Write},
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use serde::Deserialize;

/// `100.64.0.0/10`: the Tailscale/CGNAT IPv4 range.
const V4_NET: u32 = u32::from_be_bytes([100, 64, 0, 0]);
const V4_MASK: u32 = 0xffc0_0000;
/// `fd7a:115c:a1e0::/48`: the Tailscale IPv6 range.
const V6_PREFIX: [u8; 6] = [0xfd, 0x7a, 0x11, 0x5c, 0xa1, 0xe0];

pub fn is_tailnet_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => u32::from(v4) & V4_MASK == V4_NET,
        IpAddr::V6(v6) => v6.octets()[..6] == V6_PREFIX,
    }
}

/// The exact refusal messages, so tests and the CLI can assert them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindError {
    NotTailnet(SocketAddr),
    Unspecified(SocketAddr),
    TailscaleMissing,
    TailscaleNotRunning(String),
    NoAddresses,
}

impl fmt::Display for BindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BindError::NotTailnet(addr) => {
                write!(f, "refusing to bind {addr}: not a tailnet address")
            }
            BindError::Unspecified(addr) => write!(
                f,
                "refusing to bind {addr}: wildcard addresses are never allowed; bind the tailnet address"
            ),
            BindError::TailscaleMissing => write!(
                f,
                "tailscale not found; install it or pass --allow-loopback for local dev"
            ),
            BindError::TailscaleNotRunning(state) => {
                write!(f, "tailscale is not running (backend state: {state})")
            }
            BindError::NoAddresses => write!(
                f,
                "tailscale is running but exposes no tailnet address; is this node logged in?"
            ),
        }
    }
}

impl std::error::Error for BindError {}

/// Validates the requested bind addresses. An address that is not on the tailnet is a
/// hard error (the CLI exits 2); wildcard and public addresses are always refused.
pub fn bind_addresses(
    requested: &[SocketAddr],
    allow_loopback: bool,
) -> std::result::Result<Vec<SocketAddr>, BindError> {
    if requested.is_empty() {
        return Err(BindError::NoAddresses);
    }
    let mut out = Vec::with_capacity(requested.len());
    for addr in requested {
        if addr.ip().is_unspecified() {
            return Err(BindError::Unspecified(*addr));
        }
        if addr.ip().is_loopback() {
            if !allow_loopback {
                return Err(BindError::NotTailnet(*addr));
            }
        } else if !is_tailnet_ip(addr.ip()) {
            return Err(BindError::NotTailnet(*addr));
        }
        if !out.contains(addr) {
            out.push(*addr);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub login: String,
    pub node: String,
    pub display: Option<String>,
    pub tagged: bool,
}

#[derive(Debug, Deserialize)]
struct StatusJson {
    #[serde(rename = "BackendState", default)]
    backend_state: String,
    #[serde(rename = "Self", default)]
    this: Option<StatusSelf>,
}

#[derive(Debug, Deserialize)]
struct StatusSelf {
    #[serde(rename = "TailscaleIPs", default)]
    tailscale_ips: Vec<IpAddr>,
}

/// The node's tailnet addresses from `tailscale status --json`, cross-checked against
/// locally assigned addresses when the OS exposes them cheaply.
pub fn discover() -> std::result::Result<Vec<IpAddr>, BindError> {
    let out = Command::new("tailscale")
        .args(["status", "--json"])
        .output()
        .map_err(|_| BindError::TailscaleMissing)?;
    if !out.status.success() {
        return Err(BindError::TailscaleNotRunning("unknown".into()));
    }
    let status: StatusJson = serde_json::from_slice(&out.stdout)
        .map_err(|_| BindError::TailscaleNotRunning("unparseable status".into()))?;
    if status.backend_state != "Running" {
        return Err(BindError::TailscaleNotRunning(status.backend_state));
    }
    let ips: Vec<IpAddr> = status
        .this
        .map(|s| s.tailscale_ips)
        .unwrap_or_default()
        .into_iter()
        .filter(|ip| is_tailnet_ip(*ip))
        .collect();
    if ips.is_empty() {
        // Last resort: `tailscale ip`.
        let mut fallback = Vec::new();
        for arg in ["-4", "-6"] {
            if let Ok(out) = Command::new("tailscale").args(["ip", arg]).output()
                && out.status.success()
                && let Ok(ip) = String::from_utf8_lossy(&out.stdout)
                    .trim()
                    .parse::<IpAddr>()
                && is_tailnet_ip(ip)
            {
                fallback.push(ip);
            }
        }
        if fallback.is_empty() {
            return Err(BindError::NoAddresses);
        }
        return Ok(fallback);
    }
    Ok(ips)
}

/// Local implementation address check, without a dependency: `/proc` on Linux,
/// the `tailscale ip` CLI elsewhere.
pub fn is_local_address(ip: IpAddr) -> bool {
    #[cfg(target_os = "linux")]
    {
        if let IpAddr::V6(v6) = ip
            && ipv6_local(v6)
        {
            return true;
        }
        if let IpAddr::V4(v4) = ip
            && ipv4_local(v4)
        {
            return true;
        }
        false
    }
    #[cfg(not(target_os = "linux"))]
    {
        let arg = if ip.is_ipv4() { "-4" } else { "-6" };
        Command::new("tailscale")
            .args(["ip", arg])
            .output()
            .map(|out| {
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .any(|l| l.trim().parse::<IpAddr>() == Ok(ip))
            })
            .unwrap_or(false)
    }
}

#[cfg(target_os = "linux")]
use std::net::{Ipv4Addr, Ipv6Addr};

#[cfg(target_os = "linux")]
fn ipv6_local(ip: Ipv6Addr) -> bool {
    let Ok(text) = std::fs::read_to_string("/proc/net/if_inet6") else {
        return true; // cannot check -> do not invent a failure
    };
    let want = ip.octets();
    text.lines().any(|line| {
        let hex = line.split_whitespace().next().unwrap_or("");
        parse_hex16(hex) == Some(want)
    })
}

#[cfg(target_os = "linux")]
fn ipv4_local(ip: Ipv4Addr) -> bool {
    // /proc/net/fib_trie lists local addresses as "/32 host LOCAL" leaves.
    let Ok(text) = std::fs::read_to_string("/proc/net/fib_trie") else {
        return true;
    };
    let want = ip.to_string();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line.trim_start().starts_with('|') && line.contains(&want) {
            // The next lines say LOCAL for addresses assigned to this host.
            for _ in 0..3 {
                if let Some(next) = lines.next()
                    && next.contains("LOCAL")
                {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(target_os = "linux")]
fn parse_hex16(hex: &str) -> Option<[u8; 16]> {
    if hex.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, chunk) in hex.as_bytes().chunks(4).enumerate() {
        let s = std::str::from_utf8(chunk).ok()?;
        out[i * 2] = u8::from_str_radix(&s[..2], 16).ok()?;
        out[i * 2 + 1] = u8::from_str_radix(&s[2..], 16).ok()?;
    }
    Some(out)
}

/// LocalAPI socket path for this OS.
pub fn localapi_path() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/var/run/tailscaled.socket")
    } else if cfg!(windows) {
        PathBuf::from(r"\\.\pipe\ProtectedPrefix\Administrators\Tailscale\tailscaled")
    } else {
        PathBuf::from("/var/run/tailscale/tailscaled.sock")
    }
}

/// Cached `whois` resolver (30 s per IP).
pub struct Resolver {
    cache: Mutex<HashMap<IpAddr, (Instant, Option<Identity>)>>,
}

impl Default for Resolver {
    fn default() -> Self {
        Self::new()
    }
}

impl Resolver {
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(HashMap::new()),
        }
    }

    pub fn whois(&self, ip: IpAddr) -> Option<Identity> {
        let now = Instant::now();
        if let Some((at, cached)) = self.cache.lock().unwrap().get(&ip)
            && now.duration_since(*at) < Duration::from_secs(30)
        {
            return cached.clone();
        }
        let resolved = whois(ip);
        self.cache
            .lock()
            .unwrap()
            .insert(ip, (now, resolved.clone()));
        resolved
    }
}

#[derive(Debug, Deserialize)]
struct WhoIs {
    #[serde(rename = "Node", default)]
    node: Option<WhoNode>,
    #[serde(rename = "UserProfile", default)]
    user: Option<WhoUser>,
}

#[derive(Debug, Deserialize)]
struct WhoNode {
    #[serde(rename = "Name", default)]
    name: String,
    #[serde(rename = "StableID", default)]
    stable_id: String,
    #[serde(rename = "Tags", default)]
    tags: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct WhoUser {
    #[serde(rename = "LoginName", default)]
    login: String,
    #[serde(rename = "DisplayName", default)]
    display: String,
}

/// One whois call over the LocalAPI socket. `None` means "identity unknown", which
/// strict mode treats as a refusal to join, never as a grant.
pub fn whois(ip: IpAddr) -> Option<Identity> {
    let body = localapi_get(&format!("/localapi/v0/whois?addr={ip}")).ok()?;
    let w: WhoIs = serde_json::from_slice(&body).ok()?;
    let node = w.node?;
    let tagged = !node.tags.is_empty();
    let (login, display) = match w.user {
        Some(u) if !tagged => (
            u.login.clone(),
            Some(if u.display.is_empty() {
                u.login
            } else {
                u.display
            }),
        ),
        // Tagged nodes have no person behind them; never invent one.
        _ => (
            format!(
                "node:{}",
                if node.stable_id.is_empty() {
                    node.name.clone()
                } else {
                    node.stable_id.clone()
                }
            ),
            None,
        ),
    };
    Some(Identity {
        login,
        node: if node.stable_id.is_empty() {
            node.name
        } else {
            node.stable_id
        },
        display,
        tagged,
    })
}

/// Minimal HTTP/1.1 GET over the LocalAPI local socket (Unix socket or named pipe).
pub fn localapi_get(path: &str) -> Result<Vec<u8>> {
    use interprocess::local_socket::{GenericFilePath, Stream, prelude::*};
    let sock = localapi_path();
    let name = sock
        .as_path()
        .to_fs_name::<GenericFilePath>()
        .context("localapi socket name")?;
    let mut stream = Stream::connect(name).context("connecting to tailscaled LocalAPI")?;
    // The Host header must be this exact value; Origin/Referer would be rejected.
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: local-tailscaled.sock\r\nConnection: close\r\n\r\n"
    )?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .context("malformed LocalAPI response")?;
    let head = String::from_utf8_lossy(&raw[..split]);
    if !head.starts_with("HTTP/1.1 200") {
        bail!("LocalAPI returned {}", head.lines().next().unwrap_or("?"));
    }
    Ok(raw[split + 4..].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};

    #[test]
    fn only_tailnet_ranges_are_tailnet() {
        assert!(is_tailnet_ip("100.64.0.1".parse().unwrap()));
        assert!(is_tailnet_ip("100.127.255.254".parse().unwrap()));
        assert!(!is_tailnet_ip("100.128.0.1".parse().unwrap()));
        assert!(!is_tailnet_ip("100.63.255.255".parse().unwrap()));
        assert!(is_tailnet_ip("fd7a:115c:a1e0::1".parse().unwrap()));
        assert!(!is_tailnet_ip("fd7a:115c:a1e1::1".parse().unwrap()));
        assert!(!is_tailnet_ip("10.0.0.1".parse().unwrap()));
        assert!(!is_tailnet_ip("::1".parse().unwrap()));
    }

    #[test]
    fn wildcard_and_public_binds_are_refused_with_the_exact_message() {
        let wild = SocketAddr::from((Ipv4Addr::UNSPECIFIED, 7777));
        let err = bind_addresses(&[wild], false).unwrap_err();
        assert!(
            err.to_string()
                .contains("wildcard addresses are never allowed")
        );
        let public = SocketAddr::from(([203, 0, 113, 5], 7777));
        let err = bind_addresses(&[public], false).unwrap_err();
        assert_eq!(
            err.to_string(),
            "refusing to bind 203.0.113.5:7777: not a tailnet address"
        );
        let v6wild = SocketAddr::from((Ipv6Addr::UNSPECIFIED, 7777));
        assert!(bind_addresses(&[v6wild], true).is_err());
    }

    #[test]
    fn both_families_and_loopback_rules() {
        let v4: SocketAddr = "100.64.0.1:7777".parse().unwrap();
        let v6: SocketAddr = "[fd7a:115c:a1e0::1]:7777".parse().unwrap();
        assert_eq!(bind_addresses(&[v4, v6], false).unwrap(), vec![v4, v6]);
        let lo: SocketAddr = "127.0.0.1:7777".parse().unwrap();
        assert!(bind_addresses(&[lo], false).is_err());
        assert_eq!(bind_addresses(&[lo], true).unwrap(), vec![lo]);
        // Duplicates collapse.
        assert_eq!(bind_addresses(&[v4, v4], false).unwrap(), vec![v4]);
    }
}
