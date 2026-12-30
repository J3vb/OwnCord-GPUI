//! What a moderator finds in a member's menu and on their profile (UI-118).
//! Only what the server would allow is there; it checks again.

use std::rc::Rc;

use gpui::{App, Entity, Window};
use owncord_client::types::{RoleId, SessionId, UserId};
use owncord_ui::kit::IconName;
use owncord_ui::{Key, MenuItem, OverlayHost, Text, UserText};
use owncord_viewmodel::{Right, ViewModels, now_unix};

use crate::member::act_dialog::LENGTHS;
use crate::member::{
    Member, MemberActions, ask_sign_out, ask_warn, end_timeout, set_role, time_out_now,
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

/// The lengths of a timeout in the menu, as `LENGTHS` has them.
const MENU_LENGTHS: [Key; 6] = [
    Key::MemberTimeout60s,
    Key::MemberTimeout5m,
    Key::MemberTimeout10m,
    Key::MemberTimeout1h,
    Key::MemberTimeout1d,
    Key::MemberTimeout1w,
];

/// The moderation entries about `user`, the harsh ones after a line; their
/// windows open on `overlay`.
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
    if !m.outranks(session, &row.row.role_ids, cx) {
        return Vec::new();
    }
    let opens = |label: Key, icon: Option<IconName>, ask: Ask| {
        let (overlay, actions, member) = (overlay.clone(), Rc::clone(actions), member.clone());
        let item = MenuItem::new(Text::new(label), move |window, cx| {
            ask(&overlay, Rc::clone(&actions), member.clone(), window, cx);
        });
        match icon {
            Some(icon) => item.icon(icon),
            None => item,
        }
    };
    let rights = m.rights(session, cx);
    let mut items = Vec::new();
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
        items.push(opens(Key::ModWarn, None, ask_warn));
        items.push(timeout(m, actions, &member, cx));
    }
    let mut harsh = Vec::new();
    if rights.has(Right::KICK_MEMBERS) {
        let out = opens(Key::MemberForceLogout, Some(IconName::LogOut), ask_sign_out);
        harsh.push(out.danger());
    }
    if rights.has(Right::BAN_MEMBERS) {
        let ban: Ask = if rights.has(Right::MANAGE_MESSAGES) {
            |overlay, actions, member, w, cx| BanDialog::open(overlay, actions, member, true, w, cx)
        } else {
            |overlay, actions, member, w, cx| {
                BanDialog::open(overlay, actions, member, false, w, cx);
            }
        };
        harsh.push(opens(Key::ModBan, Some(IconName::Ban), ban).danger());
    }
    if !items.is_empty() && !harsh.is_empty() {
        items.push(MenuItem::separator());
    }
    items.extend(harsh);
    items
}

/// The lengths to time `member` out for, or the entry that ends the timeout
/// they have.
fn timeout(
    m: &ViewModels,
    actions: &Rc<dyn MemberActions>,
    member: &Member,
    cx: &App,
) -> MenuItem {
    let now = now_unix().saturating_mul(1000);
    let timeouts = (m.members_of(member.session, cx)).map_or(&[][..], |l| l.timeouts());
    if timeouts
        .iter()
        .any(|t| t.user == member.user && t.active_at(now))
    {
        let (actions, member) = (Rc::clone(actions), member.clone());
        let end = MenuItem::new(Text::new(Key::MemberRemoveTimeout), move |_, cx| {
            end_timeout(&actions, &member, cx);
        });
        return end.icon(IconName::Clock);
    }
    let lengths = MENU_LENGTHS.iter().zip(LENGTHS);
    let entries = lengths.map(|(label, (_, seconds))| {
        let (actions, member) = (Rc::clone(actions), member.clone());
        MenuItem::new(Text::new(*label), move |_, cx| {
            time_out_now(&actions, &member, seconds, cx);
        })
    });
    MenuItem::submenu(Text::new(Key::MemberTimeout), entries.collect()).icon(IconName::Clock)
}

/// Opens the window that reports `user`; nothing for somebody who is not on
/// the list.
pub fn report_member(
    models: &Entity<ViewModels>,
    actions: &Rc<dyn MemberActions>,
    overlay: &Entity<OverlayHost>,
    (session, user): (SessionId, UserId),
    window: &mut Window,
    cx: &mut App,
) {
    let Some(member) = listed(models.read(cx), session, user, cx).map(|(member, _)| member) else {
        return;
    };
    let (who, actions) = ((member.user, &*member.name), Rc::clone(actions));
    ReportDialog::person(overlay, actions, session, who, window, cx);
}

/// The roles the viewer may give `user` or take from them, the highest
/// first: each with whether they have it and the entry that changes that.
pub fn role_items(
    m: &ViewModels,
    actions: &Rc<dyn MemberActions>,
    (session, user): (SessionId, UserId),
    cx: &App,
) -> Vec<(RoleId, bool, MenuItem)> {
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
            let item = MenuItem::user(name, move |_, cx| {
                set_role(&actions, &member, (id, said.clone()), !on, cx);
            });
            (id, on, item)
        })
        .collect()
}
