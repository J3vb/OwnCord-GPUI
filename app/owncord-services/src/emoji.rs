//! The server's own emoji in messages, reactions and pickers. A moving one
//! plays while it is on screen in the window the user works in, unless
//! "Animate emoji" is off or motion is reduced; then its first frame shows.

use std::sync::Arc;

use gpui::{App, Global};
use owncord_client::images::{Fit, ImageKey, ImageSource, ImageState};
use owncord_client::types::SessionId;
use owncord_ui::{EmojiFrames, EmojiPicture};

use crate::Pictures;
use crate::avatars::{Moving, Spot};

/// The most emoji that play at once; more of them stand still.
const MOST: usize = 40;
const SPOT: &str = "emoji";

struct AnimateEmoji(bool);

impl Global for AnimateEmoji {}

/// Sets whether moving emoji play; they do until set.
pub fn set_animate_emoji(on: bool, cx: &mut App) {
    cx.set_global(AnimateEmoji(on));
    cx.refresh_windows();
}

/// The server emoji `id` of `session` for a square of `side` physical
/// pixels; starts loading it if needed. `None` when it will not load.
pub fn emoji_picture(session: SessionId, id: i64, side: u32, cx: &App) -> Option<EmojiPicture> {
    let key = ImageKey {
        session,
        source: ImageSource::Emoji(id),
        fit: Fit {
            width: side,
            height: side,
        },
    };
    match Pictures::get(Some(key.clone()), cx) {
        ImageState::Loading => Some(EmojiPicture::Loading),
        ImageState::Ready(still) if Pictures::moves(&key, cx) => {
            Some(EmojiPicture::Moving(still, frames(id, key)))
        }
        ImageState::Ready(image) => Some(EmojiPicture::Ready(image)),
        ImageState::Failed(_) => None,
    }
}

fn frames(id: i64, key: ImageKey) -> EmojiFrames {
    let spot = Spot(SPOT, id);
    EmojiFrames(Arc::new(move |view, cx| {
        let on = cx.try_global::<AnimateEmoji>().is_none_or(|a| a.0);
        if !on || cx.reduce_motion() {
            return None;
        }
        let frame = Moving::frame(spot, &key, view, cx);
        if frame.is_none() && Moving::count(SPOT, cx) < MOST {
            Moving::start(spot, key.clone(), cx);
            // Notes that `view` waits for the first frame: perhaps nothing
            // else ever draws it again.
            return Moving::frame(spot, &key, view, cx);
        }
        frame
    }))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{AppContext as _, TestAppContext};

    use super::*;

    /// A view that draws a moving emoji once is told when that changes, here
    /// that it ends at once: there is no picture store.
    #[gpui::test]
    fn the_draw_that_starts_an_emoji_is_told_of_it(cx: &mut TestAppContext) {
        let view = cx.new(|_| ());
        let told = Rc::new(Cell::new(0));
        let count = Rc::clone(&told);
        cx.update(|cx| cx.observe(&view, move |_, _| count.set(count.get() + 1)))
            .detach();
        let key = ImageKey {
            session: SessionId::new(1).unwrap(),
            source: ImageSource::Emoji(3),
            fit: Fit {
                width: 32,
                height: 32,
            },
        };
        let EmojiFrames(frame) = frames(3, key);
        assert!(cx.update(|cx| frame(view.entity_id(), cx)).is_none());
        cx.run_until_parked();
        assert_eq!(told.get(), 1);
    }
}
