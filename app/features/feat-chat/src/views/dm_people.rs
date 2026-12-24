//! The Direct panel's "People" tab (design UI-12): the session's members
//! except the viewer, chips that filter them and carry their counts, and a
//! search box. A row opens or creates the DM; the phone calls the person and
//! "Join" joins the voice channel they are in.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{ChannelId, SessionId, UserId, UserStatus};
use owncord_services::{Spot, avatar_picture};
use owncord_ui::Avatar;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::play_on_hover;
use owncord_ui::scroll_bar::{Bar, barred_list};
use owncord_ui::{Button, ButtonKind, Key, Stops, Text, Theme, UserText, streamer};
use owncord_viewmodel::{ConnectionBadge, Member, ViewModels};

use super::direct::DirectDock;
use super::dm_data::activity_line;
use super::status_menu::status_name;

mod kept;

pub(super) use kept::PeopleList;
use kept::{Around, Listed};

/// Whom the tab lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PeopleFilter {
    Online,
    All,
    /// In a voice channel.
    Voice,
    /// In a game.
    Playing,
}

impl PeopleFilter {
    const ALL: [Self; 4] = [Self::Online, Self::All, Self::Voice, Self::Playing];

    fn id(self) -> &'static str {
        match self {
            Self::Online => "dm-people-online",
            Self::All => "dm-people-all",
            Self::Voice => "dm-people-voice",
            Self::Playing => "dm-people-playing",
        }
    }

    fn label(self) -> Key {
        match self {
            Self::Online => Key::DmPeopleOnline,
            Self::All => Key::DmPeopleAll,
            Self::Voice => Key::DmPeopleVoice,
            Self::Playing => Key::DmPeoplePlaying,
        }
    }

    /// What an empty list says.
    fn nobody(self) -> Key {
        match self {
            Self::Online => Key::DmPeopleNoneOnline,
            Self::All => Key::DmPeopleNone,
            Self::Voice => Key::DmPeopleNoneInVoice,
            Self::Playing => Key::DmPeopleNonePlaying,
        }
    }

    fn takes(self, p: &Person) -> bool {
        match self {
            Self::Online => !matches!(p.status, UserStatus::Offline | UserStatus::Invisible),
            Self::All => true,
            Self::Voice => p.voice.is_some(),
            Self::Playing => p.playing,
        }
    }
}

/// The voice channel a person is in.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Voice {
    channel: ChannelId,
    name: SharedString,
    /// The viewer can go there now: they are not in it, and it takes them.
    join: bool,
}

/// One person as the tab lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Person {
    user: UserId,
    name: SharedString,
    username: SharedString,
    avatar: Option<Arc<str>>,
    status: UserStatus,
    playing: bool,
    /// The custom status, else the game or song with its icon, as sent: the
    /// list is kept while streamer mode comes and goes.
    line: Option<(Option<IconName>, SharedString)>,
    voice: Option<Voice>,
    /// This device is in a call with them.
    called: bool,
}

fn line(m: &Member) -> Option<(Option<IconName>, SharedString)> {
    let p = &m.presence;
    let custom = p.custom_status.as_ref().filter(|s| !s.trim().is_empty());
    if let Some(custom) = custom {
        return Some((None, SharedString::from(custom.to_string())));
    }
    let glyph = if p.activity.is_some() {
        IconName::Gamepad2
    } else {
        IconName::Music
    };
    activity_line(m).map(|words| (Some(glyph), words))
}

/// Everybody the member list holds but the viewer, in name order. Nobody
/// while it belongs to another session.
fn people(m: &ViewModels, around: &Around, cx: &App) -> Vec<Person> {
    let members = m.shown_members().read(cx);
    if members.session() != Some(around.session) {
        return Vec::new();
    }
    members
        .members()
        .iter()
        .filter(|x| Some(x.user) != around.me)
        .map(|x| Person {
            user: x.user,
            name: SharedString::from(Arc::clone(&x.name)),
            username: SharedString::from(Arc::clone(&x.row.username)),
            avatar: x.row.avatar.clone(),
            status: x.status(),
            playing: x.presence.activity.is_some(),
            line: line(x),
            voice: around.voices.get(&x.user).cloned(),
            called: around.called == Some(x.user),
        })
        .collect()
}

