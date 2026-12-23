//! The member list's rows (design UI-13), built only while they are in view.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    div, list,
};
use owncord_client::types::SessionId;
use owncord_services::{Person, Spot, avatar_picture, opens_profile, person_menu};
use owncord_ui::components::{MemberRowView, section_label};
use owncord_ui::kit::context_menu;
use owncord_ui::theme::parse_hex;
use owncord_ui::{Theme, UserText};
use owncord_viewmodel::MemberList;
use owncord_viewmodel::member_groups::{GroupKind, MemberGroup};

use super::panels::{group_label, member_line};
use super::virtual_rows::VirtualRows;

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
}

impl MemberRows {
    pub(crate) fn new() -> Self {
        Self {
            rows: VirtualRows::new(),
            made: RefCell::new(None),
        }
    }

    fn sync(&self, members: &MemberList) -> Made {
        let groups = members.groups_shared();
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
    pub(crate) fn element(
        &self,
        members: &Entity<MemberList>,
        in_voice: std::collections::HashSet<owncord_client::types::UserId>,
        cx: &App,
    ) -> Option<gpui::List> {
        let (groups, places) = self.sync(members.read(cx));
        if places.is_empty() {
            return None;
        }
        let members = members.clone();
        Some(list(self.rows.list(), move |ix, _, cx| {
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
                    in_voice.contains(&member.user),
                    cx,
                ))
            });
            div()
                .debug_selector(move || format!("member-slot-{ix}"))
                .w_full()
                .children(row)
                .into_any_element()
        }))
    }
}

fn member_row(
    session: Option<SessionId>,
    member: &owncord_viewmodel::Member,
    color: Option<&str>,
    in_voice: bool,
    cx: &App,
) -> AnyElement {
    let person = session.map(|session| Person {
        session,
        user: member.user,
    });
    let row = MemberRowView::new(
        ("member", member.user.get().unsigned_abs()),
        UserText::new(member.name.to_string()),
    )
    .status(member.status())
    .color(Theme::name_color(color.and_then(parse_hex), cx))
    .line(member_line(member))
    .in_voice(in_voice)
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
