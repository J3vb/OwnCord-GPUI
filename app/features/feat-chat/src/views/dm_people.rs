//! The Direct panel's "People" tab (design UI-12): the session's members
//! except the viewer, with "Online" and "All" chips that carry their
//! counts, a search box, and a "Message" button on each row that opens or
//! creates the DM.

use gpui::{
    AnyElement, App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};
use owncord_client::types::{SessionId, UserId, UserStatus};
use owncord_ui::components::Avatar;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText};
use owncord_viewmodel::{ConnectionBadge, ViewModels};

use super::direct::DirectDock;
use super::panels::member_line;
use super::status_menu::status_name;

/// One person as the tab lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Person {
    pub(super) user: UserId,
    pub(super) name: SharedString,
    pub(super) status: UserStatus,
    /// The custom status or game, else the status' name.
    pub(super) line: SharedString,
    /// This device is in a call with them.
    pub(super) called: bool,
}

impl Person {
    fn online(&self) -> bool {
        !matches!(self.status, UserStatus::Offline | UserStatus::Invisible)
    }
}

/// The members of `session` but the viewer, in name order. Nobody while
/// the member list belongs to another session.
pub(super) fn people(m: &ViewModels, session: SessionId, cx: &App) -> Vec<Person> {
    let members = m.members.read(cx);
    if members.session() != Some(session) {
        return Vec::new();
    }
    let me = m.servers.read(cx).user(session);
    let called = m.voice.read(cx).place().filter(|(s, _)| *s == session);
    let called = called
        .and_then(|(_, dm)| m.direct.read(cx).entry(session, dm))
        .filter(|dm| !dm.row.is_group)
        .and_then(|dm| dm.row.peers.first())
        .map(|p| p.id);
    members
        .members()
        .iter()
        .filter(|x| Some(x.user) != me)
        .map(|x| Person {
            user: x.user,
            name: SharedString::from(x.name.to_string()),
            status: x.status(),
            line: member_line(x).unwrap_or_else(|| status_name(x.status())),
            called: called == Some(x.user),
        })
        .collect()
}

/// How many are online and how many in all.
pub(super) fn counts(people: &[Person]) -> (usize, usize) {
    (people.iter().filter(|p| p.online()).count(), people.len())
}

/// The people the chip and the search show: everyone with `all`, else the
/// online ones, whose name holds `query` (case ignored).
pub(super) fn shown<'a>(people: &'a [Person], all: bool, query: &str) -> Vec<&'a Person> {
    let query = query.trim().to_lowercase();
    people
        .iter()
        .filter(|p| all || p.online())
        .filter(|p| query.is_empty() || p.name.to_lowercase().contains(&query))
        .collect()
}

impl DirectDock {
    /// The People tab as shown: the online and the total count and the
    /// names listed (tests).
    pub fn people_view(&self, cx: &App) -> Option<(usize, usize, Vec<String>)> {
        let m = self.models.read(cx);
        let session = m.navigator.read(cx).session()?;
        let everyone = people(m, session, cx);
        let (online, all) = counts(&everyone);
        let names = shown(&everyone, self.people_all, &self.people_search.value(cx))
            .iter()
            .map(|p| p.name.to_string())
            .collect();
        Some((online, all, names))
    }

