//! A video somebody sent.
#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use owncord_client::videos::{Showing, Video, VideoFile};

fuzz_target!(
    init: {
        // The decoder turns a panic in a codec into an error; the fuzzer's
        // own hook would abort before it could.
        let _ = std::panic::take_hook();
    },
    |data: &[u8]| {
        let file = Arc::new(VideoFile::whole(data));
        let _ = Video::poster(Arc::clone(&file), (64, 64));
        // Its length and its sound are read here, more pictures by its thread.
        let _ = Showing::new(file, (64, 64));
    }
);
