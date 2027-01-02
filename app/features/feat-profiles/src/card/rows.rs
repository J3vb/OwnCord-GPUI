//! The rows of a profile card: role, joined, voice and game, with the words
//! they are written in.

use gpui::{
    AnyElement, App, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, div, px,
};
use owncord_ui::theme::ThemeTokens;
use owncord_ui::{Key, Text, UserText, streamer};
use owncord_viewmodel::profile::Joined;
use owncord_viewmodel::{Member, MemberList, now_unix_ms};

use super::ProfileCard;

/// The width of the rows' labels.
const LABEL: f32 = 84.;

impl ProfileCard {
    pub(super) fn rows(
        &self,
        member: &Member,
        list: &MemberList,
        t: &ThemeTokens,
        cx: &App,
    ) -> Div {
        let c = t.colors;
        let m = self.models.read(cx);
        let muted = |text: SharedString| div().text_color(c.text_muted).child(text);
        let row = |id: &'static str, label: Key, value: AnyElement| {
            div()
                .debug_selector(move || id.into())
                .flex()
                .items_center()
                .child(eyebrow(label, t).w(px(LABEL)).flex_none())
                .child(div().flex_1().min_w_0().line_height(px(20.)).child(value))
        };
        let joined = self.joined(member, cx).map(|j| {
            let ago = format!("\u{00B7} {}", age(&j).resolve());
            div()
                .flex()
                .flex_wrap()
                .gap_x(px(6.))
                .child(SharedString::from(j.date))
                .child(muted(ago.into()))
                .into_any_element()
        });
        let room = m.tree_of(self.person.session, cx).and_then(|tree| {
            let channel = *tree.voice_places().get(&member.user)?;
            Some(tree.channel(channel)?.name.to_string())
        });
        let voice = room.map_or_else(
            || muted(Text::new(Key::PersonNoVoice).resolve()),
            |room| div().truncate().child(UserText::new(room).0),
        );
        let playing = member.presence.activity.as_ref().map_or_else(
            || muted(Text::new(Key::PersonNoGame).resolve()),
            |game| {
                let name = streamer::line(&game.name, cx).0;
                let line = Text::new(Key::PersonPlayingGame).arg("game", name);
                let since = playing_for(game.started_at_ms, now_unix_ms()).resolve();
                div()
                    .truncate()
                    .child(format!("{} \u{00B7} {since}", line.resolve()))
            },
        );
        div()
            .mx(px(14.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .children(
                self.roles(member, list, t, cx)
                    .map(|roles| row("profile-role", Key::PersonRole, roles)),
            )
            .children(joined.map(|at| row("profile-joined", Key::PersonJoined, at)))
            .child(row(
                "profile-voice",
                Key::PersonVoice,
                voice.into_any_element(),
            ))
            .child(row(
                "profile-playing",
                Key::PersonPlaying,
                playing.into_any_element(),
            ))
    }

    /// When they joined, when the server says.
    pub(super) fn joined(&self, member: &Member, cx: &App) -> Option<Joined> {
        let m = self.models.read(cx);
        let at = member.row.created_at.as_deref()?;
        Joined::of(at, m.times.read(cx), m.tz())
    }
}

/// A heading, which stands in capitals.
pub(super) fn eyebrow(label: Key, t: &ThemeTokens) -> Div {
    div()
        .text_size(t.text.xxs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .child(Text::new(label).resolve().to_uppercase())
}

fn age(j: &Joined) -> Text {
    let (years, months) = (j.years.to_string(), j.months.to_string());
    match (j.years, j.months) {
        (0, 0) => Text::new(Key::PersonAgeNew),
        (0, _) => Text::new(Key::PersonAgeMonths).arg("months", months),
        (_, 0) => Text::new(Key::PersonAgeYears).arg("years", years),
        _ => Text::new(Key::PersonAge)
            .arg("years", years)
            .arg("months", months),
    }
}

/// How long a game runs. The clocks of two computers differ, so a start in
/// the future counts as just now.
pub(super) fn playing_for(started_at_ms: i64, now_ms: i64) -> Text {
    let minutes = now_ms.saturating_sub(started_at_ms) / 60_000;
    let (hours, rest) = (minutes / 60, minutes % 60);
    match (hours, rest) {
        _ if minutes < 1 => Text::new(Key::GameJustStarted),
        (0, _) => Text::new(Key::GameForMinutes).arg("count", minutes.to_string()),
        (_, 0) => Text::new(Key::GameForHours).arg("hours", hours.to_string()),
        _ => Text::new(Key::GameForHoursMinutes)
            .arg("hours", hours.to_string())
            .arg("minutes", rest.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_says_how_long_it_runs() {
        let after = |minutes: i64| playing_for(1_000, 1_000 + minutes * 60_000).resolve();
        assert_eq!(after(-5), "just started");
        assert_eq!(after(0), "just started");
        assert_eq!(after(23), "for 23 min");
        assert_eq!(after(120), "for 2 h");
        assert_eq!(after(121), "for 2 h 1 min");
    }
}
