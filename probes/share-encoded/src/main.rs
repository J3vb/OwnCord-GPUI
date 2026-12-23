//! `send <url> <token> <file.h264> <start code bytes> <seconds> [still from] [still seconds] [heartbeat]`
//! `watch <url> <token> <seconds>`
//!
//! `send` loops an Annex B file (access unit delimiters, closed groups of
//! pictures) at 60 pictures a second as a pre-encoded screen share. A keyframe
//! asked for jumps to the next group's start, as a forced one would. While the
//! screen is still, only `heartbeat` pictures a second are sent (0: none).

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use livekit::e2ee::key_provider::{KeyProvider, KeyProviderOptions};
use livekit::e2ee::{E2eeOptions, EncryptionType};
use livekit::options::{TrackPublishOptions, VideoCodec, VideoEncoderBackend, VideoEncoding};
use livekit::prelude::*;
use livekit::webrtc::video_frame::{EncodedFrameType, EncodedVideoCodec, EncodedVideoFrame};
use livekit::webrtc::video_source::{native::NativeVideoSource, RtcVideoSource, VideoResolution};
use livekit::webrtc::video_stream::native::NativeVideoStream;
use serde_json::json;

const KEY: &str = "cHJvYmUta2V5LXByb2JlLWtleS1wcm9iZS1rZXktMDE=";
const FPS: u32 = 60;

fn emit(value: serde_json::Value) {
    println!("{value}");
}

/// The NAL units of an Annex B stream, without their start codes.
fn nals(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i..i + 3] == [0, 0, 1] {
            starts.push(i);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    for (n, start) in starts.iter().enumerate() {
        let mut end = starts.get(n + 1).copied().unwrap_or(data.len());
        while end > start + 3 && data[end - 1] == 0 {
            end -= 1;
        }
        out.push(&data[start + 3..end]);
    }
    out
}

struct Unit {
    bytes: Vec<u8>,
    key: bool,
}

/// One unit per picture; parameter sets always get the long start code. A
/// picture begins with a delimiter, with headers, or with a slice at its first
/// block (the first bit after the header says so).
fn units(data: &[u8], slice_code: usize) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::new();
    let mut whole = true;
    for nal in nals(data) {
        let kind = nal[0] & 0x1f;
        let slice = matches!(kind, 1..=5);
        let begins = matches!(kind, 7..=9) || (slice && nal.get(1).is_some_and(|b| b & 0x80 != 0));
        if whole && begins {
            units.push(Unit {
                bytes: Vec::new(),
                key: false,
            });
            whole = false;
        }
        whole |= slice;
        if matches!(kind, 6 | 9) {
            continue;
        }
        let unit = units.last_mut().expect("the file starts with a picture");
        unit.key |= kind == 5;
        let long = slice_code == 4 || matches!(kind, 7 | 8);
        unit.bytes
            .extend_from_slice(if long { &[0, 0, 0, 1] } else { &[0, 0, 1] });
        unit.bytes.extend_from_slice(nal);
    }
    units
}

async fn connect(
    url: &str,
    token: &str,
) -> anyhow::Result<(Room, tokio::sync::mpsc::UnboundedReceiver<RoomEvent>)> {
    let options = KeyProviderOptions {
        ratchet_window_size: 0,
        failure_tolerance: -1,
        ..Default::default()
    };
    let keys = KeyProvider::with_shared_key(options, KEY.as_bytes().to_vec());
    let mut options = RoomOptions::default();
    options.single_peer_connection = false;
    options.dynacast = true;
    #[allow(deprecated)]
    {
        options.e2ee = Some(E2eeOptions {
            encryption_type: EncryptionType::Gcm,
            key_provider: keys,
        });
    }
    let (room, events) = Room::connect(url, token, options).await?;
    room.e2ee_manager().set_enabled(true);
    Ok((room, events))
}

