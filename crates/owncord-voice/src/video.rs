//! Video between the media room and the screen (section 9.6): received
//! frames in, pictures of the size the screen draws them in out.

mod convert;
mod formats;
mod painter;

pub(crate) use convert::fits;
pub(crate) use formats::{Encoders, decodable, encoders};
pub(crate) use painter::{Painter, TrackFrames};

use livekit::webrtc::prelude::BoxVideoFrame;

/// A decoded frame as libwebrtc hands it over.
pub(crate) type Frame = BoxVideoFrame;
