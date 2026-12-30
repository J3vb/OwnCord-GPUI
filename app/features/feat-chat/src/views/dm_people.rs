//! The Direct panel's "People" tab (design UI-12): the session's members
//! except the viewer and those they blocked, "Online" and "All" with their
//! counts, and a search box. A row or its button opens or creates the DM.
//!
//! Ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/direct-messages/directPeople.ts` and
//! `Client/src/features/people-home/model.ts`.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, ListSizingBehavior,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{SessionId, UserId, UserStatus};
use owncord_services::{Spot, avatar_picture};
use owncord_ui::Avatar;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::play_on_hover;
use owncord_ui::scroll_bar::{Bar, barred_fitting_list};
use owncord_ui::{Button, Key, Stops, Text, Theme, UserText, streamer};
use owncord_viewmodel::{Member, ViewModels};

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
}

impl PeopleFilter {
    const ALL: [Self; 2] = [Self::Online, Self::All];

    fn id(self) -> &'static str {
        match self {
            Self::Online => "dm-people-online",
            Self::All => "dm-people-all",
        }
    }

    fn label(self) -> Key {
        match self {
            Self::Online => Key::DmPeopleOnline,
            Self::All => Key::DmPeopleAll,
        }
    }

    /// What an empty list says.
    fn nobody(self) -> Key {
        match self {
            Self::Online => Key::DmPeopleNoneOnline,
            Self::All => Key::DmPeopleNone,
        }
    }

    fn takes(self, p: &Person) -> bool {
        match self {
            Self::Online => !matches!(p.status, UserStatus::Offline | UserStatus::Invisible),
            Self::All => true,
        }
    }
}

/// One person as the tab lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Person {
    user: UserId,
    name: SharedString,
    username: SharedString,
    avatar: Option<Arc<str>>,
    status: UserStatus,
    /// The custom status, else the game or song with its icon, as sent: the
    /// list is kept while streamer mode comes and goes.
    line: Option<(Option<IconName>, SharedString)>,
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

