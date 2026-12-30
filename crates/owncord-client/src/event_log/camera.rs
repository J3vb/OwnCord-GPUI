//! How this client's camera is sent, in numbers and fixed words. The names
//! are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/lib/voice/cameraStallWatchdog.ts`.

use owncord_voice_api::{CameraFacts, CameraFlow, HeldBack};
use serde::Serialize;

use super::Event;

/// The track an event is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Track {
    /// The user's camera.
    Camera,
}

/// What makes the pictures ready to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Encoder {
    /// VP8 or VP9 in software.
    Libvpx,
    /// AV1 in software.
    Libaom,
    /// H.264 in software.
    Openh264,
    /// An NVIDIA graphics card.
    Nvidia,
    /// A graphics card on Linux.
    Vaapi,
    /// What Windows offers.
    MediaFoundation,
    /// Another one.
    Other,
}

impl Encoder {
    /// The encoder libwebrtc calls `name`. One for several sizes has the
    /// name of the real one in brackets.
    fn of(name: &str) -> Self {
        let name = name.to_ascii_lowercase();
        let known = [
            ("libvpx", Self::Libvpx),
            ("libaom", Self::Libaom),
            ("openh264", Self::Openh264),
            ("nvidia", Self::Nvidia),
            ("vaapi", Self::Vaapi),
            ("mediafoundation", Self::MediaFoundation),
        ];
        (known.iter())
            .find(|(part, _)| name.contains(part))
            .map_or(Self::Other, |(_, encoder)| *encoder)
    }
}

/// What the encoder says holds it back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Limitation {
    /// Nothing.
    None,
    /// The computer.
    Cpu,
    /// The connection.
    Bandwidth,
    /// Something else.
    Other,
}

/// How the camera is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CameraNow {
    frames_sent: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    encoder: Option<Encoder>,
    hardware_encoder: bool,
    quality_limitation: Limitation,
    width: u32,
    height: u32,
    fps: u32,
    active_layers: u32,
}

impl CameraNow {
    fn of(facts: &CameraFacts) -> Self {
        Self {
            frames_sent: facts.frames_sent,
            encoder: facts.encoder.as_deref().map(Encoder::of),
            hardware_encoder: facts.hardware,
            quality_limitation: match facts.held_back {
                HeldBack::No => Limitation::None,
                HeldBack::Computer => Limitation::Cpu,
                HeldBack::Upload => Limitation::Bandwidth,
                HeldBack::Other => Limitation::Other,
            },
            width: facts.size.width,
            height: facts.size.height,
            fps: facts.fps,
            active_layers: facts.copies,
        }
    }
}

impl Event {
    /// What the engine says of the camera's pictures as an event.
    #[must_use]
    pub fn camera(flow: &CameraFlow) -> Option<Self> {
        Some(match flow {
            CameraFlow::Stalled(facts) => Self::CameraStalled(CameraNow::of(facts)),
            CameraFlow::Resumed { facts, gap } => Self::CameraResumed {
                now: CameraNow::of(facts),
                gap_ms: u64::try_from(gap.as_millis()).unwrap_or(u64::MAX),
            },
            CameraFlow::Copies(active_layers) => Self::CameraLayers {
                source: Track::Camera,
                active_layers: *active_layers,
            },
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use owncord_voice_api::PictureSize;

    use super::super::EventLog;
    use super::*;

    #[test]
    fn a_camera_that_stops_leaves_a_line_and_one_that_goes_on_the_gap() {
        let facts = CameraFacts {
            frames_sent: 70,
            encoder: Some("SimulcastEncoderAdapter (libvpx, libvpx)".into()),
            hardware: false,
            held_back: HeldBack::Computer,
            size: PictureSize {
                width: 1280,
                height: 720,
            },
            fps: 0,
            copies: 2,
        };
        let gap = Duration::from_millis(6_000);
        let log = EventLog::new(None);
        log.set_on(true);
        for flow in [
            CameraFlow::Stalled(facts.clone()),
            CameraFlow::Resumed { facts, gap },
            CameraFlow::Copies(0),
        ] {
            log.record(Event::camera(&flow).unwrap());
        }
        let lines = log.lines();
        let after_the_time = |line: &String| line.split_once(',').unwrap().1.to_owned();
        let how = r#""frames_sent":70,"encoder":"libvpx","hardware_encoder":false,"quality_limitation":"cpu","width":1280,"height":720,"fps":0,"active_layers":2"#;
        assert_eq!(
            lines.iter().map(after_the_time).collect::<Vec<_>>(),
            [
                format!(r#""code":"camera.stalled",{how}}}"#),
                format!(r#""code":"camera.resumed",{how},"gap_ms":6000}}"#),
                r#""code":"track.layers_changed","source":"camera","active_layers":0}"#.to_owned(),
            ]
        );
    }

    #[test]
    fn an_encoder_is_a_fixed_word() {
        for (name, word) in [
            ("NVIDIA H264 Encoder", Encoder::Nvidia),
            ("VAAPI H264 Encoder", Encoder::Vaapi),
            ("OpenH264", Encoder::Openh264),
            ("libaom", Encoder::Libaom),
            ("SomethingNew", Encoder::Other),
        ] {
            assert_eq!(Encoder::of(name), word);
        }
    }
}
