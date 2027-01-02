//! `owncord-transport` (L1).
//!
//! Owns: `ServerAddr`; the rustls `CryptoProvider` install; the TOFU
//! `PinVerifier` and in-memory pin map; `PendingCert`; the connection factory
//! (`Transport`): REST client with byte caps and the split WS reader/writer;
//! the calls of a session and the reading of their replies ([`RestCalls`]);
//! the process-global LiveKit signalling clients (section 9.3); the
//! external-content [`Broker`] (EXT-2..EXT-4, D-159); media fetches and
//! downloads (D-152, D-155), uploads (D-213) and the update feed (D-362).
//!
//! Never: Domain logic, UI, disk writes (pin persistence goes through an
//! injected [`PinSink`]).
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4. Requirements:
//! TLS-1..13 and NET-1..7 (section 7).

#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

mod addr;
mod broker;
mod calls;
mod error;
mod kept;
mod livekit;
mod media;
mod pins;
mod provider;
#[cfg(feature = "test-support")]
pub mod test_support;
mod tls;
mod transport;
mod updates;
mod upload;
mod web_pki;
mod ws;

pub use addr::{AddrError, AddrPolicy, ServerAddr, ServerKey, typed_address};
#[cfg(fuzzing)]
pub use broker::fuzz_page;
pub use broker::{
    Broker, ExternalPreview, Failure, ImageHandle, ImageRef, ListedRow, parse_server_list,
};
pub use calls::{RestCalls, read_optional, read_reply};
pub use error::{Phase, Refusal, SignInError, TransportError, Unreached};
pub use livekit::{
    LIVEKIT_MAX_HTTP_BODY_BYTES, LIVEKIT_MAX_WS_MESSAGE_BYTES, LiveKitClients,
    livekit_clients_ready, register_livekit_clients,
};
pub use media::{MediaDownload, MediaKind, MediaPart, MediaReply};
pub use pins::{
    PendingCert, PinError, PinImport, PinRejected, PinSink, PinSnapshot, PinStore, fingerprint_hex,
};
pub use provider::{crypto_provider, install_crypto_provider};
pub use transport::{DEFAULT_MAX_BODY_BYTES, Transport, TransportOptions};
pub use updates::{UpdateDownload, UpdateFetchError, UpdateFetcher};
pub use upload::{PicturePlace, UploadBody, UploadError, VoiceNote, upload_name};
pub use ws::{WS_CLOSE_TIMEOUT, WS_SEND_TIMEOUT, WsEvent, WsReader, WsWriter};
