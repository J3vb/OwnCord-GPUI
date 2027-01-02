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
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4. Concurrency
//! notes: `docs/architecture/session.md`.

#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

pub mod account;
pub mod admin_panel;
pub mod alert_queue;
pub mod calls;
mod channel_error;
pub mod channel_media;
pub mod client;
pub mod clips;
pub mod connection_test;
pub mod consent;
pub mod device_codes;
pub mod diagnostics;
pub mod downloads;
pub mod error;
pub mod event_log;
mod fetched;
mod filter_watch;
pub mod flow;
pub mod forums;
pub mod games;
pub mod gifs;
pub mod graphics;
pub mod images;
pub mod import;
pub mod invites;
pub mod keybinds;
pub mod last_run;
pub mod layout;
pub mod leftovers;
pub mod logs;
pub mod member_actions;
pub mod moderation;
pub mod my_uploads;
mod network;
pub mod notify;
pub mod notify_choices;
pub mod peer_volumes;
pub mod persistence;
pub mod platform;
pub mod players;
pub mod profiles;
pub mod recorder;
mod saved_choices;
mod sealed_secrets;
pub mod server_icons;
pub mod server_list;
pub mod servers;
pub mod settings;
pub mod signin;
pub mod sounds;
pub mod standing;
pub mod streamer;
pub mod support;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
pub mod text_files;
pub mod themes;
pub mod trusted_sites;
pub mod types;
mod unsent;
pub mod updater;
pub mod uploads;
pub mod videos;
pub mod voice;
pub mod voice_identity;
mod voice_trust;
pub mod warm;

pub use account::{Account, AccountApi, AccountError, AccountHooks};
pub use admin_panel::{AdminSection, admin_panel_url};
pub use alert_queue::{ALERT_QUEUE, AlertQueue};
pub use calls::DmCallOutcome;
pub use channel_error::ChannelError;
pub use client::{
    AccountData, Client, ClientHandle, ClientTimings, ConnectParams, MessageReply, MicTest,
    MicWatch, PinsReply, ReactionUsersReply, TeardownKind, TeardownReport, ThreadsReceiver,
    VOICE_SIGNAL_QUEUE,
};
pub use consent::Consent;
pub use error::{
    ClientError, DmError, PrivacyError, ProfileEditError, ProfileFieldErrors, SignInError,
};
pub use fetched::Fetched;
pub use flow::{
    Connected, FlowError, RefusalText, Registrations, Retry, SavedPassword, ServerHealth,
    SignInFlow, SignInForm, SignInNote, SignInSteps, SignIns, Step, StepFailure, StepFuture,
    StepResult, Target, connect_then_remember, profile_key,
};
pub use layout::{LayoutFile, LayoutSink};
pub use leftovers::{Leftover, Parts};
pub use notify_choices::NotifyChoices;
pub use owncord_core::{DmPrivacy, MAX_NOTE_CHARS, OutboxError, ProfileChanges, SendTicket};
pub use owncord_persist::AppPaths;
/// The profile field checks (display name, about, banner colour).
pub use owncord_text::{link, profile_input, username_input};
pub use peer_volumes::{PeerSound, PeerVolumeStore, ServerVolumes};
pub use persistence::{PersistRoot, Persistence};
pub use profiles::{
    ExternalChoice, ProfileError, ProfileImport, ProfileSink, ProfileStore, SavedServer,
};
pub use servers::{ServerMap, register_voice_signalling};
pub use settings::{
    GroupValues, SettingError, SettingGroup, SettingValue, SettingsSink, SettingsStore,
};
pub use signin::{
    KeptSession, RegisterStep, Registration, SignInApi, SignInStep, SignOutApi, SignedIn,
    TotpChallenge, check_kept_session, recover, register, sign_in,
};
pub use trusted_sites::TrustedSites;
pub use unsent::{SavedDraft, UnsentTrouble};
pub use voice::{
    CallMedia, CallStatus, JOIN_ANSWER_WAIT, LOST_SETTLE, OwnershipMap, REFRESH_EVERY, REFRESH_GAP,
    REJOIN_WITHIN, VoiceCounters, VoiceNotice, VoiceOrchestrator,
};
pub use voice_identity::{
    IdentityError, LoadedIdentity, PeerPinImport, PeerPinStore, PinCounters, PinImportRefused,
    load_identity,
};
pub use voice_trust::{KeyChange, TrustedKey};
pub use warm::{WarmFile, WarmFiles};
