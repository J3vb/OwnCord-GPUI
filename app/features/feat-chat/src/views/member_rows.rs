//! The member list's rows (design UI-13), built only while they are in view.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Window, div,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_services::{Person, Spot, avatar_picture, opens_profile, people_chat, person_menu};
use owncord_ui::components::{MemberRowView, OnJoin, section_label};
use owncord_ui::kit::{TextField, context_menu};
use owncord_ui::scroll_bar::{Bar, barred_list};
use owncord_ui::streamer;
use owncord_ui::theme::parse_hex;
use owncord_ui::{Key as Words, Text, Theme, UserText};
use owncord_viewmodel::member_groups::{GroupKind, MemberGroup};
use owncord_viewmodel::{MemberList, ViewModels};

use super::panels::{group_label, member_line};
use owncord_ui::VirtualRows;

/// A row's identity: a header, or a member under it. Somebody who moves to
/// another group is another row.
#[derive(PartialEq, Eq, Hash)]
struct Key {
    session: Option<SessionId>,
    group: GroupKind,
    member: Option<i64>,
}

/// A group's header, or the group's member at an index.
type Place = (usize, Option<usize>);

/// The groups the rows were made from, and where each row's words are.
type Made = (Arc<[MemberGroup]>, Rc<[Place]>);

pub(crate) struct MemberRows {
    rows: VirtualRows<Key>,
    made: RefCell<Option<Made>>,
    /// The search in the title bar: its field, whether it is open, and the
    /// server it was typed for.
    search: TextField,
    open: bool,
    searched: Option<SessionId>,
    /// What the search found: in which groups, for which words.
    found: RefCell<Option<Found>>,
}

struct Found {
    of: Arc<[MemberGroup]>,
    query: SharedString,
    groups: Arc<[MemberGroup]>,
}

