//! The system's GStreamer: whatever plugins this computer has.

use anyhow::{Result, anyhow, bail};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::AppSink;
use gstreamer_video::VideoInfo;

use crate::Report;

pub fn run(file: &str, threads: usize, report: &mut Report) -> Result<()> {
    gst::init()?;
    let _ = threads;
    let path = std::fs::canonicalize(file)?;
    let line = "filesrc name=file ! decodebin name=all \
        all. ! queue ! videoconvert ! video/x-raw,format=I420 ! appsink name=pictures sync=false max-buffers=2 \
        all. ! queue ! audioconvert ! fakesink sync=false async=false";
    let pipeline = gst::parse::launch(line)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| anyhow!("not a pipeline"))?;
    let by_name = |name| pipeline.by_name(name).ok_or(anyhow!("no {name}"));
    by_name("file")?.set_property("location", path.to_str());
    let sink = by_name("pictures")?
        .downcast::<AppSink>()
        .map_err(|_| anyhow!("not a sink"))?;
    pipeline.set_state(gst::State::Playing)?;
    let bus = pipeline.bus().ok_or(anyhow!("no bus"))?;
    loop {
        let Some(sample) = sink.try_pull_sample(gst::ClockTime::from_mseconds(200)) else {
            if sink.is_eos() {
                break;
            }
            if let Some(message) = bus.pop_filtered(&[gst::MessageType::Error])
                && let gst::MessageView::Error(error) = message.view()
            {
                let _ = pipeline.set_state(gst::State::Null);
                bail!("{}", error.error());
            }
            continue;
        };
        if report.frames == 0 {
            report.opened();
            let info = VideoInfo::from_caps(sample.caps().ok_or(anyhow!("no caps"))?)?;
            (report.width, report.height) = (info.width(), info.height());
            if let Some(length) = pipeline.query_duration::<gst::ClockTime>() {
                report.seconds = length.nseconds() as f64 / 1e9;
            }
            report.codec = pipeline
                .iterate_recurse()
                .into_iter()
                .flatten()
                .filter_map(|element| element.factory())
                .filter(|factory| {
                    factory.has_type(gst::ElementFactoryType::DECODER)
                        && factory.has_type(gst::ElementFactoryType::MEDIA_VIDEO)
                })
                .map(|factory| factory.name().to_string())
                .collect::<Vec<_>>()
                .join("+");
        }
        let buffer = sample.buffer().ok_or(anyhow!("no buffer"))?;
        let map = buffer.map_readable()?;
        report.picture(|| vec![map.as_slice()]);
    }
    pipeline.set_state(gst::State::Null)?;
    Ok(())
}
