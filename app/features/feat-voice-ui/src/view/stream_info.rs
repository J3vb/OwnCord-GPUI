//! What a watched screen is sent in, over its picture, and the list a press
//! on it opens (UI-183).

use std::rc::Rc;

use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Task, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{InfoWatch, PictureSize, StreamInfo, VideoView};
use owncord_ui::kit::scrim;
use owncord_ui::{Key, Text, Theme, ThemeTokens, popover};

use crate::view::surface::Quality;
use crate::view::watching::quality_text;

/// From this loss on, in thousandths, a picture shows it: as the ping counts
/// one that is no longer good.
const LOSS_SHOWS: u16 = 10;

/// The size and rate of a screen. It reads more only while its list is open.
pub(crate) struct StreamChip {
    view: Rc<VideoView>,
    quality: Quality,
    list: Option<Reading>,
}

/// Reads how a stream goes, for as long as this is kept.
pub(crate) struct Reading {
    watch: Rc<InfoWatch>,
    _task: Task<()>,
}

impl Reading {
    /// Draws the view `T` again with each reading.
    pub(crate) fn new<T: 'static>(watch: InfoWatch, cx: &Context<T>) -> Self {
        let watch = Rc::new(watch);
        let reads = Rc::clone(&watch);
        let task = cx.spawn(async move |this, cx| {
            loop {
                reads.changed().await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        Self { watch, _task: task }
    }

    /// What is known now.
    pub(crate) fn now(&self) -> StreamInfo {
        self.watch.now()
    }
}

impl StreamChip {
    pub(crate) fn new(view: Rc<VideoView>, quality: Quality) -> Self {
        Self {
            view,
            quality,
            list: None,
        }
    }

    pub(crate) fn set_quality(&mut self, quality: Quality, cx: &mut Context<Self>) {
        self.quality = quality;
        cx.notify();
    }

    pub(crate) fn is_open(&self) -> bool {
        self.list.is_some()
    }

    pub(crate) fn set_open(&mut self, open: bool, cx: &mut Context<Self>) {
        if open == self.is_open() {
            return;
        }
        self.list = open.then(|| Reading::new(self.view.watch_info(), cx));
        cx.notify();
    }
}

impl Render for StreamChip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let quality = self.quality;
        let info = self.list.as_ref().map(Reading::now);
        let me = cx.entity().downgrade();
        let t = Theme::of(cx);
        let face = div()
            .flex_none()
            .h(px(24.))
            .px(px(8.))
            .flex()
            .items_center()
            .rounded_full()
            .border_1()
            .border_color(gpui::white().opacity(0.2))
            .bg(scrim())
            .text_size(t.text.xs)
            .text_color(gpui::white())
            .child(quality_text(quality))
            .id("stream-chip")
            .debug_selector(|| "tile-quality".into());
        popover(
            "stream-info",
            face,
            info.is_some(),
            move |open, _, cx| {
                me.update(cx, |chip, cx| chip.set_open(open, cx)).ok();
            },
            move |cx| list(&info.unwrap_or_default(), quality, Theme::of(cx)),
            cx,
        )
    }
}

fn list(info: &StreamInfo, quality: Quality, t: &ThemeTokens) -> gpui::Div {
    let c = t.colors;
    let lossy = info.loss_permille.is_some_and(|l| l >= LOSS_SHOWS);
    div()
        .debug_selector(|| "stream-info".into())
        .w(px(200.))
        .flex()
        .flex_col()
        .gap(px(6.))
        .children(rows(info, quality).map(|(label, value)| {
            let warns = lossy && label == Key::StreamLoss;
            div()
                .flex()
                .justify_between()
                .gap(t.space.s3)
                .child(
                    div()
                        .text_color(c.text_muted)
                        .child(Text::new(label).resolve()),
                )
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .when(warns, |d| {
                            d.debug_selector(|| "stream-info-lossy".into())
                                .text_color(c.text_warning)
                        })
                        // Until it is known.
                        .child(value.unwrap_or_else(|| "\u{2013}".into())),
                )
        }))
}

/// What the list says. Of the user's own screen that is what goes out, which
/// can be less than its pictures.
fn rows(info: &StreamInfo, quality: Quality) -> [(Key, Option<SharedString>); 5] {
    let size = info.size.unwrap_or(quality.size);
    [
        (Key::StreamSize, Some(size_words(size))),
        (
            Key::StreamRate,
            info.fps.or(quality.rate).map(crate::share::rate_text),
        ),
        (Key::StreamBitrate, info.bps.map(bitrate_text)),
        (Key::StreamCodec, info.codec.clone().map(SharedString::from)),
        (Key::StreamLoss, info.loss_permille.map(loss_text)),
    ]
}

/// "1920 × 1080".
fn size_words(size: PictureSize) -> SharedString {
    format!("{} \u{d7} {}", size.width, size.height).into()
}

/// "5.8 Mbps", or "640 kbps" below one.
pub(crate) fn bitrate_text(bps: u64) -> SharedString {
    // Rounded first, so that 999 960 is 1.0 Mbps.
    let tenths = (bps + 50_000) / 100_000;
    if tenths >= 10 {
        Text::new(Key::StreamMbps).arg("mbps", format!("{}.{}", tenths / 10, tenths % 10))
    } else {
        Text::new(Key::RoomInfoKbps).arg("kbps", ((bps + 500) / 1_000).to_string())
    }
    .resolve()
}

/// "2.1%".
fn loss_text(permille: u16) -> SharedString {
    let percent = format!("{}.{}", permille / 10, permille % 10);
    Text::new(Key::Percent).arg("percent", percent).resolve()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL_HD: PictureSize = PictureSize {
        width: 1920,
        height: 1080,
    };

    fn said(info: &StreamInfo) -> [Option<String>; 5] {
        let quality = Quality {
            size: FULL_HD,
            rate: Some(58),
        };
        rows(info, quality).map(|(_, value)| value.map(|v| v.to_string()))
    }

    #[test]
    fn the_list_says_what_is_known() {
        let known = |list: [&str; 5]| list.map(|v| (!v.is_empty()).then(|| v.to_owned()));
        let nothing = StreamInfo::default();
        assert_eq!(
            said(&nothing),
            known(["1920 \u{d7} 1080", "58 fps", "", "", ""])
        );
        let own = StreamInfo {
            size: Some(PictureSize {
                width: 1280,
                height: 720,
            }),
            fps: Some(41),
            bps: Some(2_130_000),
            codec: Some("H.264".into()),
            loss_permille: Some(21),
            ..StreamInfo::default()
        };
        let want = ["1280 \u{d7} 720", "41 fps", "2.1 Mbps", "H.264", "2.1%"];
        assert_eq!(said(&own), known(want));
    }

    #[test]
    fn a_small_rate_is_in_kbps() {
        let texts = [0, 640_400, 949_000, 960_000, 5_849_000].map(bitrate_text);
        assert_eq!(
            texts,
            ["0 kbps", "640 kbps", "949 kbps", "1.0 Mbps", "5.8 Mbps"]
        );
    }
}
