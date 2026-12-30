//! What goes out of the screen this user shares, in a line of the card
//! (UI-183): grey while all is well, or what holds it back.

use std::rc::Rc;

use gpui::{
    App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Task, Window, div, px,
};
use owncord_client::types::{InfoWatch, StreamInfo, StreamLimit, VideoKind, VideoSource};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::ViewModels;

use super::words;
use crate::CallActions;
use crate::view::stream_info::bitrate_text;

/// The line. What it says is read only while it is drawn.
pub(super) struct Sending {
    watch: Rc<InfoWatch>,
    _reading: Task<()>,
}

/// The line under the pills of the card, once the screen is `live`.
pub(super) fn line(
    live: bool,
    models: &Entity<ViewModels>,
    actions: &Rc<dyn CallActions>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Entity<Sending>> {
    let grid = models.read(cx).call_grid.read(cx);
    let session = grid.place().filter(|_| live)?.0;
    let user = grid.people().iter().find(|p| p.me)?.user;
    let kind = VideoKind::Screen;
    let watch = || {
        Rc::new(
            actions
                .videos()
                .watch_info(session, VideoSource { user, kind }),
        )
    };
    Some(window.use_keyed_state("share-sending", cx, |_, cx| {
        let watch = watch();
        let reads = Rc::clone(&watch);
        let reading = cx.spawn(async move |this: gpui::WeakEntity<Sending>, cx| {
            loop {
                reads.changed().await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        Sending {
            watch,
            _reading: reading,
        }
    }))
}

/// What the line says.
#[derive(Debug, PartialEq, Eq)]
enum Said {
    /// Nothing is known yet.
    Nothing,
    Well(SharedString),
    /// What goes out, and why it is not more.
    Less(SharedString, SharedString),
}

fn said(info: &StreamInfo) -> Said {
    let why = match info.limit {
        Some(StreamLimit::Unwatched) => return Said::Well(words(Key::ShareUnwatched)),
        Some(StreamLimit::Upload) => Some(words(Key::ShareLimitUpload)),
        Some(StreamLimit::Computer) => Some(words(Key::ShareLimitComputer)),
        Some(StreamLimit::Server(bps)) => Some(
            Text::new(Key::ShareLimitServer)
                .arg("rate", bitrate_text(bps))
                .resolve(),
        ),
        _ => None,
    };
    let (Some(size), Some(fps), Some(bps)) = (info.size, info.fps, info.bps) else {
        return Said::Nothing;
    };
    let sending = |key| {
        Text::new(key)
            .arg("height", size.height.to_string())
            .arg("fps", fps.to_string())
            .arg("rate", bitrate_text(bps))
            .resolve()
    };
    match why {
        None => Said::Well(sending(Key::ShareSending)),
        Some(why) => Said::Less(sending(Key::ShareSendingLess), why),
    }
}

impl Render for Sending {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let line = div()
            .flex_none()
            .flex()
            .items_center()
            .mt(px(6.))
            .gap(t.space.s2)
            .text_size(t.text.xs);
        match said(&self.watch.now()) {
            // The card keeps its height when the first numbers come.
            Said::Nothing => line.child("\u{a0}"),
            Said::Well(words) => line
                .debug_selector(|| "share-sending".into())
                .text_color(c.text_muted)
                .child(words),
            Said::Less(sending, why) => line
                .debug_selector(|| "share-sending-less".into())
                .text_color(c.text_warning)
                .child(icon(IconName::TriangleAlert).size(px(16.)))
                .child(div().min_w_0().child(sending).child(div().child(why))),
        }
    }
}

#[cfg(test)]
mod tests {
    use owncord_client::types::PictureSize;

    use super::*;

    #[test]
    fn the_line_says_what_goes_out_and_what_holds_it_back() {
        let info = |limit| StreamInfo {
            size: Some(PictureSize {
                width: 1280,
                height: 720,
            }),
            fps: Some(41),
            bps: Some(2_120_000),
            limit,
            ..StreamInfo::default()
        };
        assert_eq!(said(&StreamInfo::default()), Said::Nothing);
        let well = Said::Well("Sending 720p, 41 fps, 2.1 Mbps".into());
        assert_eq!(said(&info(None)), well);
        for (limit, why) in [
            (StreamLimit::Upload, "Your upload is the limit."),
            (StreamLimit::Computer, "Your PC can't keep up."),
            (
                StreamLimit::Server(4_000_000),
                "The server allows no more than 4.0 Mbps.",
            ),
        ] {
            let sending = "Sending 720p, 41 fps, 2.1 Mbps.".into();
            assert_eq!(said(&info(Some(limit))), Said::Less(sending, why.into()));
        }
        // It rests: its numbers would only worry.
        let rests = said(&info(Some(StreamLimit::Unwatched)));
        assert_eq!(rests, Said::Well("Nobody is watching".into()));
    }
}
