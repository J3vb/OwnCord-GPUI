//! Pasted invites that stay text, as in code and in the words of a link: while
//! the user streams they name no server either.

use gpui::{App, SharedString};
use owncord_text::{RichText, Run, replace_invites};

use super::{LaidBlock, Resolve};
use crate::streamer;

/// The text of `run` as it may show.
pub(super) fn run_text(rich: &RichText, run: &Run, r: &dyn Resolve) -> SharedString {
    let text = rich.run_text(run);
    let shown = match r.streaming() {
        true => replace_invites(text, &r.invite(None)),
        false => text.into(),
    };
    shown.into_owned().into()
}

/// Block `b`, a code block, as it may show. Its button copies what `b` has.
pub(super) fn code(b: &LaidBlock, cx: &App) -> LaidBlock {
    LaidBlock {
        text: streamer::without_invites(&b.text, cx).into_owned(),
        ..b.clone()
    }
}
