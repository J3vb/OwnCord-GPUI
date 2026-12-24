//! The rows of a profile: roles, joined, voice and game, with the words they
//! are written in.

use gpui::{
    AnyElement, App, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, div, px,
};
use owncord_ui::components::{status_color, status_label};
use owncord_ui::theme::{ThemeTokens, parse_hex};
use owncord_ui::{Key, Text, UserText};
use owncord_viewmodel::profile::Joined;
use owncord_viewmodel::{Member, MemberList};

use super::ProfileCard;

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
                .items_start()
                .child(
                    eyebrow(label, t)
                        .w(px(72.))
                        .flex_none()
                        .line_height(px(20.)),
                )
                .child(div().flex_1().min_w_0().line_height(px(20.)).child(value))
        };
        let joined = (member.row.created_at.as_deref())
            .and_then(|at| Joined::of(at, m.times.read(cx), m.tz()))
            .map(|j| {
                let ago = format!("\u{00B7} {}", age(&j).resolve());
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(4.))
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
        let p = &member.presence;
        let playing = match (&p.activity, &p.listening) {
            (Some(game), _) => {
                let since = playing_for(game.started_at_ms, unix_ms()).resolve();
                div()
                    .flex()
                    .gap_x(px(4.))
                    .child(
                        div()
                            .truncate()
                            .child(UserText::new(game.name.to_string()).0),
                    )
                    .child(muted(format!("\u{00B7} {since}").into()).flex_none())
            }
            (None, Some(song)) => {
                let song = UserText::new(song.title.to_string()).0;
                let text = Text::new(Key::MemberListening).arg("song", song);
                div().truncate().child(text.resolve())
            }
            (None, None) => muted(Text::new(Key::PersonNoGame).resolve()),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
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
}

/// A heading, which stands in capitals.
pub(super) fn eyebrow(label: Key, t: &ThemeTokens) -> Div {
    div()
        .text_size(t.text.xs)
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

/// The roles of `member`, the highest first.
pub(super) fn role_chips(member: &Member, list: &MemberList, t: &ThemeTokens) -> Vec<Div> {
    let c = t.colors;
    let mut roles: Vec<_> = (list.roles().iter())
        .filter(|r| !r.is_default && member.row.role_ids.contains(&r.id))
        .collect();
    roles.sort_by_key(|r| std::cmp::Reverse(r.position));
    roles
        .iter()
        .map(|r| {
            let color = r.color.as_deref().and_then(parse_hex);
            div()
                .max_w_full()
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(t.radius.sm)
                .bg(c.bg_tertiary)
                .child(
                    div()
                        .flex_none()
                        .size(px(9.))
                        .rounded_full()
                        .bg(color.unwrap_or(c.text_muted)),
                )
                .child(div().truncate().child(UserText::new(r.name.to_string()).0))
        })
        .collect()
}

/// The status in words, with its dot.
pub(super) fn status_line(member: &Member, t: &ThemeTokens) -> Div {
    let status = member.status();
    div()
        .debug_selector(|| "profile-status".into())
        .pt(px(4.))
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .flex_none()
                .size(px(8.))
                .rounded_full()
                .bg(status_color(status, &t.colors)),
        )
        .child(Text::new(status_label(status)).resolve())
}

fn unix_ms() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |t| i64::try_from(t.as_millis()).unwrap_or(i64::MAX))
}

/// How long a game runs. The clocks of two computers differ, so a start in
/// the future counts as just now.
fn playing_for(started_at_ms: i64, now_ms: i64) -> Text {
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
