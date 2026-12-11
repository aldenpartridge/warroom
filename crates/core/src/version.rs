/// Protocol major version carried by every command and join link.
pub const PROTOCOL_MAJOR: u8 = 1;

/// Returns a human-readable reason when a peer's major version is incompatible.
pub fn incompatible(peer_major: u8) -> Option<String> {
    if peer_major == PROTOCOL_MAJOR {
        None
    } else {
        Some(format!(
            "protocol mismatch: this client speaks v{PROTOCOL_MAJOR}, the hub speaks v{peer_major}. \
             Build and deploy one binary version for the whole group."
        ))
    }
}
