//! The app's one cache of attached text files, for their previews. A file
//! that arrives bumps the pictures' tick, which the views already observe.

use std::sync::Arc;

use gpui::{App, Global};
use owncord_bridge::Tokio;
use owncord_client::text_files::{FileType, TextFetch, TextFileState, TextFiles};
use owncord_client::types::SessionId;

use crate::pictures::Pictures;

struct Cache(TextFiles);

impl Global for Cache {}

/// Starts the cache; call it after [`crate::init_pictures`]. Without a tokio
/// runtime nothing loads.
pub fn init_text_files(fetch: Arc<dyn TextFetch>, cx: &mut App) {
    let Some(handle) = cx.try_global::<Tokio>().and_then(|t| t.0.handle()) else {
        return;
    };
    let files = TextFiles::new(fetch, handle);
    let mut ready = files.subscribe();
    if let Some(tick) = Pictures::tick(cx) {
        let weak = tick.downgrade();
        cx.spawn(async move |cx| {
            while ready.changed().await.is_ok() {
                if weak.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }
    cx.set_global(Cache(files));
}

/// The file `id` of `size` bytes and type `file`, fetched once. `None`
/// without a cache.
pub fn text_file(
    session: SessionId,
    id: &str,
    size: u64,
    file: FileType,
    cx: &App,
) -> Option<TextFileState> {
    let cache = cx.try_global::<Cache>()?;
    Some(cache.0.get(session, id, size, file))
}

/// What to call when a session ends.
pub(crate) fn session_ender(cx: &App) -> impl Fn(SessionId) + use<> {
    let files = cx.try_global::<Cache>().map(|c| c.0.clone());
    move |session| {
        if let Some(files) = &files {
            files.end_session(session);
        }
    }
}

/// Tries the failed files of `session` again.
pub(crate) fn retry_unavailable(session: SessionId, cx: &App) {
    if let Some(cache) = cx.try_global::<Cache>() {
        cache.0.retry_unavailable(session);
    }
}
