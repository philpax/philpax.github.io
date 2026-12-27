use sha2::{Digest as _, Sha256};

/// The SHA-256 of `contents` in hexadecimal.
pub fn sha256(contents: &[u8]) -> String {
    hex(&Sha256::digest(contents))
}

/// `bytes` in hexadecimal.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