/// How many people the chip `filter` stands for.
fn count(people: &[Person], filter: PeopleFilter) -> usize {
    people.iter().filter(|p| filter.takes(p)).count()
}

/// The people the chip and the search show: those `filter` takes whose
/// nickname or username holds `query` (case ignored).
fn shown<'a>(people: &'a [Person], filter: PeopleFilter, query: &str) -> Vec<&'a Person> {
    let query = query.trim().to_lowercase();
    let hit = |name: &str| name.to_lowercase().contains(&query);
    let found = |p: &Person| query.is_empty() || hit(&p.name) || hit(&p.username);
    people
        .iter()
        .filter(|p| filter.takes(p) && found(p))
        .collect()
}

impl Person {
    /// The line under the name. Someone who only sits in a voice channel
    /// needs no "Online" above it.
    fn says(&self) -> Option<(Option<IconName>, SharedString)> {
        self.line.clone().or_else(|| {
            let status = || (None, status_name(self.status));
            self.voice.is_none().then(status)
        })
    }
}

impl DirectDock {
    /// What the People tab says under each name (tests).
    pub fn people_lines(&self, cx: &App) -> Vec<String> {
        let session = self.models.read(cx).navigator.read(cx).session();
        let rows = session.map(|s| self.people_listed(s, cx).rows);
        let lines = rows.iter().flat_map(|r| r.iter()).filter_map(Person::says);
        lines
            .map(|(_, words)| streamer::line(&words, cx).0.to_string())
            .collect()
    }

    /// The People tab as shown: the chips' counts and the names listed
    /// (tests).
    pub fn people_view(&self, cx: &App) -> Option<([usize; 4], Vec<String>)> {
        let session = self.models.read(cx).navigator.read(cx).session()?;
        let listed = self.people_listed(session, cx);
        let names = listed.rows.iter().map(|p| p.name.to_string()).collect();
        Some((listed.counts, names))
    }

    /// A click on a row or its "Message": the client opens (or creates) the DM and the
    /// popup follows when it answers.
    pub(super) fn message_person(&mut self, user: UserId, cx: &mut Context<Self>) {
        let Some(session) = self.models.read(cx).navigator.read(cx).session() else {
            return;
        };
        self.chat.open_dm(session, user, cx);
    }

    /// The call button on a row.
    pub(super) fn call_person(&mut self, user: UserId, cx: &mut Context<Self>) {
        let Some(session) = self.models.read(cx).navigator.read(cx).session() else {
            return;
        };
        self.chat.call_person(session, user, cx);
    }

    /// The call button on the row `i` of `p`; off without a connection and
    /// while the user is in a call with them.
    fn person_call(&self, i: usize, p: &Person, cx: &mut Context<Self>) -> AnyElement {
        let m = self.models.read(cx);
        let connected = (m.navigator.read(cx).session())
            .and_then(|s| m.servers.read(cx).entry(s))
            .is_some_and(|e| e.badge == ConnectionBadge::Connected);
        let (dock, user) = (cx.entity().downgrade(), p.user);
        let name = UserText::new(p.name.to_string()).0;
        div()
            .debug_selector(move || format!("dm-person-call-{i}"))
            .flex_none()
            .child(
                Button::icon(
                    SharedString::from(format!("dm-person-call-{user}")),
                    IconName::Phone,
                    Text::new(Key::DmPeopleCall).arg("name", name),
                )
                .small()
                .disabled(!connected || p.called)
                .on_click(move |_, cx| {
                    cx.stop_propagation();
                    dock.update(cx, |d, cx| d.call_person(user, cx)).ok();
                }),
            )
            .into_any_element()
    }

    /// "Join" on a row, as a click on that voice channel's row.
    fn join_person(&self, channel: ChannelId, cx: &mut Context<Self>) {
        drop(
            self.shell
                .update(cx, |s, cx| s.click_voice_channel(channel, cx)),
        );
    }