async fn send(args: &[String]) -> anyhow::Result<()> {
    let units = units(&std::fs::read(&args[2])?, args[3].parse()?);
    let seconds: u64 = args[4].parse()?;
    let still_from: u64 = args.get(5).map_or(Ok(u64::MAX), |a| a.parse())?;
    let still_for: u64 = args.get(6).map_or(Ok(0), |a| a.parse())?;
    let heartbeat: u32 = args.get(7).map_or(Ok(0), |a| a.parse())?;
    let (room, _events) = connect(&args[0], &args[1]).await?;
    let size = VideoResolution {
        width: 1920,
        height: 1080,
    };
    let source = NativeVideoSource::new_encoded(size.clone());
    let track =
        LocalVideoTrack::create_video_track("screen", RtcVideoSource::Native(source.clone()));
    let publication = room
        .local_participant()
        .publish_track(
            LocalTrack::Video(track.clone()),
            TrackPublishOptions {
                source: TrackSource::Screenshare,
                video_codec: VideoCodec::H264,
                video_encoder: VideoEncoderBackend::PreEncoded,
                simulcast: false,
                video_encoding: Some(VideoEncoding {
                    max_bitrate: 9_000_000,
                    max_framerate: f64::from(FPS),
                }),
                ..Default::default()
            },
        )
        .await?;
    emit(
        json!({"event": "published", "encryption": format!("{:?}", publication.encryption_type()), "units": units.len()}),
    );

    let start = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_secs(1) / FPS);
    let (mut at, mut sent, mut last_rate, mut ticks) = (0, 0u64, 0u64, 0u32);
    let mut active = None;
    while start.elapsed() < Duration::from_secs(seconds) {
        tick.tick().await;
        ticks = ticks.wrapping_add(1);
        let t = start.elapsed().as_secs_f64();
        let now_active = track.publishing_layers().first().map(|l| l.active);
        if now_active != active {
            active = now_active;
            emit(json!({"event": "watched_by_anyone", "t": t, "active": active}));
        }
        if let Some(rate) = source.take_rate_control_request() {
            if rate.target_bitrate_bps.abs_diff(last_rate) > last_rate / 5 {
                last_rate = rate.target_bitrate_bps;
                emit(json!({"event": "rate", "t": t, "bps": last_rate, "fps": rate.framerate_fps}));
            }
        }
        if source.take_keyframe_request() {
            emit(json!({"event": "keyframe_asked", "t": t}));
            while !units[at].key {
                at = (at + 1) % units.len();
            }
        }
        if (still_from..still_from.saturating_add(still_for)).contains(&(t as u64))
            && (heartbeat == 0 || !ticks.is_multiple_of(FPS / heartbeat))
        {
            continue;
        }
        let unit = &units[at];
        at = (at + 1) % units.len();
        source.capture_encoded_frame(&EncodedVideoFrame {
            codec: EncodedVideoCodec::H264,
            payload: &unit.bytes,
            timestamp_us: SystemTime::now().duration_since(UNIX_EPOCH)?.as_micros() as i64,
            frame_type: if unit.key {
                EncodedFrameType::Key
            } else {
                EncodedFrameType::Delta
            },
            resolution: size.clone(),
            frame_metadata: None,
        });
        sent += 1;
    }
    emit(json!({"event": "sent", "pictures": sent}));
    room.close().await?;
    Ok(())
}

async fn watch(args: &[String]) -> anyhow::Result<()> {
    let end = tokio::time::Instant::now() + Duration::from_secs(args[2].parse()?);
    let start = Instant::now();
    let (_room, mut events) = connect(&args[0], &args[1]).await?;
    let mut pictures = 0u64;
    let mut first = None;
    let mut size = (0, 0);
    let mut stream: Option<NativeVideoStream> = None;
    loop {
        tokio::select! {
            () = tokio::time::sleep_until(end) => break,
            Some(event) = events.recv() => {
                if let RoomEvent::TrackSubscribed { track: RemoteTrack::Video(track), .. } = event {
                    stream = Some(NativeVideoStream::new(track.rtc_track()));
                }
            }
            Some(frame) = async { stream.as_mut()?.next().await }, if stream.is_some() => {
                first.get_or_insert_with(|| start.elapsed().as_secs_f64());
                size = (frame.buffer.width(), frame.buffer.height());
                pictures += 1;
            }
        }
    }
    emit(
        json!({"event": "watched", "by": "rust sdk", "pictures": pictures, "first_at_s": first, "size": size}),
    );
    Ok(())
}

#[expect(clippy::disallowed_methods, reason = "a probe: the runtime's own main")]
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("send") if args.len() >= 6 => send(&args[1..]).await,
        Some("watch") if args.len() == 4 => watch(&args[1..]).await,
        _ => anyhow::bail!("see the top of src/main.rs"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_told_apart_with_and_without_delimiters() {
        // Headers, a keyframe of two slices, two pictures; then the same from
        // an encoder that writes delimiters.
        let bare: [&[u8]; 6] = [
            &[0x67, 1],
            &[0x68, 1],
            &[0x65, 0x88],
            &[0x65, 0x08],
            &[0x41, 0x9a],
            &[0x41, 0x9b],
        ];
        let stream = |nals: &[&[u8]]| -> Vec<u8> {
            nals.iter()
                .flat_map(|n| [&[0, 0, 0, 1], *n].concat())
                .collect()
        };
        let without = units(&stream(&bare), 4);
        let mut delimited = bare.to_vec();
        for at in [5, 4, 0] {
            delimited.insert(at, &[9, 0xf0]);
        }
        let with = units(&stream(&delimited), 4);
        for units in [&without, &with] {
            let keys: Vec<_> = units.iter().map(|u| u.key).collect();
            assert_eq!(keys, [true, false, false]);
        }
        assert_eq!(without[0].bytes, stream(&bare[..4]));
        assert_eq!(without[0].bytes, with[0].bytes);
    }
}
