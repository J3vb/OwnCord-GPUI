//! Two rooms on a real `livekit-server` (`OWNCORD_LIVEKIT_BIN`), for what
//! only the SDK and a media server can show together. Ignored in a plain
//! `cargo test`; `.github/workflows/interop.yml` runs them:
//!
//! `cargo test -p owncord-voice real_server -- --ignored`

use std::collections::{HashMap, HashSet};
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};

use futures_util::StreamExt as _;
use livekit::SimulateScenario;
use livekit::webrtc::prelude::{I420Buffer, VideoFrame, VideoRotation};
use owncord_proto::UserId;
use owncord_transport::{AddrPolicy, LiveKitClients, PinStore, TransportOptions};
use owncord_voice_api::{
    PictureSize, ShareMode, SharedSound, SoundSource, VideoFormat, VideoKind, VideoSource,
    VoiceToken,
};
use secrecy::SecretString;
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};
use zeroize::Zeroizing;

use super::*;
use crate::audio::Sound;
use crate::room::{Copies, LocalVideo, Maker, MediaRoom as _, SlotKey, VideoSignal, VideoSpec};

const LIVEKIT_BIN: &str = "OWNCORD_LIVEKIT_BIN";
const KEYS: &str = "testkey: real-server-test-secret-0123456789abcdef";

/// The longest any one step may take.
const WAIT: Duration = Duration::from_secs(30);

/// A `livekit-server` of this test only.
struct MediaServer {
    child: Child,
    port: u16,
    config: String,
}

impl Drop for MediaServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> u16 {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    socket.local_addr().unwrap().port()
}

fn livekit_bin() -> String {
    std::env::var(LIVEKIT_BIN).unwrap_or_else(|_| panic!("{LIVEKIT_BIN}: the livekit-server"))
}

impl MediaServer {
    fn start() -> Self {
        let (port, tcp, udp) = (free_port(), free_port(), free_port());
        let config = format!(
            "port: {port}\nbind_addresses: [\"127.0.0.1\"]\n\
             rtc: {{tcp_port: {tcp}, udp_port: {udp}, use_external_ip: false, \
             node_ip: 127.0.0.1, enable_loopback_candidate: true}}\n\
             keys: {{{KEYS}}}\n"
        );
        let child = Command::new(livekit_bin())
            .args(["--config-body", &config])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        Self {
            child,
            port,
            config,
        }
    }

    /// A join token of the server's own making.
    fn token(&self, user: u32) -> SecretString {
        let made = Command::new(livekit_bin())
            .args(["--config-body", &self.config, "create-join-token"])
            .args(["--room", "call", "--identity", &format!("user-{user}")])
            .output()
            .unwrap();
        let text = String::from_utf8(made.stdout).unwrap();
        let token = text.split_whitespace().last().unwrap();
        SecretString::from(token.to_owned())
    }

    /// Joins as `user` with the key every user of the call has, as soon as
    /// the server listens.
    async fn join(&self, user: u32) -> (LiveKitRoom, mpsc::Receiver<RoomSignal>) {
        let request = || RoomRequest {
            url: ::url::Url::parse(&format!("ws://127.0.0.1:{}", self.port)).unwrap(),
            token: VoiceToken(self.token(user)),
            keys: vec![SlotKey {
                slot: KeySlot::Zero,
                material: Zeroizing::new(vec![7; 32]),
            }],
            send: KeySlot::Zero,
            rejoin: false,
        };
        let joined = timeout(WAIT, async {
            loop {
                match open(request()).await {
                    Ok((room, signals, _)) => break (room, signals),
                    Err(_) => sleep(Duration::from_millis(50)).await,
                }
            }
        });
        joined.await.expect("the server lets nobody join")
    }
}

const CAMERA: PictureSize = PictureSize {
    width: 640,
    height: 360,
};