impl MemberRows {
    pub(crate) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            rows: VirtualRows::new(),
            made: RefCell::new(None),
            search: TextField::new(Text::new(Words::MembersSearch), false, window, cx),
            open: false,
            searched: None,
            found: RefCell::new(None),
        }
    }

    pub(crate) fn search(&self) -> &TextField {
        &self.search
    }

    /// Whether the field stands in the title's place.
    pub(crate) fn search_open(&self) -> bool {
        self.open
    }

    pub(crate) fn open_search(&mut self, window: &mut Window, cx: &mut App) {
        self.open = true;
        self.search.focus(window, cx);
    }

    /// The title comes back and the list is whole again.
    pub(crate) fn close_search(&mut self, window: &mut Window, cx: &mut App) {
        self.open = false;
        if !self.search.value(cx).is_empty() {
            self.search.set_value("", window, cx);
        }
    }

    /// Whether the list is the result of a search.
    pub(crate) fn searching(&self, cx: &App) -> bool {
        !self.search.value(cx).trim().is_empty()
    }

    /// Another server's list starts whole.
    pub(crate) fn follow(&mut self, session: SessionId, window: &mut Window, cx: &mut App) {
        if self.searched.replace(session) != Some(session) {
            self.close_search(window, cx);
        }
    }

    /// The groups to show: all of them, or what the search finds.
    fn groups(&self, members: &MemberList, cx: &App) -> Arc<[MemberGroup]> {
        let (all, query) = (members.groups_shared(), self.search.value(cx));
        if let Some(f) = &*self.found.borrow()
            && Arc::ptr_eq(&f.of, all)
            && f.query == query
        {
            return Arc::clone(&f.groups);
        }
        let Some(groups) = members.matching(&query) else {
            return Arc::clone(all);
        };
        *self.found.borrow_mut() = Some(Found {
            of: Arc::clone(all),
            query,
            groups: Arc::clone(&groups),
        });
        groups
    }

    fn sync(&self, members: &MemberList, cx: &App) -> Made {
        let groups = &self.groups(members, cx);
        if let Some((of, places)) = &*self.made.borrow()
            && Arc::ptr_eq(of, groups)
        {
            return (Arc::clone(of), Rc::clone(places));
        }
        let session = members.session();
        let (mut keys, mut places) = (Vec::new(), Vec::new());
        for (g, group) in groups.iter().enumerate() {
            let key = |member| Key {
                session,
                group: group.kind.clone(),
                member,
            };
            keys.push(key(None));
            places.push((g, None));
            for (e, entry) in group.entries.iter().enumerate() {
                if let Some(member) = members.members().get(entry.index) {
                    keys.push(key(Some(member.user.get())));
                    places.push((g, Some(e)));
                }
            }
        }
        self.rows.sync(keys);
        let places: Rc<[Place]> = places.into();
        *self.made.borrow_mut() = Some((Arc::clone(groups), Rc::clone(&places)));
        (Arc::clone(groups), places)
    }

    /// The list, `None` while there is nobody to show.
    pub(crate) fn element(&self, models: &Entity<ViewModels>, cx: &App) -> Option<gpui::Div> {
        let m = models.read(cx);
        let members = m.shown_members();
        let rooms = m.shown_tree().read(cx).voice_places();
        let (groups, places) = self.sync(members.read(cx), cx);
        if places.is_empty() {
            return None;
        }
        let (members, models) = (members.clone(), models.clone());
        let rows = self.rows.element(move |ix, _, cx| {
            let row = places.get(ix).and_then(|&(g, e)| {
                let group = groups.get(g)?;
                let Some(e) = e else {
                    return Some(section_label(group_label(group), cx).into_any_element());
                };
                let entry = group.entries.get(e)?;
                let member = members.read(cx).members().get(entry.index)?;
                Some(member_row(
                    members.read(cx).session(),
                    member,
                    entry.color.as_deref(),
                    rooms.get(&member.user).copied(),
                    models.read(cx),
                    cx,
                ))
            });
            div()
                .debug_selector(move || format!("member-slot-{ix}"))
                .w_full()
                .children(row)
                .into_any_element()
        });
        let rows = rows.pb(Theme::of(cx).space.s2);
        Some(barred_list(rows, &self.rows.list(), Bar::List))
    }
}

fn member_row(
    session: Option<SessionId>,
    member: &owncord_viewmodel::Member,
    color: Option<&str>,
    room: Option<ChannelId>,
    m: &ViewModels,
    cx: &App,
) -> AnyElement {
    let person = session.map(|session| Person {
        session,
        user: member.user,
    });
    let room = room.and_then(|channel| {
        let name = m.shown_tree().read(cx).channel(channel)?.name.to_string();
        let join = person
            .filter(|p| m.may_join_member(p.session, p.user, channel, cx))
            .and(people_chat(cx))
            .map(|chat| -> OnJoin { Rc::new(move |_, cx| chat.join_room(channel, cx)) });
        Some((UserText::new(name), join))
    });
    let (room, join) = room.unzip();
    let row = MemberRowView::new(
        ("member", member.user.get().unsigned_abs()),
        UserText::new(member.name.to_string()),
    )
    .status(member.status())
    .color(Theme::name_color(color.and_then(parse_hex), cx))
    .line(member_line(member).map(|l| streamer::line(&l, cx).0))
    .phone(member.presence.mobile)
    .room(room, join.flatten())
    .on_press(person.map(opens_profile))
    .picture(
        session
            .zip(member.row.avatar.as_deref())
            .and_then(|(s, avatar)| avatar_picture(s, avatar, Spot("member", member.user.get()))),
    );
    let Some(person) = person else {
        return row.into_any_element();
    };
    let user = person.user;
    let row = div()
        .id(("member-menu", user.get().unsigned_abs()))
        .debug_selector(move || format!("member-{user}"))
        .child(row);
    context_menu(row, move |cx| person_menu(person, cx)).into_any_element()
}