/// Everybody the member list holds but the viewer and the blocked, in name
/// order. Nobody while it belongs to another session.
fn people(m: &ViewModels, around: &Around, cx: &App) -> Vec<Person> {
    let members = m.shown_members().read(cx);
    if members.session() != Some(around.session) {
        return Vec::new();
    }
    let listed = |user| Some(user) != around.me && around.blocked.binary_search(&user).is_err();
    members
        .members()
        .iter()
        .filter(|x| listed(x.user))
        .map(|x| Person {
            user: x.user,
            name: SharedString::from(Arc::clone(&x.name)),
            username: SharedString::from(Arc::clone(&x.row.username)),
            avatar: x.row.avatar.clone(),
            status: x.status(),
            line: line(x),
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
    /// The line under the name: what they say or do, else their status.
    fn says(&self) -> (Option<IconName>, SharedString) {
        let status = || (None, status_name(self.status));
        self.line.clone().unwrap_or_else(status)
    }
}

impl DirectDock {
    /// What the People tab says under each name (tests).
    pub fn people_lines(&self, cx: &App) -> Vec<String> {
        let session = self.models.read(cx).navigator.read(cx).session();
        let rows = session.map(|s| self.people_listed(s, cx).rows);
        let lines = rows.iter().flat_map(|r| r.iter()).map(Person::says);
        lines
            .map(|(_, words)| streamer::line(&words, cx).0.to_string())
            .collect()
    }

    /// The People tab as shown: the chips' counts and the names listed
    /// (tests).
    pub fn people_view(&self, cx: &App) -> Option<([usize; 2], Vec<String>)> {
        let session = self.models.read(cx).navigator.read(cx).session()?;
        let listed = self.people_listed(session, cx);
        let names = listed.rows.iter().map(|p| p.name.to_string()).collect();
        Some((listed.counts, names))
    }

    /// A click on a row or its button: the client opens (or creates) the DM
    /// and the popup follows when it answers.
    pub(super) fn message_person(&mut self, user: UserId, cx: &mut Context<Self>) {
        let Some(session) = self.models.read(cx).navigator.read(cx).session() else {
            return;
        };
        self.chat.open_dm(session, user, cx);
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
            .h(px(28.))
            .px(px(10.))
            .flex()
            .items_center()
            .rounded_full()
            .border_1()
            .border_color(if on { c.border_control } else { c.border })
            .when(on, |d| d.bg(c.bg_primary))
            .text_size(t.text.sm)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if on { c.header_primary } else { c.text_muted })
            .cursor_pointer()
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

    /// One person: picture, name, status line and the message button.
    fn person_row(&self, i: usize, p: &Person, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let user = p.user;
        let (glyph, words) = p.says();
        let session = self.models.read(cx).navigator.read(cx).session();
        let picture = session
            .zip(p.avatar.as_deref())
            .and_then(|(s, a)| avatar_picture(s, a, Spot("dm-person", user.get())));
        // By person: the rows move while somebody comes or goes.
        let id = SharedString::from(format!("dm-person-{user}"));
        play_on_hover(self.people.keys.row(&user, div().id(id), cx), &picture)
            .debug_selector(move || format!("dm-person-{i}"))
            .flex_none()
            .px(px(6.))
            .py(px(4.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(move |s| s.bg(c.bg_tertiary))
            .on_click(cx.listener(move |this, _, _, cx| this.message_person(user, cx)))
            .child(
                Avatar::new(p.name.clone(), px(32.))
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
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.space.s1)
                            .text_size(t.text.sm)
                            .text_color(c.text_muted)
                            .when_some(glyph, |d, g| {
                                d.child(div().flex_none().child(icon(g).size(px(12.))))
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .child(streamer::line(&words, cx).0),
                            ),
                    ),
            )
            .child(self.message_button(i, p, cx))
            .into_any_element()
    }

    fn message_button(&self, i: usize, p: &Person, cx: &mut Context<Self>) -> AnyElement {
        let (dock, user) = (cx.entity().downgrade(), p.user);
        let name = UserText::new(p.name.to_string()).0;
        div()
            .debug_selector(move || format!("dm-person-message-{i}"))
            .flex_none()
            .child(
                Button::icon(
                    SharedString::from(format!("dm-person-message-{user}")),
                    IconName::MessageSquare,
                    Text::new(Key::DmPeopleMessage).arg("name", name),
                )
                .on_click(move |_, cx| {
                    cx.stop_propagation();
                    dock.update(cx, |d, cx| d.message_person(user, cx)).ok();
                }),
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
        let query = query.trim();
        let words = if !came {
            Text::new(Key::MembersNotLoaded)
        } else if query.is_empty() {
            Text::new(self.people_filter.nobody())
        } else {
            Text::new(Key::DmPeopleNoMatch).arg("query", UserText::new(query.to_owned()).0)
        };
        div()
            .debug_selector(|| "dm-people-empty".into())
            .flex_1()
            .mx(px(4.))
            .my(px(8.))
            .text_color(t.colors.text_muted)
            .child(words.resolve())
            .into_any_element()
    }

    /// The rows in view, one stop for Tab.
    fn people_list(&self, rows: Rc<Vec<Person>>, cx: &mut Context<Self>) -> AnyElement {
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
        .with_sizing_behavior(ListSizingBehavior::Infer);
        let people =
            barred_fitting_list(people, &self.people.rows.list(), Bar::List).id("dm-people-list");
        self.people.keys.area(people).into_any_element()
    }

    /// The tab's body: chips, search box and rows.
    pub(super) fn people_body(
        &self,
        session: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .gap(px(6.))
                    .py(px(2.))
                    .children(chips),
            )
            .child(
                div()
                    .debug_selector(|| "dm-people-search".into())
                    .flex_none()
                    .py(px(4.))
                    .child(
                        self.people_search
                            .render_search("dm-people-search".into(), cx),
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
            line: None,
        }
    }

    fn sample() -> Vec<Person> {
        vec![
            person(2, "Fox", UserStatus::Online),
            person(3, "heron", UserStatus::Idle),
            person(4, "Lynx", UserStatus::Offline),
            person(5, "otter", UserStatus::Dnd),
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
        assert_eq!(PeopleFilter::ALL.map(|f| count(&sample(), f)), [3, 4]);
        assert_eq!(names(PeopleFilter::Online, ""), ["Fox", "heron", "otter"]);
        assert_eq!(names(PeopleFilter::All, "").len(), 4);
        assert_eq!(count(&[], PeopleFilter::All), 0);
    }

    #[test]
    fn the_search_takes_both_names_ignoring_case_and_edges() {
        assert_eq!(names(PeopleFilter::All, " LY "), ["Lynx"]);
        assert_eq!(names(PeopleFilter::Online, "ly"), Vec::<String>::new());
        assert_eq!(names(PeopleFilter::All, "USER5"), ["otter"]);
    }
}
