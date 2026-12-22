//! The video formats this build and this PC can decode.
//!
//! The formats a client announces decide what everyone else in the call
//! sends, so only those are announced that libwebrtc has a decoder for here
//! and that decrypt with the call's end-to-end encryption (G-640). Follows
//! the current client (J3vb/OwnCord `Client/src/features/voice/decodeCaps.ts`
//! and `Client/src-tauri/src/native_voice/codecs.rs`, AGPL-3.0).

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use livekit::rtc_engine::lk_runtime::LkRuntime;
use livekit::webrtc::MediaType;

/// Every libwebrtc has this one built in.
const ALWAYS: &str = "vp8";

/// The formats that work end to end with encrypted frames. AV1 does not:
/// livekit-client's frame encryption refuses it.
const ENCRYPTABLE: &[&str] = &["vp8", "h264", "vp9"];

/// The longest a join waits for libwebrtc's answer.
const PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// The names of the formats this client can show, as the call announces
/// them. The first call asks libwebrtc, which can take a while; the answer
/// does not change while the app runs.
pub(crate) async fn decodable() -> Vec<Arc<str>> {
    static FOUND: OnceLock<Vec<Arc<str>>> = OnceLock::new();
    if let Some(found) = FOUND.get() {
        return found.clone();
    }
    // Loading a graphics driver's decoder blocks. One that takes too long
    // still answers for the next call.
    let probe = tokio::task::spawn_blocking(|| FOUND.get_or_init(probe).clone());
    match tokio::time::timeout(PROBE_TIMEOUT, probe).await {
        Ok(Ok(found)) => found,
        _ => vec![Arc::from(ALWAYS)],
    }
}

fn probe() -> Vec<Arc<str>> {
    let runtime = LkRuntime::instance();
    let known = runtime
        .pc_factory()
        .get_rtp_receiver_capabilities(MediaType::Video);
    let found = names(known.codecs.iter().map(|c| c.mime_type.as_str()));
    tracing::info!(target: "owncord_voice", formats = ?found, "video formats this client can show");
    found
}

/// The names of the usable formats in a list of mime types, each once and in
/// its order.
fn names<'a>(mimes: impl Iterator<Item = &'a str>) -> Vec<Arc<str>> {
    let mut names: Vec<Arc<str>> = Vec::new();
    for mime in mimes {
        let name = mime.split_once('/').map_or("", |(_, name)| name);
        let known = ENCRYPTABLE.iter().find(|f| f.eq_ignore_ascii_case(name));
        if let Some(known) = known
            && !names.iter().any(|n| **n == **known)
        {
            names.push(Arc::from(*known));
        }
    }
    if names.is_empty() {
        names.push(ALWAYS.into());
    }
    names
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;

    #[test]
    fn only_formats_that_can_be_decrypted_are_named_each_once() {
        let found = names(
            [
                "video/VP8",
                "video/rtx",
                "video/H264",
                "video/H264",
                "video/red",
                "video/flexfec-03",
                "video/AV1",
                "video/",
                "junk",
            ]
            .into_iter(),
        );
        assert_eq!(found, ["vp8", "h264"].map(Arc::from));
        assert_eq!(names(std::iter::empty()), [Arc::from("vp8")]);
    }

    #[tokio::test]
    async fn the_pinned_libwebrtc_decodes_every_format() {
        let found = decodable().await;
        assert_eq!(found, ["vp8", "vp9", "h264"].map(Arc::from));
        assert_eq!(found, decodable().await);
    }
}
