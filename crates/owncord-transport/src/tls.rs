//! TOFU certificate pinning (TLS-2..5, TLS-11, TLS-13).
//!
//! The verifier decides inside the handshake with the shared
//! `owncord_parse::pins::decide`: a first-use or changed certificate fails
//! the handshake, so no application byte reaches an unconfirmed server. The
//! failure carries a typed [`PinRejected`] holding an opaque [`PendingCert`],
//! which is the only input [`PinStore::confirm`] accepts. Deciding never
//! writes a pin except the public-CA renewal rule (TLS-4); the verifier does
//! no I/O and hands changes to an injected [`PinSink`] (TLS-13). An invite
//! link can answer a first use beforehand ([`PinStore::vouch`]).

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::time::Instant;

use owncord_parse::pins::{
    Observed, TofuOutcome, decide, is_valid_cert_fingerprint, web_pki_record,
};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{Resumption, WebPkiServerVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, OtherError, SignatureScheme};

use crate::addr::ServerKey;
use crate::error::TransportError;
use crate::provider::crypto_provider;
use crate::vouch::Vouches;

/// Most entries per pin map, matching the persisted file's cap.
const MAX_PIN_ENTRIES: usize = 4096;
/// Longest key, as `owncord-persist` loads `pins.json`: a longer one would
/// make the next load of the file fail.
const MAX_PIN_KEY_BYTES: usize = 300;

/// Lowercase colon-hex SHA-256 of a DER certificate (TLS-3).
#[must_use]
pub fn fingerprint_hex(der: &[u8]) -> String {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, der);
    let mut out = String::with_capacity(95);
    for (i, byte) in digest.as_ref().iter().enumerate() {
        if i > 0 {
            out.push(':');
        }
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// The pin maps, as persisted in `pins.json` by `owncord-persist`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PinSnapshot {
    /// Server key to pinned leaf fingerprint.
    pub certs: BTreeMap<String, String>,
    /// Server key to the pinned leaf last seen publicly valid.
    pub web_pki: BTreeMap<String, String>,
}

/// Receives the pin maps after every change, to queue a disk write. Called
/// with the store's write lock held, so snapshots arrive in order; it must
/// not block or call back into the store (TLS-13).
pub trait PinSink: Send + Sync + 'static {
    /// The maps changed; `snapshot` is the new full state.
    fn pins_changed(&self, snapshot: &PinSnapshot);
}

/// Why a pin operation was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PinError {
    /// A loaded entry is not a valid key and SHA-256 fingerprint.
    #[error("the pin file holds an invalid entry")]
    InvalidEntry,
    /// The pin for this server changed after the certificate was observed;
    /// connect again and confirm the new observation.
    #[error("the certificate prompt is out of date")]
    Stale,
    /// The store is full.
    #[error("too many pinned servers")]
    Full,
}

/// A certificate the user has to confirm (TLS-5). Opaque: only a failed
/// handshake creates one (and `test_support::pending_cert` in tests), and
/// [`PinStore::confirm`] is the only way to pin.
#[derive(Clone, PartialEq, Eq)]
pub struct PendingCert {
    key: ServerKey,
    fingerprint: String,
    previous: Option<String>,
}

impl PendingCert {
    #[cfg(feature = "test-support")]
    pub(crate) fn for_test_support(
        key: ServerKey,
        fingerprint: &str,
        previous: Option<&str>,
    ) -> Self {
        Self {
            key,
            fingerprint: fingerprint.to_owned(),
            previous: previous.map(str::to_owned),
        }
    }

    /// The server the certificate belongs to.
    #[must_use]
    pub fn server_key(&self) -> &ServerKey {
        &self.key
    }

    /// The observed leaf fingerprint, colon-hex.
    #[must_use]
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The pin it would replace; `None` on first use.
    #[must_use]
    pub fn previous(&self) -> Option<&str> {
        self.previous.as_deref()
    }

    /// Whether this replaces an existing pin (warning styling, TLS-5).
    #[must_use]
    pub fn is_change(&self) -> bool {
        self.previous.is_some()
    }
}