/// Publishes a microphone, a camera and music, and feeds them until dropped.
async fn send_everything(room: &LiveKitRoom) -> JoinSet<()> {
    let mic = room.publish_microphone(None).await.unwrap();
    let spec = VideoSpec {
        screen: None,
        format: VideoFormat::Vp8,
        maker: Maker::Software,
        size: CAMERA,
        fps: 15,
        bitrate: 600_000,
        copies: Copies::Off,
    };
    let camera = room.publish_video(spec).await.unwrap();
    let music = room.publish_sound(SharedSound::Music).await.unwrap();
    let mut feeding = JoinSet::new();
    feeding.spawn(async move {
        let mut every = tokio::time::interval(Duration::from_millis(10));
        // A square wave: loud, whatever Opus does to it.
        let wave = |i: usize| {
            if (i / 50).is_multiple_of(2) {
                8_000
            } else {
                -8_000
            }
        };
        loop {
            every.tick().await;
            mic.sink().capture(&std::array::from_fn(wave));
            music.sink().sound(&std::array::from_fn(|i| wave(i / 2)));
        }
    });
    feeding.spawn(async move {
        let mut every = tokio::time::interval(Duration::from_millis(66));
        loop {
            every.tick().await;
            let mut picture = I420Buffer::new(CAMERA.width, CAMERA.height);
            let (y, u, v) = picture.data_mut();
            y.fill(200);
            u.fill(100);
            v.fill(100);
            let frame = VideoFrame::new(VideoRotation::VideoRotation0, picture);
            camera.sink().picture(&frame);
        }
    });
    feeding
}

/// What arrived and was decrypted.
#[derive(Debug, Default, PartialEq, Eq)]
struct Arrives {
    voice: bool,
    music: bool,
    camera: bool,
}

