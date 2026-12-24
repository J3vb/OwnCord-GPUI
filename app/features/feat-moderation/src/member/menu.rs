//! What a moderator finds in a member's menu and on their profile (UI-118).
//! Only what the server would allow is there; it checks again.

use std::rc::Rc;

use gpui::{App, Entity, Window};
use owncord_client::types::{SessionId, UserId};
use owncord_ui::kit::IconName;
use owncord_ui::{Key, MenuItem, OverlayHost, Text, UserText};
use owncord_viewmodel::{Right, ViewModels, now_unix};

use crate::member::{
    Member, MemberActions, ask_sign_out, ask_time_out, ask_warn, end_timeout, set_role,
};
use crate::parts::both_names;
use crate::{BanDialog, NicknameDialog, ReportDialog};

type Ask = fn(&Entity<OverlayHost>, Rc<dyn MemberActions>, Member, &mut Window, &mut App);

/// Who the menu is about, as the viewer's server lists them now; nobody for
/// the viewer and for somebody who is not on the list.
fn listed<'a>(
    m: &'a ViewModels,
    session: SessionId,
    user: UserId,
    cx: &'a App,
) -> Option<(Member, &'a owncord_viewmodel::Member)> {
    let row = m.members_of(session, cx)?.member(user)?;
    let me = m.servers.read(cx).user(session)?;
    let name = both_names(&row.row.name, &row.row.username);
    let member = Member {
        session,
        user,
        name,
    };
    (me != user).then_some((member, row))
}

/// The entries about `user`; their windows open on `overlay`.
pub fn member_items(
    m: &ViewModels,
    actions: &Rc<dyn MemberActions>,
    overlay: &Entity<OverlayHost>,
    (session, user): (SessionId, UserId),
    cx: &App,
) -> Vec<MenuItem> {
    let Some((member, row)) = listed(m, session, user, cx) else {
        return Vec::new();
    };
    let opens = |label: Key, icon, ask: Ask| {
        let (overlay, actions, member) = (overlay.clone(), Rc::clone(actions), member.clone());
        MenuItem::new(Text::new(label), move |window, cx| {
            ask(&overlay, Rc::clone(&actions), member.clone(), window, cx);
        })
        .icon(icon)
    };
    let mut items = vec![opens(
        Key::MenuReport,
        IconName::Flag,
        |overlay, actions, member, window, cx| {
            let who = (member.user, &*member.name);
            ReportDialog::person(overlay, actions, member.session, who, window, cx);
        },
    )];
    if !m.outranks(session, &row.row.role_ids, cx) {
        return items;
    }
    let rights = m.rights(session, cx);
    if rights.has(Right::MANAGE_NICKNAMES) {
        let now = row.row.display_name.as_deref().map(ToOwned::to_owned);
        let (overlay, actions, member) = (overlay.clone(), Rc::clone(actions), member.clone());
        let nickname = MenuItem::new(Text::new(Key::ModNicknameItem), move |window, cx| {
            let (actions, member) = (Rc::clone(&actions), member.clone());
            NicknameDialog::open(&overlay, actions, member, now.as_deref(), window, cx);
        });
        items.push(nickname.icon(IconName::Pencil));
    }
    if rights.has(Right::MODERATE_MEMBERS) {
        items.push(opens(Key::ModWarn, IconName::TriangleAlert, ask_warn));
        let now = now_unix().saturating_mul(1000);
        let timeouts = m.members_of(session, cx).map_or(&[][..], |l| l.timeouts());
        if timeouts.iter().any(|t| t.user == user && t.active_at(now)) {
            let (actions, member) = (Rc::clone(actions), member.clone());
            let end = MenuItem::new(Text::new(Key::ModLiftTimeout), move |_, cx| {
                end_timeout(&actions, &member, cx);
            });
            items.push(end.icon(IconName::Clock));
        } else {
            items.push(opens(Key::ModTimeOut, IconName::Clock, ask_time_out));
        }
    }
    if rights.has(Right::KICK_MEMBERS) {
        items.push(opens(Key::ModKick, IconName::LogOut, ask_sign_out).danger());
    }
    if rights.has(Right::BAN_MEMBERS) {
        let ban: Ask = if rights.has(Right::MANAGE_MESSAGES) {
            |overlay, actions, member, w, cx| BanDialog::open(overlay, actions, member, true, w, cx)
        } else {
            |overlay, actions, member, w, cx| {
                BanDialog::open(overlay, actions, member, false, w, cx);
            }
        };
        items.push(opens(Key::ModBan, IconName::Ban, ban).danger());
    }
    items
}

/// The roles the viewer may give `user` or take from them, the highest
/// first, ticked when the member has them; none when they may change none.
pub fn role_items(
    m: &ViewModels,
    actions: &Rc<dyn MemberActions>,
    (session, user): (SessionId, UserId),
    cx: &App,
) -> Vec<MenuItem> {
    let Some((member, row)) = listed(m, session, user, cx) else {
        return Vec::new();
    };
    let held = &row.row.role_ids;
    m.changeable_roles(session, held, cx)
        .into_iter()
        .map(|role| {
            let (actions, member) = (Rc::clone(actions), member.clone());
            let (id, on) = (role.id, held.contains(&role.id));
            let name = UserText::new(role.name.to_string());
            let said = name.0.clone();
            MenuItem::user(name, move |_, cx| {
                set_role(&actions, &member, (id, said.clone()), !on, cx);
            })
            .checked(on)
        })
        .collect()
}