impl fmt::Debug for PendingCert {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingCert")
            .field("key", &self.key)
            .field("fingerprint", &self.fingerprint)
            .field("previous", &self.previous)
            .finish()
    }
}

/// The handshake error a [`PinVerifier`] raises for an unconfirmed
/// certificate; found again by walking the error chain.
#[derive(Debug, Clone, thiserror::Error)]
#[error("the server certificate needs confirmation")]
pub struct PinRejected(pub PendingCert);

/// What [`PinStore::import`] did, in entries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PinImport {
    /// Pins added.
    pub added: usize,
    /// Servers already pinned here: their pin stayed.
    pub kept: usize,
    /// Malformed entries, or no room left.
    pub skipped: usize,
}

/// In-memory pins: read by the verifier without I/O, persisted through the
/// sink.
pub struct PinStore {
    pins: RwLock<PinSnapshot>,
    sink: Option<Arc<dyn PinSink>>,
    /// Taken before `pins`, never after it.
    vouches: Mutex<Vouches>,
}

impl fmt::Debug for PinStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinStore")
            .field("has_sink", &self.sink.is_some())
            .finish_non_exhaustive()
    }
}

impl PinStore {
    /// An empty store.
    #[must_use]
    pub fn new(sink: Option<Arc<dyn PinSink>>) -> Self {
        Self {
            pins: RwLock::new(PinSnapshot::default()),
            sink,
            vouches: Mutex::default(),
        }
    }

    /// A store holding `snapshot` (loaded from disk). Every entry must be a
    /// non-empty key and a valid SHA-256 fingerprint.
    ///
    /// # Errors
    ///
    /// [`PinError::InvalidEntry`] or [`PinError::Full`]; a bad file is an
    /// error for the user, never an empty store (TLS-12).
    pub fn from_snapshot(
        snapshot: PinSnapshot,
        sink: Option<Arc<dyn PinSink>>,
    ) -> Result<Self, PinError> {
        for map in [&snapshot.certs, &snapshot.web_pki] {
            if map.len() > MAX_PIN_ENTRIES {
                return Err(PinError::Full);
            }
            let valid = map
                .iter()
                .all(|(k, v)| !k.is_empty() && is_valid_cert_fingerprint(v));
            if !valid {
                return Err(PinError::InvalidEntry);
            }
        }
        Ok(Self {
            pins: RwLock::new(snapshot),
            sink,
            vouches: Mutex::default(),
        })
    }

    /// A copy of both maps.
    #[must_use]
    pub fn snapshot(&self) -> PinSnapshot {
        self.read().clone()
    }

    /// The pinned fingerprint for `key`.
    #[must_use]
    pub fn pin(&self, key: &ServerKey) -> Option<String> {
        self.read().certs.get(key.as_str()).cloned()
    }

    /// Pins the certificate the user confirmed (TLS-4, TLS-5). Refused when
    /// the stored pin changed since the certificate was observed.
    ///
    /// # Errors
    ///
    /// [`PinError::Stale`], [`PinError::InvalidEntry`] or [`PinError::Full`].
    pub fn confirm(&self, pending: &PendingCert) -> Result<(), PinError> {
        let mut vouches = self.vouches.lock().unwrap_or_else(PoisonError::into_inner);
        self.write_pin(pending)?;
        // The user's own answer goes over what a link said.
        vouches.remove(pending.key.as_str());
        Ok(())
    }

    fn write_pin(&self, pending: &PendingCert) -> Result<(), PinError> {
        // A first-use prompt cloned and kept past a `forget` still matches
        // (no pin then, no pin now) and may be confirmed. That is accepted:
        // only the user's explicit action reaches here, and the fingerprint
        // is one this client observed from that server (TLS-4).
        if !is_valid_cert_fingerprint(&pending.fingerprint) {
            return Err(PinError::InvalidEntry);
        }
        self.update(|pins| {
            let key = pending.key.as_str();
            if pins.certs.get(key).map(String::as_str) != pending.previous.as_deref() {
                return Err(PinError::Stale);
            }
            if !pins.certs.contains_key(key) && pins.certs.len() >= MAX_PIN_ENTRIES {
                return Err(PinError::Full);
            }
            pins.certs
                .insert(key.to_owned(), pending.fingerprint.clone());
            // A user-confirmed change is not a public-CA renewal record.
            pins.web_pki.remove(key);
            Ok(())
        })
    }