/// Waits for the first loud sound and the first bright picture of every
/// track that starts.
async fn receive(signals: &mut mpsc::Receiver<RoomSignal>) -> Arrives {
    let mut arrives = Arrives::default();
    let all = Arrives {
        voice: true,
        music: true,
        camera: true,
    };
    let _ = timeout(WAIT, async {
        while arrives != all {
            match signals.recv().await.expect("the room is still there") {
                RoomSignal::RemoteAudio(mut track) => {
                    while let Some(pcm) = track.pcm.next().await {
                        if pcm.iter().any(|s| s.unsigned_abs() > 2_000) {
                            break;
                        }
                    }
                    match track.sound {
                        Sound::Voice => arrives.voice = true,
                        Sound::Shared(_) => arrives.music = true,
                    }
                }
                RoomSignal::Video(VideoSignal::Started { mut frames, .. }) => {
                    while let Some(frame) = frames.next().await {
                        if frame.buffer.to_i420().data().0.iter().all(|y| *y > 150) {
                            arrives.camera = true;
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
    })
    .await;
    arrives
}

/// The transport's signalling clients, for a server on this machine.
fn register_clients() {
    let policy = AddrPolicy {
        allow_plain_loopback: true,
    };
    let pins = Arc::new(PinStore::new(None));
    let clients = LiveKitClients::new(pins, TransportOptions::default(), policy);
    owncord_transport::register_livekit_clients(&clients);
}

/// The format that was negotiated for `video`.
async fn format_of(video: &dyn LocalVideo) -> String {
    let format = timeout(WAIT, async {
        loop {
            let counters = video.counters().await;
            if let Some(codec) = counters.and_then(|c| c.codec) {
                break codec.to_string();
            }
            sleep(Duration::from_millis(10)).await;
        }
    });
    format.await.expect("it is negotiated")
}

/// A share publishes its sound and its video at once, which makes the SDK
/// negotiate the one while it adds the other (G-658).
#[tokio::test(flavor = "multi_thread")]
// ast-grep-ignore: ignored-test (`interop.yml` runs it, with a media server)
#[ignore = "needs OWNCORD_LIVEKIT_BIN"]
async fn a_video_published_beside_a_sound_goes_out_in_its_own_format() {
    register_clients();
    let server = MediaServer::start();
    let (room, _signals) = server.join(1).await;
    let _mic = room.publish_microphone(None).await.unwrap();
    let mut formats = Vec::new();
    for _ in 0..15 {
        let spec = VideoSpec {
            screen: Some(ShareMode::Motion),
            format: VideoFormat::H264,
            maker: Maker::Software,
            size: CAMERA,
            fps: 15,
            bitrate: 600_000,
            copies: Copies::Off,
        };
        let sound = room.publish_sound(SharedSound::Stream);
        let (sound, video) = tokio::join!(sound, room.publish_video(spec));
        let (sound, video) = (sound.unwrap(), video.unwrap());
        formats.push(format_of(&*video).await);
        tokio::join!(sound.withdraw(), video.withdraw());
    }
    assert!(formats.iter().all(|f| f == "H.264"), "{formats:?}");
    room.close().await;
}

/// A share changes its format in a call (G-658).
#[tokio::test(flavor = "multi_thread")]
// ast-grep-ignore: ignored-test (`interop.yml` runs it, with a media server)
#[ignore = "needs OWNCORD_LIVEKIT_BIN"]
async fn a_video_after_one_in_another_format_goes_out_in_its_own() {
    register_clients();
    let server = MediaServer::start();
    let (room, _signals) = server.join(1).await;
    let mut formats = Vec::new();
    let (h264, vp8) = (VideoFormat::H264, VideoFormat::Vp8);
    for (format, maker, copies) in [
        (h264, Maker::Ready, Copies::Off),
        (vp8, Maker::Software, Copies::On),
        (h264, Maker::Software, Copies::Off),
        (vp8, Maker::Software, Copies::Off),
        (h264, Maker::Ready, Copies::Off),
    ] {
        let spec = VideoSpec {
            screen: Some(ShareMode::Detail),
            format,
            maker,
            size: PictureSize {
                width: 1600,
                height: 900,
            },
            fps: 15,
            bitrate: 3_000_000,
            copies,
        };
        let video = room.publish_video(spec).await.unwrap();
        formats.push(format_of(&*video).await);
        video.withdraw().await;
    }
    assert_eq!(formats, ["H.264", "VP8", "H.264", "VP8", "H.264"]);
    room.close().await;
}

/// The SDK restores a lost connection with a new session when the old one
/// cannot be resumed. The media server knows nothing of what was asked for in
/// the old one.
#[tokio::test(flavor = "multi_thread")]
// ast-grep-ignore: ignored-test (`interop.yml` runs it, with a media server)
#[ignore = "needs OWNCORD_LIVEKIT_BIN"]
async fn everybody_is_heard_and_seen_again_after_a_full_reconnect() {
    register_clients();
    let server = MediaServer::start();

    let (sender, _heard) = server.join(1).await;
    let _feeding = send_everything(&sender).await;
    let (receiver, mut signals) = server.join(2).await;
    let user = UserId::new(1).unwrap();
    let camera = VideoSource {
        user,
        kind: VideoKind::Camera,
    };
    let music = SoundSource {
        user,
        sound: SharedSound::Music,
    };
    let refused = receiver.receive_video(HashMap::from([(camera, Some(CAMERA))]));
    assert!(refused.is_empty());
    receiver.receive_sounds(HashSet::from([music]));
    let everything = Arrives {
        voice: true,
        music: true,
        camera: true,
    };
    assert_eq!(receive(&mut signals).await, everything);

    let room = receiver.room.clone();
    // On its own, and after a resume that the server cuts short.
    for scenario in [
        SimulateScenario::FullReconnect,
        SimulateScenario::DisconnectSignalOnResume,
    ] {
        room.simulate_scenario(scenario).await.unwrap();
        let begun = timeout(WAIT, async {
            while !matches!(signals.recv().await, Some(RoomSignal::Reconnecting)) {}
        });
        begun.await.expect("the room reconnects");
        assert_eq!(receive(&mut signals).await, everything, "{scenario:?}");
    }
    receiver.close().await;
    sender.close().await;
}
