//! Plain digests of bytes that are not secret.

/// SHA-256 of `data` as 64 lower-case hex digits (directory names derived
/// from server keys, section 11.1).
pub fn sha256_hex(data: &[u8]) -> String {
    use std::fmt::Write as _;
    let d = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, data);
    let mut out = String::with_capacity(64);
    for b in d.as_ref() {
        let _ = write!(out, "{b:02x}");
    }
    out
}