    /// An invite link the user opened names `fingerprint` for the server
    /// `key`. A first connection there within half an hour that shows exactly
    /// this certificate pins it without a question, once (TLS-4). A server
    /// that is pinned keeps its pin and its questions.
    pub fn vouch(&self, key: &ServerKey, fingerprint: &str) {
        self.vouch_at(key, fingerprint, Instant::now());
    }

    fn vouch_at(&self, key: &ServerKey, fingerprint: &str, now: Instant) {
        if is_valid_cert_fingerprint(fingerprint) && self.pin(key).is_none() {
            let mut vouches = self.vouches.lock().unwrap_or_else(PoisonError::into_inner);
            vouches.add(key.as_str(), fingerprint, now);
        }
    }

    /// Pins a first-use certificate an invite link vouched for; anything
    /// else stays a question.
    fn settle_first_use(&self, pending: PendingCert, now: Instant) -> Result<(), PendingCert> {
        // Held until the pin is written: of two first handshakes at once the
        // second finds the pin of the first.
        let mut vouches = self.vouches.lock().unwrap_or_else(PoisonError::into_inner);
        if self.pin(&pending.key).as_deref() == Some(&pending.fingerprint) {
            return Ok(());
        }
        let key = pending.key.as_str();
        if !vouches.holds(key, &pending.fingerprint, now) || self.write_pin(&pending).is_err() {
            return Err(pending);
        }
        vouches.remove(key);
        Ok(())
    }

    /// Forgets the pin and renewal record for `key`. Connections built
    /// earlier keep no session tickets (TLS-11), so the next handshake asks
    /// again.
    pub fn forget(&self, key: &ServerKey) {
        let mut vouches = self.vouches.lock().unwrap_or_else(PoisonError::into_inner);
        vouches.remove(key.as_str());
        let _ = self.update(|pins| {
            let a = pins.certs.remove(key.as_str()).is_some();
            let b = pins.web_pki.remove(key.as_str()).is_some();
            if a || b { Ok(()) } else { Err(PinError::Stale) }
        });
    }

