//! Cameras over GStreamer. Ported from J3vb/OwnCord
//! `Client/src-tauri/src/native_voice/camera.rs` (AGPL-3.0).
//!
//! `source ! [mode] ! decodebin ! videoconvert ! I420 ! appsink`

use std::sync::mpsc;
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::{AppSink, AppSinkCallbacks};
use gstreamer_video::{VideoColorRange, VideoFormat, VideoFrameExt, VideoFrameRef, VideoInfo};

use super::{CameraDevice, CameraError, CameraFrame, CameraRequest, Chroma, Mode, pick_mode};

fn start() -> Result<(), CameraError> {
    crate::gst::start().map_err(|_| CameraError::Unsupported)
}

/// Whether every format in `caps` is greyscale (V4L2 `GREY`, `Y16`).
fn greyscale_only(caps: &gst::CapsRef) -> bool {
    let grey = |format: &str| format.starts_with("GRAY");
    !caps.is_empty()
        && !caps.is_any()
        && caps.iter().all(|s| {
            s.name() == "video/x-raw"
                && match s.get::<&str>("format") {
                    Ok(format) => grey(format),
                    Err(_) => s.get::<gst::List>("format").is_ok_and(|list| {
                        !list.is_empty() && list.iter().all(|v| v.get::<&str>().is_ok_and(grey))
                    }),
                }
        })
}

/// A stable name for a device: its V4L2 node (`/dev/video0`), else its
/// PipeWire object (under a key that depends on the release), else the name
/// it shows.
fn device_id(device: &gst::Device) -> String {
    device
        .properties()
        .and_then(|props| {
            ["device.path", "pipewire.path", "object.path"]
                .iter()
                .filter_map(|key| props.get::<String>(*key).ok())
                .find(|id| !id.is_empty())
        })
        .unwrap_or_else(|| device.display_name().to_string())
}

/// What the device monitor lists now.
fn listed() -> Result<Vec<gst::Device>, CameraError> {
    start()?;
    let monitor = gst::DeviceMonitor::new();
    monitor
        .add_filter(Some("Video/Source"), None)
        .ok_or(CameraError::Unsupported)?;
    monitor.start().map_err(|_| CameraError::Unsupported)?;
    let devices = monitor.devices().into_iter().collect();
    monitor.stop();
    Ok(devices)
}

pub(super) fn cameras() -> Result<Vec<CameraDevice>, CameraError> {
    let found: Vec<_> = listed()?
        .iter()
        .map(|d| {
            let (id, name) = (device_id(d), d.display_name().to_string());
            CameraDevice {
                name: if name.is_empty() { id.clone() } else { name },
                id,
                infrared: d.caps().is_some_and(|c| greyscale_only(&c)),
                facing: None,
            }
        })
        .collect();
    // An empty list on a system without the plugins says nothing about its
    // cameras.
    if found.is_empty() && !supported() {
        return Err(CameraError::Unsupported);
    }
    Ok(found)
}

/// Whether every part of the pipeline is installed.
fn supported() -> bool {
    let has = |name: &&str| gst::ElementFactory::find(name).is_some();
    ["v4l2src", "pipewiresrc"].iter().any(has)
        && ["decodebin", "videoconvert", "capsfilter", "appsink"]
            .iter()
            .all(has)
}

