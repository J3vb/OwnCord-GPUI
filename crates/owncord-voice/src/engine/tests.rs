//! The engine's state handling against a scripted room (no LiveKit server).

mod camera;
mod camera_flow;
mod camera_switch;
mod closing;
mod engine_panic;
mod harness;
mod heard_sounds;
mod joining;
mod microphone;
mod others;
mod playout;
mod queue;
mod rejoining;
mod rights;
mod share_change;
mod share_copy;
mod share_minimised;
mod share_pointer;
mod share_ready;
mod share_screen;
mod share_sound;
mod stream_info;
mod switch_call;
mod unheard;
mod video;

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use livekit::webrtc::prelude::{I420Buffer, VideoFrame};
use owncord_crypto::KeySlot;
use owncord_proto::{ChannelId, RequestId, SessionId, UserId};
use owncord_transport::{AddrPolicy, ServerAddr};
use owncord_voice_api::{
    DeviceKind, DeviceReport, DeviceSelection, DeviceStatus, DisconnectReason, EngineBusy,
    EngineState, JoinAttempt, KeyRole, MicPreview, OutboundSignal, PeerAnnounce, PeerOffer,
    PeerVolume, PictureSize, ShareRights, SharedSound, VOICE_QUEUE_CAPACITY, VideoKind, VideoRules,
    VideoSource, VideoState, VoiceDirective, VoiceEngine, VoiceInboundEvent, VoiceOutput,
    VoiceOutputKind, VoiceOutputReceiver, VoiceOwner, VoiceParticipant, VoiceToken, test_security,
};
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use self::share_screen::FakeScreens;
use self::share_sound::FakeApps;
use super::speakers::SPEAKER_HOLD;
use super::task::{
    MAX_JOIN_TRIES, MAX_PUBLISH_TRIES, REJOIN_FOR, RESTORE_WAIT, STABLE_AFTER, STATS_EVERY,
    rejoin_delay,
};
use super::{Devices, LiveKitEngine, SessionServers};
use crate::app_sound::{Block, SoundSink};
use crate::audio::{AudioEvent, AudioIo, FRAME, FrameSink, NoAudio, PeerFeed, PeerKey, Sound};
use crate::camera::fake::FakeCameras;
use crate::e2ee::{Action, E2eeMachine, Input, KEY_SWITCH_DELAY, ROTATION_INTERVAL, SystemKeys};
use crate::outlets::PictureSink;
use crate::room::{
    BoxFuture, Copies, JoinFailed, Joined, LocalMic, LocalSound, LocalVideo, MediaRoom,
    PublishFailed, ROOM_EVENT_CAPACITY, RemoteAudio, Rights, RoomConnector, RoomCounters,
    RoomRequest, RoomSignal, StreamCounters, VideoSignal, VideoSpec, WantedSounds, WantedVideo,
};
use crate::screen::{Asks, Encoded};
use crate::video::Encoders;

use self::harness::*;