    /// Adds pins copied from the current client (section 11.4) for servers
    /// this store has no pin for; a pin already here always stays. A renewal
    /// record comes along only with its own imported pin and only when it
    /// names that same leaf. Entries that are not a key and a valid
    /// fingerprint are skipped, and nothing is added past
    /// the store's cap. One change for the sink, if anything was added.
    pub fn import(&self, found: &PinSnapshot) -> PinImport {
        let mut out = PinImport::default();
        let _ = self.update(|pins| {
            for (key, fp) in &found.certs {
                if key.is_empty() || key.len() > MAX_PIN_KEY_BYTES || !is_valid_cert_fingerprint(fp)
                {
                    out.skipped += 1;
                } else if pins.certs.contains_key(key) {
                    out.kept += 1;
                } else if pins.certs.len() >= MAX_PIN_ENTRIES {
                    out.skipped += 1;
                } else {
                    pins.certs.insert(key.clone(), fp.clone());
                    pins.web_pki.remove(key);
                    if found.web_pki.get(key) == Some(fp) {
                        pins.web_pki.insert(key.clone(), fp.clone());
                    }
                    out.added += 1;
                }
            }
            if out.added == 0 {
                return Err(PinError::Stale);
            }
            Ok(())
        });
        out
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, PinSnapshot> {
        self.pins.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Applies `change`; on success notifies the sink under the lock.
    fn update(
        &self,
        change: impl FnOnce(&mut PinSnapshot) -> Result<(), PinError>,
    ) -> Result<(), PinError> {
        let mut pins = self.pins.write().unwrap_or_else(PoisonError::into_inner);
        change(&mut pins)?;
        if let Some(sink) = &self.sink {
            sink.pins_changed(&pins);
        }
        Ok(())
    }

    /// The verifier's decision step; writes only on renewal and for a first
    /// use an invite link vouched for (TLS-4).
    fn evaluate(&self, key: &ServerKey, observed: &Observed) -> Result<(), PendingCert> {
        self.evaluate_at(key, observed, Instant::now())
    }

    fn evaluate_at(
        &self,
        key: &ServerKey,
        observed: &Observed,
        now: Instant,
    ) -> Result<(), PendingCert> {
        let (verdict, write) = self.decide(key, observed);
        if let Some(write) = write {
            self.apply(&write);
        }
        match verdict {
            Err(pending) if !pending.is_change() => self.settle_first_use(pending, now),
            verdict => verdict,
        }
    }

    /// The decision against the pins as read now, and the write it implies
    /// (renewal or web-PKI record), if any.
    fn decide(
        &self,
        key: &ServerKey,
        observed: &Observed,
    ) -> (Result<(), PendingCert>, Option<RenewalWrite>) {
        let (stored, recorded) = {
            let pins = self.read();
            (
                pins.certs.get(key.as_str()).cloned(),
                pins.web_pki.get(key.as_str()).cloned(),
            )
        };
        let outcome = decide(stored.clone(), recorded.as_deref(), observed);
        let record = web_pki_record(&outcome, observed, recorded.as_deref());
        match outcome {
            TofuOutcome::Trusted | TofuOutcome::Renewed { .. } => {
                let renewed = matches!(outcome, TofuOutcome::Renewed { .. });
                let write = match stored {
                    Some(expected) if renewed || record.is_some() => Some(RenewalWrite {
                        key: key.as_str().to_owned(),
                        expected,
                        new_pin: renewed.then(|| observed.fingerprint.clone()),
                        web_pki: record,
                    }),
                    _ => None,
                };
                (Ok(()), write)
            }
            TofuOutcome::FirstUse => (
                Err(PendingCert {
                    key: key.clone(),
                    fingerprint: observed.fingerprint.clone(),
                    previous: None,
                }),
                None,
            ),
            TofuOutcome::Mismatch { stored } => (
                Err(PendingCert {
                    key: key.clone(),
                    fingerprint: observed.fingerprint.clone(),
                    previous: Some(stored),
                }),
                None,
            ),
        }
    }

    /// Applies a renewal write only while the pin still equals the value
    /// the decision read (compare-and-set), so a confirm or forget that
    /// happened in between wins.
    fn apply(&self, write: &RenewalWrite) {
        let _ = self.update(|pins| {
            if pins.certs.get(&write.key) != Some(&write.expected) {
                return Err(PinError::Stale);
            }
            if let Some(pin) = &write.new_pin {
                pins.certs.insert(write.key.clone(), pin.clone());
            }
            if let Some(fp) = &write.web_pki {
                pins.web_pki.insert(write.key.clone(), fp.clone());
            }
            Ok(())
        });
    }
}

/// A pin write implied by a trusted handshake, checked against `expected`.
#[derive(Debug)]
struct RenewalWrite {
    key: String,
    expected: String,
    new_pin: Option<String>,
    web_pki: Option<String>,
}

/// A first-use prompt for `key`, for tests in other modules.
#[cfg(test)]
pub(crate) fn test_pending(key: &ServerKey) -> PendingCert {
    PendingCert {
        key: key.clone(),
        fingerprint: fingerprint_hex(b"test"),
        previous: None,
    }
}

fn web_pki_verifier() -> Option<Arc<WebPkiServerVerifier>> {
    static VERIFIER: OnceLock<Option<Arc<WebPkiServerVerifier>>> = OnceLock::new();
    VERIFIER
        .get_or_init(|| {
            let mut roots = rustls::RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            WebPkiServerVerifier::builder_with_provider(Arc::new(roots), crypto_provider())
                .build()
                .ok()
        })
        .clone()
}

/// Accepts exactly the pinned certificate for one server (or a public-CA
/// renewal of a publicly valid pin); everything else fails the handshake
/// with [`PinRejected`].
#[derive(Debug)]
pub(crate) struct PinVerifier {
    key: ServerKey,
    store: Arc<PinStore>,
    web_pki: Option<Arc<WebPkiServerVerifier>>,
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // Public validity counts for DNS names only, never IP hosts (TLS-4).
        let web_pki_valid = matches!(server_name, ServerName::DnsName(_))
            && self.web_pki.as_ref().is_some_and(|v| {
                v.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
                    .is_ok()
            });
        let observed = Observed {
            fingerprint: fingerprint_hex(end_entity.as_ref()),
            web_pki_valid,
        };
        match self.store.evaluate(&self.key, &observed) {
            Ok(()) => Ok(ServerCertVerified::assertion()),
            Err(pending) => Err(rustls::Error::InvalidCertificate(CertificateError::Other(
                OtherError(Arc::new(PinRejected(pending))),
            ))),
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &crypto_provider().signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &crypto_provider().signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        crypto_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// A client config that trusts exactly the pin for `key`, with session
/// resumption disabled (TLS-11) and the given ALPN list.
pub(crate) fn pinned_config(
    key: &ServerKey,
    store: &Arc<PinStore>,
    alpn: &[&[u8]],
) -> Result<ClientConfig, TransportError> {
    let verifier = PinVerifier {
        key: key.clone(),
        store: Arc::clone(store),
        web_pki: web_pki_verifier(),
    };
    let mut config = ClientConfig::builder_with_provider(crypto_provider())
        .with_safe_default_protocol_versions()
        .map_err(|_| TransportError::Tls)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    config.resumption = Resumption::disabled();
    config.enable_early_data = false;
    config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    Ok(config)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::addr::{AddrPolicy, ServerAddr};

    fn key(s: &str) -> ServerKey {
        ServerAddr::parse(s, AddrPolicy::default())
            .unwrap()
            .key()
            .clone()
    }

    fn observed(der: &[u8], web_pki_valid: bool) -> Observed {
        Observed {
            fingerprint: fingerprint_hex(der),
            web_pki_valid,
        }
    }

    #[derive(Default)]
    struct Recorder(Mutex<Vec<PinSnapshot>>);
    impl PinSink for Recorder {
        fn pins_changed(&self, snapshot: &PinSnapshot) {
            self.0.lock().unwrap().push(snapshot.clone());
        }
    }

    #[test]
    fn fingerprint_is_lowercase_colon_hex_sha256() {
        let fp = fingerprint_hex(b"abc");
        assert!(is_valid_cert_fingerprint(&fp));
        assert!(fp.starts_with("ba:78:16:bf"));
        assert_eq!(fp, fp.to_ascii_lowercase());
    }

    #[test]
    fn a_vouched_first_use_is_pinned_once_and_only_to_that_certificate() {
        let sink = Arc::new(Recorder::default());
        let store = PinStore::new(Some(sink.clone()));
        let (server, now) = (key("new.example.org"), Instant::now());
        store.vouch_at(&server, &fingerprint_hex(b"right"), now);

        let wrong = store.evaluate_at(&server, &observed(b"wrong", false), now);
        assert!(!wrong.unwrap_err().is_change());
        let other = key("other.example.org");
        assert!(
            store
                .evaluate_at(&other, &observed(b"right", false), now)
                .is_err()
        );
        assert!(sink.0.lock().unwrap().is_empty(), "nothing was pinned");

        store
            .evaluate_at(&server, &observed(b"right", false), now)
            .unwrap();
        assert_eq!(store.pin(&server), Some(fingerprint_hex(b"right")));
        assert_eq!(sink.0.lock().unwrap().len(), 1);

        store.forget(&server);
        let again = store.evaluate_at(&server, &observed(b"right", false), now);
        assert!(again.is_err(), "a vouch is used once");
    }

    #[test]
    fn a_vouch_never_touches_a_pin_and_runs_out() {
        let store = PinStore::new(None);
        let (server, now) = (key("here.example.org"), Instant::now());
        // It arrived before the user answered for another certificate.
        store.vouch_at(&server, &fingerprint_hex(b"link"), now);
        let mine = store.evaluate_at(&server, &observed(b"mine", false), now);
        store.confirm(&mine.unwrap_err()).unwrap();
        let changed = store.evaluate_at(&server, &observed(b"link", false), now);
        assert!(changed.unwrap_err().is_change());
        assert_eq!(store.pin(&server), Some(fingerprint_hex(b"mine")));
        store.forget(&server);
        let again = store.evaluate_at(&server, &observed(b"link", false), now);
        assert!(again.is_err(), "the user's answer ended the vouch");

        let late = key("late.example.org");
        store.vouch_at(&late, &fingerprint_hex(b"link"), now);
        let then = now + crate::vouch::VOUCH_FOR;
        assert!(
            store
                .evaluate_at(&late, &observed(b"link", false), then)
                .is_err()
        );
    }

    #[test]
    fn two_first_handshakes_at_once_share_one_vouch() {
        let store = PinStore::new(None);
        let (server, now) = (key("new.example.org"), Instant::now());
        store.vouch_at(&server, &fingerprint_hex(b"right"), now);
        // Both decided before either wrote.
        let first = store.decide(&server, &observed(b"right", false)).0;
        let second = store.decide(&server, &observed(b"right", false)).0;
        store.settle_first_use(first.unwrap_err(), now).unwrap();
        store.settle_first_use(second.unwrap_err(), now).unwrap();
    }

    #[test]
    fn import_adds_only_missing_pins_and_their_own_renewal_records() {
        let sink = Arc::new(Recorder::default());
        let store = PinStore::new(Some(sink.clone()));
        let here = key("here.example.org");
        let pending = store
            .evaluate(&here, &observed(b"mine", false))
            .unwrap_err();
        store.confirm(&pending).unwrap();
        let writes_before = sink.0.lock().unwrap().len();

        let mut found = PinSnapshot::default();
        found
            .certs
            .insert(here.as_str().into(), fingerprint_hex(b"theirs"));
        found
            .certs
            .insert("new.example.org".into(), fingerprint_hex(b"new"));
        found
            .web_pki
            .insert("new.example.org".into(), fingerprint_hex(b"new"));
        found
            .certs
            .insert("other.example.org".into(), fingerprint_hex(b"other"));
        found
            .web_pki
            .insert("other.example.org".into(), fingerprint_hex(b"older leaf"));
        found
            .web_pki
            .insert(here.as_str().into(), fingerprint_hex(b"theirs"));
        found.certs.insert("bad.example.org".into(), "zz".into());
        found
            .certs
            .insert("k".repeat(301), fingerprint_hex(b"long"));

        let done = store.import(&found);
        assert_eq!(
            done,
            PinImport {
                added: 2,
                kept: 1,
                skipped: 2
            }
        );
        assert_eq!(store.pin(&here), Some(fingerprint_hex(b"mine")));
        let snap = store.snapshot();
        assert_eq!(
            snap.web_pki.get("new.example.org"),
            Some(&fingerprint_hex(b"new"))
        );
        assert!(!snap.web_pki.contains_key("other.example.org"));
        assert!(!snap.web_pki.contains_key(here.as_str()));
        assert!(!snap.certs.contains_key("bad.example.org"));
        let writes = sink.0.lock().unwrap();
        assert_eq!(writes.len(), writes_before + 1, "one write for the batch");
        drop(writes);

        let again = store.import(&found);
        assert_eq!(again.added, 0);
        assert_eq!(sink.0.lock().unwrap().len(), writes_before + 1);

        // A first-use prompt observed before the import is out of date now.
        let new_key = key("late.example.org");
        let pending = store
            .evaluate(&new_key, &observed(b"late", false))
            .unwrap_err();
        let mut late = PinSnapshot::default();
        late.certs
            .insert(new_key.as_str().into(), fingerprint_hex(b"imported"));
        assert_eq!(store.import(&late).added, 1);
        assert_eq!(store.confirm(&pending), Err(PinError::Stale));
        assert_eq!(store.pin(&new_key), Some(fingerprint_hex(b"imported")));
    }

    #[test]
    fn first_use_writes_nothing_until_confirmed() {
        let sink = Arc::new(Recorder::default());
        let store = PinStore::new(Some(sink.clone()));
        let k = key("chat.example.org");
        let pending = store.evaluate(&k, &observed(b"a", false)).unwrap_err();
        assert!(!pending.is_change());
        assert!(store.pin(&k).is_none());
        assert!(sink.0.lock().unwrap().is_empty());

        store.confirm(&pending).unwrap();
        assert_eq!(store.pin(&k).as_deref(), Some(pending.fingerprint()));
        assert_eq!(sink.0.lock().unwrap().len(), 1);
        assert!(store.evaluate(&k, &observed(b"a", false)).is_ok());
    }

    #[test]
    fn mismatch_reports_the_old_pin_and_stale_confirm_is_refused() {
        let store = PinStore::new(None);
        let k = key("chat.example.org");
        let first = store.evaluate(&k, &observed(b"a", false)).unwrap_err();
        let late_first = first.clone();
        store.confirm(&first).unwrap();

        let change = store.evaluate(&k, &observed(b"b", false)).unwrap_err();
        assert_eq!(change.previous(), Some(fingerprint_hex(b"a").as_str()));
        assert!(change.is_change());
        assert_eq!(store.pin(&k), Some(fingerprint_hex(b"a")));

        // A prompt observed before the pin existed is now stale.
        assert_eq!(store.confirm(&late_first), Err(PinError::Stale));
        store.confirm(&change).unwrap();
        assert_eq!(store.pin(&k), Some(fingerprint_hex(b"b")));
    }

    #[test]
    fn public_ca_renewal_repins_without_asking() {
        let sink = Arc::new(Recorder::default());
        let store = PinStore::new(Some(sink.clone()));
        let k = key("chat.example.org");
        let p = store.evaluate(&k, &observed(b"old", true)).unwrap_err();
        store.confirm(&p).unwrap();
        // Seen publicly valid while pinned: the record is written.
        store.evaluate(&k, &observed(b"old", true)).unwrap();
        assert_eq!(
            store.snapshot().web_pki.get(k.as_str()),
            Some(&fingerprint_hex(b"old"))
        );
        // A new publicly valid leaf is a renewal.
        store.evaluate(&k, &observed(b"new", true)).unwrap();
        assert_eq!(store.pin(&k), Some(fingerprint_hex(b"new")));
        // A new leaf that is not publicly valid is a mismatch.
        assert!(store.evaluate(&k, &observed(b"other", false)).is_err());
        assert!(sink.0.lock().unwrap().len() >= 3);
    }

    #[test]
    fn renewal_after_a_concurrent_forget_does_not_restore_the_pin() {
        let store = PinStore::new(None);
        let k = key("chat.example.org");
        let p = store.evaluate(&k, &observed(b"old", true)).unwrap_err();
        store.confirm(&p).unwrap();
        store.evaluate(&k, &observed(b"old", true)).unwrap();
        // Decide a renewal, then the user forgets the server before the
        // write lands.
        let (verdict, write) = store.decide(&k, &observed(b"new", true));
        assert!(verdict.is_ok());
        let write = write.unwrap();
        store.forget(&k);
        store.apply(&write);
        assert!(store.pin(&k).is_none());
        assert!(!store.snapshot().web_pki.contains_key(k.as_str()));
    }

    #[test]
    fn invalid_snapshot_is_an_error_not_an_empty_store() {
        let mut bad = PinSnapshot::default();
        bad.certs.insert("chat.example.org".into(), "zz".into());
        assert_eq!(
            PinStore::from_snapshot(bad, None).unwrap_err(),
            PinError::InvalidEntry
        );
        let mut good = PinSnapshot::default();
        good.certs
            .insert("chat.example.org".into(), fingerprint_hex(b"x"));
        let store = PinStore::from_snapshot(good, None).unwrap();
        assert!(store.pin(&key("chat.example.org")).is_some());
        store.forget(&key("chat.example.org"));
        assert!(store.pin(&key("chat.example.org")).is_none());
    }

    #[test]
    fn pinned_config_disables_resumption() {
        let store = Arc::new(PinStore::new(None));
        let config = pinned_config(&key("chat.example.org"), &store, &[b"h2"]).unwrap();
        assert!(!config.enable_early_data);
        assert_eq!(config.alpn_protocols, vec![b"h2".to_vec()]);
        assert!(format!("{:?}", config.resumption).contains("Disabled"));
    }
}