/// The fixed raw and JPEG modes in a device's caps, one per listed rate.
/// Ranges of sizes (some PipeWire cameras) are left to the source.
fn modes(caps: &gst::CapsRef) -> Vec<(Mode, gst::Fraction)> {
    let mut modes = Vec::new();
    for s in caps.iter() {
        let jpeg = match s.name().as_str() {
            "video/x-raw" => false,
            "image/jpeg" => true,
            _ => continue,
        };
        let side = |name| s.get::<i32>(name).ok().and_then(|v| u32::try_from(v).ok());
        let (Some(width), Some(height)) = (side("width"), side("height")) else {
            continue;
        };
        let Ok(rate) = s.value("framerate") else {
            continue;
        };
        let rates = if let Ok(one) = rate.get::<gst::Fraction>() {
            vec![one]
        } else if let Ok(list) = rate.get::<gst::List>() {
            list.iter().filter_map(|v| v.get().ok()).collect()
        } else if let Ok(range) = rate.get::<gst::FractionRange>() {
            vec![range.max()]
        } else {
            continue;
        };
        for rate in rates {
            let part = |v: i32| u32::try_from(v).unwrap_or(0);
            let millirate = Mode::millirate(part(rate.numer()), part(rate.denom()));
            if width > 0 && height > 0 && millirate > 0 {
                let mode = Mode {
                    width,
                    height,
                    millirate,
                    jpeg,
                };
                modes.push((mode, rate));
            }
        }
    }
    modes
}

/// The caps of the best mode a device lists for `request`.
fn mode_caps(caps: &gst::CapsRef, request: &CameraRequest) -> Option<gst::Caps> {
    let modes = modes(caps);
    let all: Vec<_> = modes.iter().map(|(mode, _)| *mode).collect();
    let best = pick_mode(&all, request)?;
    let (_, rate) = modes.iter().find(|(mode, _)| *mode == best)?;
    let side = |v: u32| i32::try_from(v).ok();
    let media = if best.jpeg {
        "image/jpeg"
    } else {
        "video/x-raw"
    };
    Some(
        gst::Caps::builder(media)
            .field("width", side(best.width)?)
            .field("height", side(best.height)?)
            .field("framerate", *rate)
            .build(),
    )
}

/// The `/dev/video*` node behind a PipeWire camera, when it is a plain V4L2
/// device and not a libcamera one.
fn v4l2_node(props: &gst::StructureRef) -> Option<String> {
    props
        .get::<String>("api.v4l2.path")
        .ok()
        .or_else(|| {
            let path = props.get::<String>("object.path").ok()?;
            path.strip_prefix("v4l2:").map(str::to_owned)
        })
        .filter(|path| path.starts_with("/dev/video"))
}

/// The element that reads `device`. With `direct`, a PipeWire camera that is
/// a V4L2 device is opened at its node: older `pipewiresrc` releases can
/// read a frame after PipeWire reused its buffer, and crash on a change of
/// camera. Others are read with a copy of each frame, which avoids the
/// first.
fn source(device: &gst::Device, direct: bool) -> Option<(gst::Element, bool)> {
    let node = direct
        .then(|| device.properties().and_then(|p| v4l2_node(&p)))
        .flatten()
        .and_then(|node| {
            gst::ElementFactory::make("v4l2src")
                .property("device", node)
                .build()
                .ok()
        });
    if let Some(element) = node {
        return Some((element, true));
    }
    let element = device.create_element(None).ok()?;
    if element.find_property("always-copy").is_some() {
        element.set_property("always-copy", true);
    }
    Some((element, false))
}