    /// A chip: "Online 3".
    fn chip(&self, filter: PeopleFilter, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let id = filter.id();
        let on = self.people_filter == filter;
        owncord_ui::pressable(div().id(id), cx)
            .debug_selector(move || id.into())
            .flex_none()
            .h(px(26.))
            .px(px(10.))
            .flex()
            .items_center()
            .rounded_full()
            .border_1()
            .border_color(if on { c.accent } else { c.border })
            .bg(if on { c.bg_active } else { c.bg_secondary })
            .text_size(t.text.sm)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if on { c.header_primary } else { c.text_muted })
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.people_filter = filter;
                cx.notify();
            }))
            .child(
                Text::new(filter.label())
                    .arg("count", count.to_string())
                    .resolve(),
            )
            .into_any_element()
    }

    /// One person: name, what they do, their voice channel and the buttons.
    fn person_row(&self, i: usize, p: &Person, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let user = p.user;
        let small = |glyph: Option<IconName>, words: &SharedString, color| {
            div()
                .flex()
                .items_center()
                .gap(t.space.s1)
                .text_size(t.text.xs)
                .text_color(color)
                .when_some(glyph, |d, g| {
                    d.child(div().flex_none().child(icon(g).size(px(12.))))
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(streamer::line(words, cx).0),
                )
        };
        let line = p.says();
        let dock = cx.entity().downgrade();
        let join = p.voice.as_ref().filter(|v| v.join).map(|v| {
            let (dock, channel) = (dock.clone(), v.channel);
            div()
                .debug_selector(move || format!("dm-person-join-{i}"))
                .flex_none()
                .child(
                    Button::new(
                        SharedString::from(format!("dm-person-join-{user}")),
                        ButtonKind::Primary,
                        Text::new(Key::DmPeopleJoin),
                    )
                    .small()
                    .on_click(move |_, cx| {
                        cx.stop_propagation();
                        dock.update(cx, |d, cx| d.join_person(channel, cx)).ok();
                    }),
                )
        });
        let session = self.models.read(cx).navigator.read(cx).session();
        let picture = session
            .zip(p.avatar.as_deref())
            .and_then(|(s, a)| avatar_picture(s, a, Spot("dm-person", user.get())));
        // By person: the rows move while somebody comes or goes.
        let id = SharedString::from(format!("dm-person-{user}"));
        play_on_hover(self.people.keys.row(&user, div().id(id), cx), &picture)
            .debug_selector(move || format!("dm-person-{i}"))
            .flex_none()
            .min_h(px(52.))
            .px(t.space.s2)
            .py(t.space.s1)
            .flex()
            .items_center()
            .gap(t.space.s3)
            .rounded(t.radius.sm)
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(move |this, _, _, cx| this.message_person(user, cx)))
            .child(
                Avatar::new(p.name.clone(), px(36.))
                    .picture(picture)
                    .status(p.status, c.bg_secondary),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(t.text.md)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(p.name.clone()),
                    )
                    .children(line.map(|(glyph, words)| small(glyph, &words, c.text_muted)))
                    .when_some(p.voice.as_ref(), |d, v| {
                        d.child(
                            small(Some(IconName::Volume2), &v.name, c.text_positive)
                                .debug_selector(move || format!("dm-person-voice-{i}")),
                        )
                    }),
            )
            .child(self.person_call(i, p, cx))
            .children(join)
            .child(
                div()
                    .debug_selector(move || format!("dm-person-message-{i}"))
                    .flex_none()
                    .child(
                        Button::new(
                            SharedString::from(format!("dm-person-message-{user}")),
                            ButtonKind::Secondary,
                            Text::new(Key::DmMessage),
                        )
                        .small()
                        .on_click(move |_, cx| {
                            cx.stop_propagation();
                            dock.update(cx, |d, cx| d.message_person(user, cx)).ok();
                        }),
                    ),
            )
            .into_any_element()
    }

    /// What an empty list says: nobody was found, nobody fits the chip, or
    /// the list is still to come.
    fn no_people(&self, query: &str, cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        let m = self.models.read(cx);
        let members = m.shown_members().read(cx);
        // A list that came has the viewer at least.
        let came =
            members.session() == m.navigator.read(cx).session() && !members.members().is_empty();
        if !came && super::placeholders::members_to_come(m, cx) {
            return super::placeholders::member_rows(cx).into_any_element();
        }
        let words = if !came {
            Key::MembersNotLoaded
        } else if query.trim().is_empty() {
            self.people_filter.nobody()
        } else {
            Key::MembersSearchEmpty
        };
        div()
            .debug_selector(|| "dm-people-empty".into())
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .p(t.space.s4)
            .text_size(t.text.md)
            .text_color(t.colors.text_muted)
            .child(Text::new(words).resolve())
            .into_any_element()
    }

    /// The rows in view, one stop for Tab.
    fn people_list(&self, rows: Rc<Vec<Person>>, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let people = gpui::list(
            self.people.rows.list(),
            cx.processor(move |this, i: usize, _, cx| {
                let row = rows.get(i).map(|p| {
                    let keys = this.people.keys.clone();
                    keys.parts(&p.user, || this.person_row(i, p, cx))
                });
                div().w_full().children(row).into_any_element()
            }),
        )
        .px(t.space.s2)
        .pb(t.space.s2);
        let people = barred_list(people, &self.people.rows.list(), Bar::List)
            .id("dm-people-list")
            .flex_1()
            .min_h_0();
        self.people.keys.area(people).into_any_element()
    }

    /// The tab's body: chips, search box and rows.
    pub(super) fn people_body(
        &self,
        session: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let Listed { counts, rows } = self.people_listed(session, cx);
        let PeopleList {
            rows: list, keys, ..
        } = &self.people;
        list.sync(rows.iter().map(|p| p.user).collect());
        let stops: Stops<UserId> = rows.iter().enumerate().map(|(i, p)| (p.user, i)).collect();
        keys.begin(&stops, &list.list(), window, cx);
        let chips = PeopleFilter::ALL.into_iter().zip(counts);
        let chips: Vec<_> = chips.map(|(f, n)| self.chip(f, n, cx)).collect();
        let empty = rows.is_empty();
        div()
            .debug_selector(|| "dm-people".into())
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .p(t.space.s2)
                    .flex()
                    .flex_col()
                    .gap(t.space.s2)
                    .child(div().flex().flex_wrap().gap(t.space.s2).children(chips))
                    .child(
                        div().debug_selector(|| "dm-people-search".into()).child(
                            self.people_search
                                .render_search("dm-people-search".into(), cx),
                        ),
                    ),
            )
            .child(if empty {
                self.no_people(&self.people_search.value(cx), cx)
            } else {
                self.people_list(rows, cx)
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(n: i64, name: &str, status: UserStatus) -> Person {
        Person {
            user: UserId::new(n).unwrap(),
            name: SharedString::from(name.to_owned()),
            username: SharedString::from(format!("user{n}")),
            avatar: None,
            status,
            playing: false,
            line: None,
            voice: None,
            called: false,
        }
    }

    fn sample() -> Vec<Person> {
        let mut heron = person(3, "heron", UserStatus::Idle);
        heron.playing = true;
        let mut otter = person(5, "otter", UserStatus::Dnd);
        otter.voice = Some(Voice {
            channel: ChannelId::new(9).unwrap(),
            name: "Lounge".into(),
            join: true,
        });
        vec![
            person(2, "Fox", UserStatus::Online),
            heron,
            person(4, "Lynx", UserStatus::Offline),
            otter,
        ]
    }

    fn names(filter: PeopleFilter, query: &str) -> Vec<String> {
        shown(&sample(), filter, query)
            .iter()
            .map(|p| p.name.to_string())
            .collect()
    }

    #[test]
    fn each_chip_counts_and_lists_its_people() {
        assert_eq!(PeopleFilter::ALL.map(|f| count(&sample(), f)), [3, 4, 1, 1]);
        assert_eq!(names(PeopleFilter::Online, ""), ["Fox", "heron", "otter"]);
        assert_eq!(names(PeopleFilter::All, "").len(), 4);
        assert_eq!(names(PeopleFilter::Voice, ""), ["otter"]);
        assert_eq!(names(PeopleFilter::Playing, ""), ["heron"]);
        assert_eq!(count(&[], PeopleFilter::All), 0);
    }

    #[test]
    fn the_search_takes_both_names_ignoring_case_and_edges() {
        assert_eq!(names(PeopleFilter::All, " LY "), ["Lynx"]);
        assert_eq!(names(PeopleFilter::Online, "ly"), Vec::<String>::new());
        assert_eq!(names(PeopleFilter::All, "USER5"), ["otter"]);
    }
}
