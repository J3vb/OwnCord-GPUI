//! `owncord-client` (L3).
//!
//! Owns: The `Client` facade: session registry keyed by `SessionId`, profile
//! store, sign-in flows, secrets (through platform), the authoritative
//! `SettingsStore`, consent and streamer-mode gates, voice orchestration and
//! call ownership, `ImageStore`, notification policy, update checker; exposes
//! `ClientHandle` commands and `ClientEvents`.
//!
//! Never: No GPUI and no LiveKit: it only knows `dyn VoiceEngine`.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4. Concurrency
//! notes: `docs/architecture-notes/session.md`.

pub mod alert_queue;
pub mod client;
pub mod clips;
pub mod downloads;
pub mod error;
pub mod flow;
pub mod images;
pub mod import;
pub mod notify;
pub mod peer_volumes;
pub mod persistence;
pub mod platform;
pub mod profiles;
pub mod server_icons;
pub mod servers;
pub mod settings;
pub mod signin;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod types;
mod unsent;
pub mod voice;
pub mod voice_identity;
pub mod warm;

pub use alert_queue::{ALERT_QUEUE, AlertQueue};
pub use client::{
    AccountData, Client, ClientHandle, ClientTimings, ConnectParams, PinsReply, ReactionUsersReply,
    TeardownKind, TeardownReport, ThreadsReceiver, VOICE_SIGNAL_QUEUE,
};
pub use error::{
    ClientError, DmError, PrivacyError, ProfileEditError, ProfileFieldErrors, SignInError,
};
pub use flow::{
    Connected, FlowError, RefusalText, Retry, SavedPassword, ServerHealth, SignInFlow, Target,
    connect_then_remember, profile_key,
};
pub use owncord_core::{DmPrivacy, ProfileChanges};
pub use owncord_persist::AppPaths;
/// The profile field checks (display name, about, banner colour).
pub use owncord_text::profile_input;
/// The check of a new account's name.
pub use owncord_text::username_input;
pub use peer_volumes::{PeerVolumeSink, PeerVolumeStore, ServerVolumes};
pub use persistence::{PersistRoot, Persistence};
pub use profiles::{
    ExternalChoice, ProfileError, ProfileImport, ProfileSink, ProfileStore, SavedServer,
};
pub use servers::{ServerMap, register_voice_signalling};
pub use settings::{
    GroupValues, NetworkSettings, SettingError, SettingGroup, SettingValue, SettingsSink,
    SettingsStore,
};
pub use signin::{
    KeptSession, RegisterStep, Registration, SignInApi, SignInStep, SignOutApi, SignedIn,
    TotpChallenge, check_kept_session, recover, register, sign_in,
};
pub use unsent::SavedDraft;
pub use voice::{
    CallMedia, CallStatus, JOIN_ANSWER_WAIT, LOST_SETTLE, OwnershipMap, REFRESH_EVERY, REFRESH_GAP,
    VoiceCounters, VoiceNotice, VoiceOrchestrator,
};
pub use voice_identity::{
    IdentityError, LoadedIdentity, PeerPinImport, PeerPinStore, PinCounters, PinImportRefused,
    load_identity,
};
pub use warm::{WarmFile, WarmFiles};

// Layer edges from docs/architecture.md section 2.4 not used yet; their
// lanes replace these with real imports. `cargo xtask check-deps` keeps the
// edges inside the table.
