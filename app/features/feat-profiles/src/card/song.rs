//! The song somebody listens to, with how far into it they are.
//!
//! The look follows J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/members/listeningCard.ts`.

use gpui::{
    App, Div, FontWeight, InteractiveElement as _, ParentElement as _, Styled as _, div, px,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::theme::ThemeTokens;
use owncord_ui::{Key, ProgressLine, Text, streamer};
use owncord_viewmodel::{Member, now_unix_ms};

/// The card of the song `member` listens to. With `centred` its head is in the
/// middle, as beside a direct message.
pub(super) fn song(member: &Member, centred: bool, t: &ThemeTokens, cx: &App) -> Option<Div> {
    let c = t.colors;
    let song = member.presence.listening.as_ref()?;
    let player = streamer::line(&song.player, cx).0;
    let title = streamer::line(&song.title, cx).0;
    let line = || div().min_w_0().truncate();
    let mut head = div().flex().items_center().gap(px(4.)).min_w_0();
    if centred {
        head = head.justify_center();
    }
    let head = head
        .text_color(c.text_muted)
        .text_size(t.text.sm)
        .child(icon(IconName::Music).size(px(14.)).flex_none())
        .child(
            line().child(
                Text::new(Key::PersonListeningTo)
                    .arg("player", player)
                    .resolve(),
            ),
        );
    let artist = (!song.artist.is_empty()).then(|| {
        let artist = streamer::line(&song.artist, cx).0;
        line().text_size(t.text.xs).text_color(c.text_muted).child(
            Text::new(Key::PersonListeningBy)
                .arg("artist", artist)
                .resolve(),
        )
    });
    let gone = now_unix_ms().saturating_sub(song.started_at_ms);
    Some(
        div()
            .debug_selector(|| "profile-song".into())
            .min_w_0()
            .flex()
            .flex_col()
            .child(head)
            .child(
                line()
                    .mt(px(2.))
                    .text_size(t.text.sm)
                    .font_weight(FontWeight::BOLD)
                    .child(title),
            )
            .children(artist)
            .child(ProgressLine::new(gone, song.duration_ms)),
    )
}