    /// "Message" on a row: the client opens (or creates) the DM and the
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
                    // By person: the rows move while somebody comes or goes.
                    SharedString::from(format!("dm-person-call-{user}")),
                    IconName::Phone,
                    Text::new(Key::DmPeopleCall).arg("name", name),
                )
                .disabled(!connected || p.called)
                .on_click(move |_, cx| {
                    cx.stop_propagation();
                    dock.update(cx, |d, cx| d.call_person(user, cx)).ok();
                }),
            )
            .into_any_element()
    }

    /// A chip: "Online 3" or "All 5".
    fn chip(
        &self,
        id: &'static str,
        label: Text,
        on: bool,
        all: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        div()
            .id(id)
            .debug_selector(move || id.into())
            .flex_none()
            .h(px(26.))
            .px(t.space.s3)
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
                this.people_all = all;
                cx.notify();
            }))
            .child(label.resolve())
            .into_any_element()
    }

    /// The tab's body: chips, search box and rows.
    pub(super) fn people_body(&self, everyone: &[Person], cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (online, all) = counts(everyone);
        let query = self.people_search.value(cx);
        let list = shown(everyone, self.people_all, &query);
        let rows: Vec<AnyElement> = list
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let user = p.user;
                div()
                    .id(("dm-person", i))
                    .debug_selector(move || format!("dm-person-{i}"))
                    .flex_none()
                    .h(px(52.))
                    .px(t.space.s2)
                    .flex()
                    .items_center()
                    .gap(t.space.s3)
                    .rounded(t.radius.sm)
                    .hover(move |s| s.bg(c.bg_hover))
                    .child(Avatar::new(p.name.clone(), px(36.)).status(p.status, c.bg_secondary))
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
                                    .truncate()
                                    .text_size(t.text.xs)
                                    .text_color(c.text_muted)
                                    .child(p.line.clone()),
                            ),
                    )
                    .child(self.person_call(i, p, cx))
                    .child(
                        div()
                            .debug_selector(move || format!("dm-person-message-{i}"))
                            .flex_none()
                            .child({
                                let dock = cx.entity().downgrade();
                                Button::new(
                                    SharedString::from(format!("dm-person-message-{user}")),
                                    ButtonKind::Secondary,
                                    Text::new(Key::DmMessage),
                                )
                                .on_click(move |_, cx| {
                                    dock.update(cx, |d, cx| d.message_person(user, cx)).ok();
                                })
                            }),
                    )
                    .into_any_element()
            })
            .collect();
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
                    .child(
                        div()
                            .flex()
                            .gap(t.space.s2)
                            .child(self.chip(
                                "dm-people-online",
                                Text::new(Key::DmPeopleOnline).arg("count", online.to_string()),
                                !self.people_all,
                                false,
                                cx,
                            ))
                            .child(self.chip(
                                "dm-people-all",
                                Text::new(Key::DmPeopleAll).arg("count", all.to_string()),
                                self.people_all,
                                true,
                                cx,
                            )),
                    )
                    .child(
                        div()
                            .debug_selector(|| "dm-people-search".into())
                            .child(self.people_search.render("dm-people-search".into())),
                    ),
            )
            .map(|d| {
                if empty {
                    d.child(
                        div()
                            .debug_selector(|| "dm-people-empty".into())
                            .flex_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(t.text.md)
                            .text_color(c.text_muted)
                            .child(Text::new(Key::DmPeopleEmpty).resolve()),
                    )
                } else {
                    d.child(
                        div()
                            .id("dm-people-list")
                            .flex_1()
                            .min_h_0()
                            .px(t.space.s2)
                            .pb(t.space.s2)
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .children(rows),
                    )
                }
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(n: i64, name: &str, status: UserStatus) -> Person {
        Person {
            user: UserId::new(n).unwrap_or_else(|| unreachable!("positive test id")),
            name: SharedString::from(name.to_owned()),
            status,
            line: SharedString::default(),
            called: false,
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

    #[test]
    fn the_chips_count_online_and_all() {
        assert_eq!(counts(&sample()), (3, 4));
        assert_eq!(counts(&[]), (0, 0));
    }

    #[test]
    fn online_hides_the_offline_and_all_shows_everyone() {
        let p = sample();
        let names = |v: Vec<&Person>| v.iter().map(|p| p.name.to_string()).collect::<Vec<_>>();
        assert_eq!(names(shown(&p, false, "")), ["Fox", "heron", "otter"]);
        assert_eq!(
            names(shown(&p, true, "")),
            ["Fox", "heron", "Lynx", "otter"]
        );
    }

    #[test]
    fn the_search_filters_by_name_ignoring_case_and_edges() {
        let p = sample();
        let names = |v: Vec<&Person>| v.iter().map(|p| p.name.to_string()).collect::<Vec<_>>();
        assert_eq!(names(shown(&p, true, " LY ")), ["Lynx"]);
        assert_eq!(names(shown(&p, false, "ly")), Vec::<String>::new());
        assert_eq!(names(shown(&p, true, "o")), ["Fox", "heron", "otter"]);
    }
}