/// A running capture. Dropping it releases the device.
struct Pipeline {
    pipeline: gst::Pipeline,
    sink: AppSink,
    /// Woken when a picture is there.
    arrived: mpsc::Receiver<()>,
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

impl Pipeline {
    fn play(source: &gst::Element, mode: Option<&gst::Caps>) -> Result<Self, CameraError> {
        let make = |name: &str| {
            gst::ElementFactory::make(name)
                .build()
                .map_err(|_| CameraError::Unsupported)
        };
        let (decode, convert, filter) = (
            make("decodebin")?,
            make("videoconvert")?,
            make("capsfilter")?,
        );
        let i420 = gst::Caps::builder("video/x-raw")
            .field("format", "I420")
            .build();
        filter.set_property("caps", &i420);
        // Only the newest picture is of use.
        let sink = AppSink::builder()
            .max_buffers(1)
            .drop(true)
            .sync(false)
            .build();
        let (tx, arrived) = mpsc::sync_channel(1);
        sink.set_callbacks(
            AppSinkCallbacks::builder()
                .new_sample(move |_| {
                    let _ = tx.try_send(());
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        let failed = |_| CameraError::Failed;
        let pipeline = gst::Pipeline::new();
        pipeline
            .add_many([source, &decode, &convert, &filter, sink.upcast_ref()])
            .map_err(failed)?;
        gst::Element::link_many([&convert, &filter, sink.upcast_ref()]).map_err(failed)?;
        match mode {
            Some(caps) => {
                let pin = make("capsfilter")?;
                pin.set_property("caps", caps);
                pipeline.add(&pin).map_err(failed)?;
                gst::Element::link_many([source, &pin, &decode]).map_err(failed)?;
            }
            None => source.link(&decode).map_err(failed)?,
        }
        // `decodebin` has its output once it saw the stream.
        let input = convert.static_pad("sink").ok_or(CameraError::Failed)?;
        decode.connect_pad_added(move |_, pad| {
            if !input.is_linked() {
                let _ = pad.link(&input);
            }
        });
        let this = Self {
            pipeline,
            sink,
            arrived,
        };
        match this.pipeline.set_state(gst::State::Playing) {
            Ok(_) => Ok(this),
            Err(_) => Err(this.ended().unwrap_or(CameraError::Failed)),
        }
    }

    /// Why the pipeline stopped, when it did.
    fn ended(&self) -> Option<CameraError> {
        let bus = self.pipeline.bus()?;
        while let Some(message) = bus.pop() {
            match message.view() {
                gst::MessageView::Eos(_) => return Some(CameraError::Gone),
                gst::MessageView::Error(e) => return Some(reason(&e.error())),
                _ => {}
            }
        }
        None
    }
}

/// A pipeline's error as the caller tells them apart.
fn reason(error: &gst::glib::Error) -> CameraError {
    match error.kind::<gst::ResourceError>() {
        Some(gst::ResourceError::Busy) => CameraError::Busy,
        Some(gst::ResourceError::NotAuthorized) => CameraError::Denied,
        Some(gst::ResourceError::NotFound | gst::ResourceError::Read) => CameraError::Gone,
        _ => CameraError::Failed,
    }
}

/// An open camera.
pub(super) struct Reader {
    running: Pipeline,
    /// The camera again, in whatever mode its source picks and from the
    /// monitor's own element, for when the chosen way gives no picture: a
    /// mode that does not start, or a node another app holds and PipeWire
    /// shares. Used once, and gone with the first picture.
    plain: Option<gst::Device>,
}

impl Reader {
    pub(super) fn open(id: &str, request: &CameraRequest) -> Result<Self, CameraError> {
        let device = listed()?
            .into_iter()
            .find(|d| device_id(d) == id)
            .ok_or(CameraError::Gone)?;
        let (element, direct) = source(&device, true).ok_or(CameraError::Unsupported)?;
        let mode = device.caps().and_then(|caps| mode_caps(&caps, request));
        let chosen = mode.is_some() || direct;
        match Pipeline::play(&element, mode.as_ref()) {
            Ok(running) => Ok(Self {
                running,
                plain: chosen.then_some(device),
            }),
            Err(e) if chosen => {
                tracing::info!(target: "owncord_platform", error = %e, "camera opens again in its own mode");
                Ok(Self {
                    running: Self::play_plain(&device)?,
                    plain: None,
                })
            }
            Err(e) => Err(e),
        }
    }

    fn play_plain(device: &gst::Device) -> Result<Pipeline, CameraError> {
        let (element, _) = source(device, false).ok_or(CameraError::Unsupported)?;
        Pipeline::play(&element, None)
    }

    pub(super) fn next(
        &mut self,
        wait: Duration,
        take: &mut dyn FnMut(CameraFrame<'_>),
    ) -> Result<bool, CameraError> {
        let until = Instant::now() + wait;
        loop {
            if let Some(e) = self.running.ended() {
                let device = self.plain.take().ok_or(e)?;
                tracing::info!(target: "owncord_platform", error = %e, "camera opens again in its own mode");
                // Free the device before it is opened again.
                let _ = self.running.pipeline.set_state(gst::State::Null);
                self.running = Self::play_plain(&device)?;
            }
            if let Some(sample) = self.running.sink.try_pull_sample(gst::ClockTime::ZERO) {
                self.plain = None;
                if show(&sample, take).is_some() {
                    return Ok(true);
                }
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(false);
            }
            // An error on the bus wakes nothing: look now and then.
            let _ = self
                .running
                .arrived
                .recv_timeout(left.min(Duration::from_millis(100)));
        }
    }
}

/// Hands a sample's picture to `take`; `None` when it is not an I420 one.
fn show(sample: &gst::Sample, take: &mut dyn FnMut(CameraFrame<'_>)) -> Option<()> {
    let info = VideoInfo::from_caps(sample.caps()?).ok()?;
    if info.format() != VideoFormat::I420 {
        return None;
    }
    let frame = VideoFrameRef::from_buffer_ref_readable(sample.buffer()?, &info).ok()?;
    let stride = |plane: usize| usize::try_from(*frame.plane_stride().get(plane)?).ok();
    let chroma = Chroma::Planar {
        u: frame.plane_data(1).ok()?,
        u_stride: stride(1)?,
        v: frame.plane_data(2).ok()?,
        v_stride: stride(2)?,
    };
    let size = (info.width(), info.height());
    let picture = CameraFrame::new(size, frame.plane_data(0).ok()?, stride(0)?, chroma)?;
    take(CameraFrame {
        // A decoded JPEG keeps its range: `videoconvert` passes I420 on as it
        // is, whatever colours the caps after it name.
        full_range: info.colorimetry().range() == VideoColorRange::Range0_255,
        ..picture
    });
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(text: &str) -> gst::Caps {
        start().unwrap();
        text.parse().unwrap()
    }

    #[test]
    fn a_device_s_caps_become_modes_and_the_best_one_is_pinned() {
        let caps = caps(
            "video/x-raw,format=YUY2,width=1920,height=1080,framerate=5/1; \
             image/jpeg,width=1920,height=1080,framerate={60/1,30/1}; \
             video/x-raw,format=YUY2,width=[1,640],height=480,framerate=30/1; \
             video/x-h264,width=1920,height=1080,framerate=30/1; \
             image/jpeg,width=1280,height=720,framerate=[1/1,30/1]",
        );
        let found: Vec<_> = modes(&caps)
            .into_iter()
            .map(|(m, _)| (m.width, m.millirate / 1000, m.jpeg))
            .collect();
        let want = [
            (1920, 5, false),
            (1920, 60, true),
            (1920, 30, true),
            (1280, 30, true),
        ];
        assert_eq!(found, want);
        let request = CameraRequest {
            device: None,
            width: 1920,
            height: 1080,
            fps: 30,
        };
        let pinned = mode_caps(&caps, &request).unwrap();
        assert_eq!(
            pinned.to_string(),
            "image/jpeg, width=(int)1920, height=(int)1080, framerate=(fraction)30/1"
        );
    }

    #[test]
    fn a_greyscale_sensor_is_told_from_a_colour_camera() {
        assert!(greyscale_only(&caps(
            "video/x-raw,format={GRAY8,GRAY16_LE},width=640,height=360"
        )));
        for colour in [
            "video/x-raw,format=YUY2",
            "video/x-raw,format={GRAY8,YUY2}",
            "image/jpeg",
            "ANY",
            "EMPTY",
        ] {
            assert!(!greyscale_only(&caps(colour)), "{colour}");
        }
    }

    #[test]
    fn a_pipewire_camera_names_its_v4l2_node() {
        start().unwrap();
        let props =
            |key: &str, value: &str| gst::Structure::builder("props").field(key, value).build();
        for (key, value, want) in [
            ("api.v4l2.path", "/dev/video2", Some("/dev/video2")),
            ("object.path", "v4l2:/dev/video0", Some("/dev/video0")),
            ("object.path", "libcamera:/base/soc", None),
            ("api.v4l2.path", "/etc/passwd", None),
        ] {
            assert_eq!(v4l2_node(&props(key, value)).as_deref(), want, "{value}");
        }
    }

    fn drawn(size: (u32, u32), pictures: i32) -> gst::Element {
        drawn_as("white", "YUY2", size, pictures)
    }

    fn drawn_as(
        pattern: &str,
        format: &str,
        (width, height): (u32, u32),
        pictures: i32,
    ) -> gst::Element {
        start().unwrap();
        // As most USB cameras give it: half the colour lines, full range.
        let (raw, end) = match format {
            "JPEG" => (
                "RGB",
                " ! videoconvert \
                 ! capsfilter caps=\"video/x-raw,format=Y42B,colorimetry=(string)1:4:0:0\" \
                 ! jpegenc",
            ),
            raw => (raw, ""),
        };
        let text = format!(
            "videotestsrc is-live=true num-buffers={pictures} pattern={pattern} \
             ! capsfilter caps=\"video/x-raw,format={raw},width={width},height={height},\
             framerate=30/1\"{end}"
        );
        gst::parse::bin_from_description(&text, true)
            .unwrap()
            .upcast()
    }

    /// The whole pipeline on a drawn picture: an odd size, whose rows are
    /// padded, and the end of the stream.
    #[test]
    fn pictures_come_out_whole_until_the_camera_is_gone() {
        let running = Pipeline::play(&drawn((322, 242), 3), None).unwrap();
        let mut reader = Reader {
            running,
            plain: None,
        };
        let mut seen = 0;
        let end = loop {
            let mut size = None;
            match reader.next(Duration::from_secs(10), &mut |frame| {
                assert!(frame.y[0] > 200, "white: {}", frame.y[0]);
                size = Some((frame.width, frame.height));
            }) {
                Ok(true) => assert_eq!(size, Some((322, 242))),
                Ok(false) => panic!("no picture in time"),
                Err(e) => break e,
            }
            seen += 1;
        };
        assert!((1..=3).contains(&seen), "{seen}");
        assert_eq!(end, CameraError::Gone);
    }

    /// Most USB cameras give JPEG above 640 by 480.
    #[test]
    fn a_jpeg_camera_says_that_its_pictures_have_the_full_range() {
        for (format, pattern, brightness, full) in [
            ("JPEG", "white", 250..=255, true),
            ("JPEG", "black", 0..=5, true),
            ("YUY2", "white", 230..=240, false),
            ("YUY2", "black", 11..=21, false),
        ] {
            let source = drawn_as(pattern, format, (320, 240), -1);
            let mut reader = Reader {
                running: Pipeline::play(&source, None).unwrap(),
                plain: None,
            };
            let mut seen = None;
            let came = reader.next(Duration::from_secs(10), &mut |frame| {
                seen = Some((frame.y[0], frame.full_range));
            });
            assert_eq!(came, Ok(true));
            let (y, range) = seen.unwrap();
            assert!(brightness.contains(&y), "{format} {pattern}: {y}");
            assert_eq!(range, full, "{format}");
        }
    }

    #[test]
    fn a_mode_the_camera_does_not_have_fails() {
        let mode = caps("image/jpeg,width=640,height=480");
        let running = Pipeline::play(&drawn((320, 240), -1), Some(&mode));
        let error = running.and_then(|running| {
            let mut reader = Reader {
                running,
                plain: None,
            };
            reader.next(Duration::from_secs(10), &mut |_| {})
        });
        assert!(error.is_err(), "{error:?}");
    }
}
