//! What a watched screen shows over its picture (UI-158) while the pointer
//! moves on it: what arrives, who watches, and how loud it plays.

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use owncord_client::types::{
    PictureSize, SharedSound, SoundSource, UserId, VideoKind, VideoSource,
};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme, Toast, ToastKind};
use owncord_viewmodel::{CallGrid, CallPerson, StreamEnded};

use super::call_view::CallView;
use super::plate::{dark, shown_name, tile_line};
use super::stream_info::StreamChip;
use super::surface::{Quality, Surface};
use crate::people::shared_volumes::Volume;

/// So many names are listed; the rest is counted.
const MOST_NAMES: usize = 10;

/// "Watching: You, Ann" in the words `all`, or those of `more` when there
/// are more than fit.
pub(crate) fn names(who: &[&CallPerson], all: Key, more: Key) -> Option<SharedString> {
    let names = who.iter().take(MOST_NAMES);
    let names: Vec<_> = names.map(|p| shown_name(Some(p)).to_string()).collect();
    let left = who.len().saturating_sub(MOST_NAMES);
    let key = match (names.is_empty(), left) {
        (true, _) => return None,
        (_, 0) => all,
        _ => more,
    };
    let text = Text::new(key).arg("names", names.join(", "));
    Some(text.arg("count", left.to_string()).resolve())
}

/// The sound of the screen `user` shares.
pub(crate) fn stream(user: UserId) -> SoundSource {
    SoundSource {
        user,
        sound: SharedSound::Stream,
    }
}

/// "1080p · 60 fps".
pub(crate) fn quality_text(q: Quality) -> SharedString {
    height_text(q.size, q.rate)
}

/// The same, or "1080p" without a rate.
pub(crate) fn height_text(size: PictureSize, rate: Option<u32>) -> SharedString {
    let height = size.height.to_string();
    match rate {
        None => Text::new(Key::WatchHeight).arg("height", height),
        Some(rate) => Text::new(Key::WatchQuality)
            .arg("height", height)
            .arg("fps", rate.to_string()),
    }
    .resolve()
}

fn ended_text(who: &CallPerson) -> Text {
    Text::new(Key::WatchEnded).arg("name", shown_name(Some(who)))
}

/// Over the picture of the watched screen `source` for the moment after it
/// ended.
pub(crate) fn ended_cover(grid: &CallGrid, source: VideoSource, cx: &App) -> Option<gpui::Div> {
    let t = Theme::of(cx);
    let words = tile_line(ended_text(grid.ended(source)?).resolve(), cx);
    Some(
        words
            .debug_selector(|| "stream-ended".into())
            .bg(t.colors.bg_secondary)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.colors.text_normal),
    )
}

/// Says that a screen is over where its picture went away with a window, the
/// full screen or the mini player.
pub(crate) fn say_ended(over: &StreamEnded, cx: &mut App) {
    Toast::new(ToastKind::Info, ended_text(&over.who)).show_in_call(cx);
}

/// How many watch the screen of `user`, and in its tooltip who.
pub(crate) fn viewers_badge(
    grid: &CallGrid,
    user: UserId,
    cx: &App,
) -> Option<gpui::Stateful<gpui::Div>> {
    let who = grid.viewers(user);
    let all = names(&who, Key::WatchViewers, Key::WatchViewersMore)?;
    let badge = dark(cx)
        .px(px(7.))
        .py(px(3.))
        .flex()
        .items_center()
        .gap(px(4.))
        .text_size(Theme::of(cx).text.xs)
        .font_weight(FontWeight::SEMIBOLD)
        .child(icon(IconName::Eye).size(px(14.)))
        .child(who.len().to_string())
        .id("tile-viewers")
        .debug_selector(|| "tile-viewers".into())
        .tooltip(tooltip(all));
    Some(badge)
}

/// The volume at the bottom right of a picture, `foot` px over its foot.
pub(crate) fn volume_strip(line: gpui::Div, foot: f32, cx: &App) -> AnyElement {
    div()
        .id("stream-volume")
        .debug_selector(|| "stream-volume".into())
        // A press here is not one on the picture.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .absolute()
        .right(px(6.))
        .bottom(px(foot))
        .max_w(gpui::relative(0.55))
        .child(dark(cx).rounded_full().child(line))
        .into_any_element()
}

/// The size and rate of the watched screen `source` on `surface` and who
/// watches it; what has no room is left out.
pub(crate) fn chips(
    grid: &CallGrid,
    source: VideoSource,
    surface: Option<&Entity<Surface>>,
    cx: &App,
) -> gpui::Div {
    let row = div()
        .flex_1()
        .items_center()
        .min_w_0()
        .h(px(24.))
        .overflow_hidden()
        .flex()
        .flex_wrap()
        .gap(px(4.));
    if source.kind != VideoKind::Screen || !grid.plays(source) {
        return row;
    }
    let quality = surface.and_then(|s| s.read(cx).chip().cloned());
    row.children(quality)
        .children(viewers_badge(grid, source.user, cx))
}

impl CallView {
    /// Who watches the screen `source`.
    pub(super) fn viewers(
        &self,
        source: VideoSource,
        cx: &App,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let screen = source.kind == VideoKind::Screen;
        (screen.then(|| viewers_badge(self.grid(cx), source.user, cx))).flatten()
    }

    /// The size and rate of the screen `source`, while it plays.
    pub(super) fn quality(&self, source: VideoSource, cx: &App) -> Option<Entity<StreamChip>> {
        self.surface(source)?.read(cx).chip().cloned()
    }

    /// The volume of the screen `source` over its picture, `foot` px over its
    /// foot.
    pub(super) fn stream_volume(
        &self,
        source: VideoSource,
        foot: f32,
        cx: &App,
    ) -> Option<AnyElement> {
        let screen = source.kind == VideoKind::Screen;
        let volume = self.volume(stream(source.user)).filter(|_| screen)?;
        Some(volume_strip(volume.pill(&self.music, cx), foot, cx))
    }

    /// One slider for each shared sound the user hears in this view, where
    /// its volume is.
    pub(crate) fn sync_volumes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let grid = self.grid(cx);
        let music = grid.hears().map(|p| SoundSource {
            user: p.user,
            sound: SharedSound::Music,
        });
        let screens = (grid.videos())
            .filter(|v| v.kind == VideoKind::Screen && !grid.own(*v))
            .filter(|v| grid.plays(*v) && !grid.popped(*v))
            .map(|v| stream(v.user));
        let heard: Vec<SoundSource> = music.into_iter().chain(screens).collect();
        self.volumes.retain(|v| heard.contains(&v.of));
        for volume in &self.volumes {
            volume.follow(&self.music, window, cx);
        }
        for of in heard {
            if self.volume(of).is_none() {
                let volume = Volume::new(&self.music, of, window, cx);
                self.volumes.push(volume);
            }
        }
        cx.notify();
    }

    /// The slider of `of`, while the user hears that.
    pub(crate) fn volume(&self, of: SoundSource) -> Option<&Volume> {
        self.volumes.iter().find(|v| v.of == of)
    }
}

#[cfg(test)]
mod tests {
    use owncord_client::types::PictureSize;

    use super::*;

    #[test]
    fn a_rate_is_added_once_it_is_known() {
        let size = PictureSize {
            width: 1920,
            height: 1080,
        };
        let text = |rate| quality_text(Quality { size, rate });
        assert_eq!(text(None), "1080p");
        assert_eq!(text(Some(60)), "1080p \u{b7} 60 fps");
    }
}
