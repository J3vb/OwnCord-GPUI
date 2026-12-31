//! The signed `update-manifest.json` and the signatures around it.
//!
//! A signature counts only with the comment it was made for, compared whole:
//! the manifest's names its channel, version, sequence and end date, a
//! package's names its version and target. A signature of one release or one
//! system can then never pass for another.

use std::collections::BTreeMap;
use std::io::Read;

use jiff::Timestamp;
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use super::UpdateError;

/// The largest manifest read.
pub(super) const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
/// The largest signature file read. One by our key is about 11 KB (D-593).
pub(super) const MAX_SIGNATURE_BYTES: u64 = 16 * 1024;
/// The largest package a manifest may name.
const MAX_PACKAGE_BYTES: u64 = 1024 * 1024 * 1024;
/// The manifest format this app reads.
pub(super) const SCHEMA: u32 = 1;

/// A release as its channel announces it. Only made by [`Manifest::open`],
/// so one that exists was signed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "release-tool", derive(serde::Serialize))]
pub(super) struct Manifest {
    pub channel: String,
    pub version: Version,
    /// Goes up with every manifest signed for the channel.
    pub sequence: u64,
    /// Past this date it says nothing about what is newest.
    pub expires: Timestamp,
    /// Older versions than this must update.
    #[serde(default)]
    pub min_supported_version: Option<Version>,
    /// The protocol epoch the release speaks.
    pub protocol_epoch: u32,
    #[serde(default)]
    pub rollout: Rollout,
    /// The release's page.
    pub notes_url: String,
    /// The release's section of `CHANGELOG.md`; empty in a manifest from
    /// before this field.
    #[serde(default)]
    pub notes: String,
    /// The packages, by target (`windows-x86_64-nsis`, ...).
    pub platforms: BTreeMap<String, Package>,
}

/// How many installs are offered the release without asking for it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "release-tool", derive(serde::Serialize))]
pub(super) struct Rollout {
    pub percent: u8,
    #[serde(default)]
    pub salt: String,
}

impl Default for Rollout {
    fn default() -> Self {
        Self {
            percent: 100,
            salt: String::new(),
        }
    }
}

/// One package of a release.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "release-tool", derive(serde::Serialize))]
pub struct Package {
    /// Where it is; its signature is at the same address plus `.minisig`.
    pub url: String,
    /// Its exact size in bytes.
    pub size: u64,
    /// Its SHA-256 in lower-case hex.
    pub sha256: String,
}

impl Manifest {
    /// The manifest in `bytes`, when one of `keys` signed it as it is. An
    /// unsigned or changed one is never looked at.
    pub(super) fn open(
        bytes: &[u8],
        signature: &[u8],
        keys: &[PublicKey],
    ) -> Result<Self, UpdateError> {
        #[derive(Deserialize)]
        struct Format {
            schema: u32,
        }

        let signature = read_signature(signature)?;
        if !keys
            .iter()
            .any(|key| key.verify(bytes, &signature, false).is_ok())
        {
            return Err(UpdateError::NotSigned);
        }
        // Signed from here on; a surprise is a newer format or our mistake.
        let format: Format = serde_json::from_slice(bytes).map_err(|_| UpdateError::Unreadable)?;
        if format.schema != SCHEMA {
            return Err(UpdateError::Unreadable);
        }
        let manifest: Self = serde_json::from_slice(bytes).map_err(|_| UpdateError::Unreadable)?;
        if signature.trusted_comment() != manifest.comment() {
            return Err(UpdateError::NotSigned);
        }
        if manifest
            .platforms
            .values()
            .any(|p| p.size == 0 || p.size > MAX_PACKAGE_BYTES)
        {
            return Err(UpdateError::Unreadable);
        }
        Ok(manifest)
    }

    /// The comment its signature carries.
    pub(super) fn comment(&self) -> String {
        format!(
            "owncord-native manifest channel={} version={} sequence={} expires={}",
            self.channel, self.version, self.sequence, self.expires
        )
    }
}

/// The comment the signature of a package carries.
pub(super) fn package_comment(version: &Version, target: &str) -> String {
    format!("owncord-native package version={version} target={target}")
}

fn read_signature(bytes: &[u8]) -> Result<Signature, UpdateError> {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| Signature::decode(text).ok())
        .ok_or(UpdateError::NotSigned)
}

impl Package {
    /// Whether all of `file` is this package of `version` for `target`: its
    /// size, its hash and a signature by one of `keys` with that version and
    /// target in it. Blocking.
    pub(super) fn check(
        &self,
        mut file: impl Read,
        signature: &[u8],
        keys: &[PublicKey],
        version: &Version,
        target: &str,
    ) -> Result<(), UpdateError> {
        let signature = read_signature(signature)?;
        if signature.trusted_comment() != package_comment(version, target) {
            return Err(UpdateError::NotSigned);
        }
        let mut checks: Vec<_> = keys
            .iter()
            .filter_map(|key| key.verify_stream(&signature).ok())
            .collect();
        let mut hash = Sha256::new();
        let mut size = 0_u64;
        let mut piece = vec![0; 256 * 1024];
        loop {
            let read = match file.read(&mut piece) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(UpdateError::Disk),
            };
            let bytes = piece.get(..read).unwrap_or_default();
            size = size.saturating_add(u64::try_from(read).unwrap_or(u64::MAX));
            if size > self.size {
                return Err(UpdateError::Damaged);
            }
            hash.update(bytes);
            for check in &mut checks {
                check.update(bytes);
            }
        }
        if size != self.size || hex(&hash.finalize()) != self.sha256 {
            return Err(UpdateError::Damaged);
        }
        if checks.iter_mut().any(|check| check.finalize().is_ok()) {
            Ok(())
        } else {
            Err(UpdateError::NotSigned)
        }
    }
}

pub(super) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}
