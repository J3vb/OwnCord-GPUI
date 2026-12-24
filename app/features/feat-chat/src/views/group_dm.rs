//! Group DM screens (design UI-12, D-133): what the member panel shows, the
//! owner's actions with their confirm dialogs, Leave, Rename and Add People,
//! the menu of a DM's tab and Direct row, and how a refusal is shown. A port
//! of the current client's `GroupDmMemberPanel`, `groupMembers` and
//! `dmContextMenu` (J3vb/OwnCord `Client/src/features/direct-messages/`).
//!
//! Every action is checked here, asked of the client through
//! `ChatActions::dm_action` and checked by the server again. The DM list
//! follows through the deltas, so nothing here writes it.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Entity, EntityId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity,
    Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::DmError;
use owncord_client::types::{ChannelId, PicturePlace, SessionId, UserId, UserStatus};
use owncord_services::{Spot, avatar_picture, change_picture, remove_picture};
use owncord_ui::Avatar;
use owncord_ui::kit::{IconName, MenuItem, context_menu, icon};
use owncord_ui::play_on_hover;
use owncord_ui::{Button, ButtonKind, ConfirmDialog, Key, Text, Theme, Toast, ToastKind, streamer};
use owncord_viewmodel::ViewModels;

use super::group_dialogs::{AddPeopleDialog, RenameDialog};
use super::panels::member_line;
use super::shell::ServerShell;
use crate::DmAction;

/// A group keeps at most this many people, the viewer included.
pub(crate) const MAX_GROUP_MEMBERS: usize = 10;
/// A group's name is at most this many characters.
pub(crate) const MAX_GROUP_NAME_CHARS: usize = 100;

/// One person in the member panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GroupMember {
    pub(crate) user: UserId,
    pub(crate) name: SharedString,
    pub(crate) status: UserStatus,
    pub(crate) avatar: Option<Arc<str>>,
    /// The custom status or game line.
    pub(crate) line: Option<SharedString>,
    pub(crate) owner: bool,
    pub(crate) me: bool,
}

/// What the member panel and the group's dialogs read: the viewer first,
/// then the others in the server's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GroupView {
    pub(crate) session: SessionId,
    pub(crate) channel: ChannelId,
    /// The name the dialogs call the group by: its name, else the members'.
    pub(crate) title: SharedString,
    /// The group's own name, `""` when it has none.
    pub(crate) name: SharedString,
    pub(crate) members: Vec<GroupMember>,
    /// The server reports an owner (a server that does not has no add route).
    pub(crate) has_owner: bool,
    /// The viewer owns the group: Remove and Make Group Owner are offered.
    pub(crate) can_manage: bool,
    /// Add People is offered: an owner is reported and there is room.
    pub(crate) can_add: bool,
    /// How many more people fit.
    pub(crate) slots_left: usize,
}

/// The view of the group DM `channel` of `session`, `None` when it is no
/// open group DM (any more).
pub(crate) fn group_view(
    m: &ViewModels,
    session: SessionId,
    channel: ChannelId,
    cx: &App,
) -> Option<GroupView> {
    let entry = m.direct.read(cx).entry(session, channel)?;
    let row = &entry.row;
    if !row.is_group {
        return None;
    }
    let servers = m.servers.read(cx);
    let me = servers.user(session);
    let list = m.shown_members().read(cx);
    // The member list is fresher than the DM row's copy of a person.
    let live = |user: UserId| {
        (list.session() == Some(session))
            .then(|| list.members().iter().find(|x| x.user == user))
            .flatten()
    };
    let mut members = Vec::with_capacity(row.peers.len() + 1);
    if let Some(me) = me {
        let l = live(me);
        let name = l
            .map(|x| x.name.to_string())
            .or_else(|| {
                servers
                    .entry(session)
                    .and_then(|e| e.user_name.as_ref().map(ToString::to_string))
            })
            .unwrap_or_default();
        members.push(GroupMember {
            user: me,
            name: SharedString::from(name),
            status: l.map_or(UserStatus::Online, owncord_viewmodel::Member::status),
            avatar: l.and_then(|x| x.row.avatar.clone()),
            line: l.and_then(member_line),
            owner: row.owner == Some(me),
            me: true,
        });
    }
    for p in row.peers.iter() {
        let l = live(p.id);
        let own = if p.display_name.is_empty() {
            &p.username
        } else {
            &p.display_name
        };
        members.push(GroupMember {
            user: p.id,
            name: SharedString::from(l.map_or_else(|| own.to_string(), |x| x.name.to_string())),
            status: l.map_or(p.status, owncord_viewmodel::Member::status),
            avatar: l.map_or_else(|| Some(Arc::clone(&p.avatar)), |x| x.row.avatar.clone()),
            line: l.and_then(member_line),
            owner: row.owner == Some(p.id),
            me: false,
        });
    }
    let slots_left = MAX_GROUP_MEMBERS.saturating_sub(row.peers.len() + 1);
    Some(GroupView {
        session,
        channel,
        title: SharedString::from(entry.title.to_string()),
        name: SharedString::from(row.name.to_string()),
        members,
        has_owner: row.owner.is_some(),
        can_manage: me.is_some() && row.owner == me,
        can_add: row.owner.is_some() && slots_left > 0,
        slots_left,
    })
}

/// Runs of white space become one space and the ends go, as the server
/// stores one line of text.
pub(crate) fn collapse_spaces(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The change a refusal belongs to: the words differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    /// Add People.
    Add,
    /// Remove From Group or Make Group Owner.
    Owner,
    /// Rename Group.
    Rename,
    /// Leave Group or Close DM.
    Leave,
    /// The new message picker creating a group.
    Create,
}

/// The words of a refusal, as the current client's `groupActionErrorText`.
pub(crate) fn group_error(err: DmError, op: Op) -> Key {
    match (err, op) {
        (_, Op::Leave) => Key::DmLeaveFailed,
        (DmError::RateLimited, _) => Key::ErrorRateLimited,
        (_, Op::Rename) => Key::DmRenameFailed,
        (DmError::Refused, Op::Create) => Key::DmGroupRefused,
        (_, Op::Create) => Key::DmCreateGroupFailed,
        (DmError::Full, _) => Key::GroupErrFull,
        (DmError::TimedOut, _) => Key::GroupErrTimedOut,
        (DmError::Refused, Op::Add) => Key::GroupErrCantAdd,
        (DmError::Refused, _) => Key::GroupErrNotOwner,
        (DmError::NotFound, Op::Add) => Key::GroupErrCantAddMissing,
        (DmError::NotFound, _) => Key::GroupErrNotInGroup,
        _ => Key::GroupErrGeneric,
    }
}

/// The group dialog that is open, and what keeps it valid. When the DM list
/// no longer says so, the dialog closes and nothing is sent (the current
/// client's `stillCanManage`, applied as the list changes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Guard {
    session: SessionId,
    channel: ChannelId,
    /// An owner's action on this member: the viewer must still own the
    /// group and the member still be in it.
    target: Option<UserId>,
    /// The dialog's view: only that one is closed.
    dialog: EntityId,
}

/// The shell's state for the group screens.
#[derive(Default)]
pub(crate) struct GroupState {
    guard: Option<Guard>,
    rename: Option<WeakEntity<RenameDialog>>,
    add: Option<WeakEntity<AddPeopleDialog>>,
    /// The new message picker (D-134).
    pub(super) picker: Option<WeakEntity<super::new_message::NewMessageDialog>>,
}

impl ServerShell {
    /// The group the main pane shows, `None` for a channel or a 1:1 DM.
    pub(crate) fn open_group(&self, cx: &App) -> Option<GroupView> {
        let open = self.open.as_ref()?;
        group_view(self.models.read(cx), open.session, open.channel, cx)
    }

    /// The member panel's people as (name, is the owner), `None` when the
    /// main pane shows no group (tests).
    pub fn group_panel_members(&self, cx: &App) -> Option<Vec<(String, bool)>> {
        let v = self.open_group(cx)?;
        Some(
            v.members
                .iter()
                .map(|m| (m.name.to_string(), m.owner))
                .collect(),
        )
    }

    /// What a row the server wrote from its kind says in the main pane's
    /// session, `None` for a message (tests).
    pub fn kind_row_text(
        &self,
        row: &owncord_client::types::MessageRow,
        cx: &App,
    ) -> Option<String> {
        let open = self.open.as_ref()?;
        super::messages::kind_line(row, &self.models, open.session, cx).map(|l| l.text.to_string())
    }

    /// The Rename dialog's field text and refusal while it is open (tests).
    pub fn rename_dialog(&self, cx: &App) -> Option<(String, Option<String>)> {
        let d = self.group.rename.as_ref()?.upgrade()?;
        let d = d.read(cx);
        Some((d.value(cx).to_string(), d.error().map(|e| e.to_string())))
    }

    /// Whether the Rename dialog's field has the focus (tests).
    pub fn rename_field_focused(&self, window: &Window, cx: &App) -> Option<bool> {
        let d = self.group.rename.as_ref()?.upgrade()?;
        Some(d.read(cx).field_focused(window, cx))
    }

    /// The Add People dialog's list, picks and refusal while it is open
    /// (tests).
    pub fn add_people_dialog(
        &self,
        cx: &App,
    ) -> Option<(Vec<String>, Vec<UserId>, Option<String>)> {
        let d = self.group.add.as_ref()?.upgrade()?;
        let d = d.read(cx);
        Some((d.listed(cx), d.picked(cx), d.error().map(|e| e.to_string())))
    }

    /// Whether `channel` is an open group DM of `session` (a dialog asks
    /// before it sends).
    pub(crate) fn group_is_open(&self, session: SessionId, channel: ChannelId, cx: &App) -> bool {
        self.session(cx) == Some(session)
            && group_view(self.models.read(cx), session, channel, cx).is_some()
    }

    /// Whether what `guard` was opened for still holds.
    fn guard_holds(&self, guard: Guard, cx: &App) -> bool {
        if self.session(cx) != Some(guard.session) {
            return false;
        }
        let Some(view) = group_view(self.models.read(cx), guard.session, guard.channel, cx) else {
            return false;
        };
        guard.target.is_none_or(|target| {
            view.can_manage && view.members.iter().any(|m| m.user == target && !m.me)
        })
    }

    /// Closes the open group dialog when the group closed, or the viewer
    /// stopped owning it, or its member left (the DM list changed under it).
    pub(crate) fn drop_stale_group_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(guard) = self.group.guard else {
            return;
        };
        if self.overlay.read(cx).depth() == 0 {
            self.group.guard = None;
            return;
        }
        if !self.guard_holds(guard, cx) {
            self.overlay
                .update(cx, |o, cx| o.close_view(guard.dialog, cx));
            self.group.guard = None;
        }
    }

    // ---- the owner's actions ---------------------------------------------

    /// The menu of `user` in the member panel: Make Group Owner and Remove
    /// From Group, only for the owner and only on another member.
    pub fn group_member_menu(
        &self,
        shell: &WeakEntity<Self>,
        user: UserId,
        cx: &App,
    ) -> Vec<MenuItem> {
        let Some(view) = self.open_group(cx) else {
            return Vec::new();
        };
        if !view.can_manage || !view.members.iter().any(|m| m.user == user && !m.me) {
            return Vec::new();
        }
        let channel = view.channel;
        let (make, remove) = (shell.clone(), shell.clone());
        vec![
            MenuItem::new(Text::new(Key::GroupMakeOwner), move |window, cx| {
                drop(make.update(cx, |s, cx| s.ask_make_owner(channel, user, window, cx)));
            }),
            MenuItem::new(Text::new(Key::GroupRemoveMember), move |window, cx| {
                drop(remove.update(cx, |s, cx| s.ask_remove_member(channel, user, window, cx)));
            })
            .danger(),
        ]
    }

    /// The viewer's session and the group `channel`'s view when the viewer
    /// owns it and `user` is another of its members: what an owner's action
    /// checks, before it asks and again before it sends.
    fn owner_view(&self, channel: ChannelId, user: UserId, cx: &App) -> Option<GroupView> {
        let session = self.session(cx)?;
        group_view(self.models.read(cx), session, channel, cx)
            .filter(|v| v.can_manage && v.members.iter().any(|m| m.user == user && !m.me))
    }

    /// Asks before removing `user` from the group `channel` (the dialog of
    /// the current client: Cancel first and focused).
    pub fn ask_remove_member(
        &mut self,
        channel: ChannelId,
        user: UserId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.owner_view(channel, user, cx) else {
            return;
        };
        let name = view
            .members
            .iter()
            .find(|m| m.user == user)
            .map(|m| m.name.clone())
            .unwrap_or_default();
        let shell = cx.entity().downgrade();
        let dialog = ConfirmDialog::ask(
            &self.overlay,
            "group-remove",
            Text::new(Key::GroupRemoveTitle).arg("name", name.clone()),
            vec![
                Text::new(Key::GroupRemoveBody)
                    .arg("name", name)
                    .arg("group", view.title.clone()),
            ],
            Text::new(Key::GroupRemoveConfirm),
            ButtonKind::Danger,
            move |_, cx| {
                drop(shell.update(cx, |s, cx| {
                    s.owner_send(
                        channel,
                        user,
                        |channel, user| DmAction::RemoveMember { channel, user },
                        cx,
                    );
                }));
            },
            window,
            cx,
        );
        self.group.guard = Some(Guard {
            session: view.session,
            channel,
            target: Some(user),
            dialog: dialog.entity_id(),
        });
    }

    /// Asks before handing the group `channel` to `user`.
    pub fn ask_make_owner(
        &mut self,
        channel: ChannelId,
        user: UserId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.owner_view(channel, user, cx) else {
            return;
        };
        let name = view
            .members
            .iter()
            .find(|m| m.user == user)
            .map(|m| m.name.clone())
            .unwrap_or_default();
        let shell = cx.entity().downgrade();
        let dialog = ConfirmDialog::ask(
            &self.overlay,
            "group-owner",
            Text::new(Key::GroupOwnerTitle).arg("name", name.clone()),
            vec![Text::new(Key::GroupOwnerBody).arg("name", name)],
            Text::new(Key::GroupOwnerConfirm),
            ButtonKind::Primary,
            move |_, cx| {
                drop(shell.update(cx, |s, cx| {
                    s.owner_send(
                        channel,
                        user,
                        |channel, user| DmAction::TransferOwner { channel, user },
                        cx,
                    );
                }));
            },
            window,
            cx,
        );
        self.group.guard = Some(Guard {
            session: view.session,
            channel,
            target: Some(user),
            dialog: dialog.entity_id(),
        });
    }

    /// The confirm's last look before it sends: still the owner of the same
    /// group, the member still in it. A refusal shows as a toast.
    fn owner_send(
        &mut self,
        channel: ChannelId,
        user: UserId,
        action: impl FnOnce(ChannelId, UserId) -> DmAction,
        cx: &mut Context<Self>,
    ) {
        self.group.guard = None;
        let Some(view) = self.owner_view(channel, user, cx) else {
            return;
        };
        self.send_with_toast(view.session, action(channel, user), Op::Owner, cx);
    }

    /// Sends `action`; a refusal, which has no dialog to show it in, becomes
    /// a toast.
    fn send_with_toast(
        &mut self,
        session: SessionId,
        action: DmAction,
        op: Op,
        cx: &mut Context<Self>,
    ) {
        let navigator = self.models.read(cx).navigator.clone();
        let closing = match action {
            DmAction::Close { channel } => Some(channel),
            _ => None,
        };
        self.chat.dm_action(
            session,
            action,
            Box::new(move |result, cx| {
                if let (Some(channel), Err(_)) = (closing, &result) {
                    navigator.update(cx, |n, _| n.end_closing(session, channel));
                }
                // An answer for a server that is no longer on screen says
                // nothing here.
                if let Err(e) = result
                    && navigator.read(cx).session() == Some(session)
                {
                    Toast::new(ToastKind::Error, Text::new(group_error(e, op))).show(cx);
                }
            }),
            cx,
        );
        cx.notify();
    }

    // ---- leave, close, rename, add ---------------------------------------

    /// Leave Group: asks first (the dialog of the current client); a 1:1 DM
    /// has nothing to ask and closes at once.
    pub fn ask_leave(&mut self, channel: ChannelId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session(cx) else {
            return;
        };
        let Some(view) = group_view(self.models.read(cx), session, channel, cx) else {
            // A 1:1 DM has nothing to ask; a DM that closed has nothing to do.
            if self.models.read(cx).direct.read(cx).is_dm(session, channel) {
                self.close_dm(channel, cx);
            }
            return;
        };
        let body = if view.has_owner {
            Key::DmLeaveBodyRejoin
        } else {
            Key::DmLeaveBody
        };
        let shell = cx.entity().downgrade();
        let dialog = ConfirmDialog::ask(
            &self.overlay,
            "dm-leave",
            Text::new(Key::DmLeaveTitle),
            vec![Text::new(body).arg("name", view.title.clone())],
            Text::new(Key::DmLeaveGroup),
            ButtonKind::Danger,
            move |_, cx| {
                drop(shell.update(cx, |s, cx| {
                    s.group.guard = None;
                    // The group may have closed while the dialog was open.
                    if s.group_is_open(session, channel, cx) {
                        s.close_dm(channel, cx);
                    }
                }));
            },
            window,
            cx,
        );
        self.group.guard = Some(Guard {
            session,
            channel,
            target: None,
            dialog: dialog.entity_id(),
        });
    }

    /// Closes a 1:1 DM or leaves a group `channel`, without asking.
    pub fn close_dm(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        let Some(session) = self.session(cx) else {
            return;
        };
        self.models.read(cx).navigator.clone().update(cx, |n, _| {
            n.begin_closing(session, channel);
        });
        self.send_with_toast(session, DmAction::Close { channel }, Op::Leave, cx);
    }

    /// Rename Group: the dialog with the group's name in its field.
    pub fn open_rename(&mut self, channel: ChannelId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.session(cx) else {
            return;
        };
        let Some(view) = group_view(self.models.read(cx), session, channel, cx) else {
            return;
        };
        let me = cx.entity().downgrade();
        let dialog = RenameDialog::open(self, me, session, channel, &view.name, window, cx);
        self.group.rename = Some(dialog.downgrade());
        self.group.guard = Some(Guard {
            session,
            channel,
            target: None,
            dialog: dialog.entity_id(),
        });
    }

    /// Add People: the picker of the main pane's group.
    pub fn open_add_people(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.open_group(cx).filter(|v| v.can_add) else {
            return;
        };
        let dialog = AddPeopleDialog::open(self, view.session, view.channel, window, cx);
        self.group.add = Some(dialog.downgrade());
        self.group.guard = Some(Guard {
            session: view.session,
            channel: view.channel,
            target: None,
            dialog: dialog.entity_id(),
        });
    }
}

/// Runs `act` while `session` is still the server on screen: a menu can stay
/// open while a notice brings another one, where the same number is another
/// chat.
fn on_server(
    shell: &WeakEntity<ServerShell>,
    session: SessionId,
    cx: &mut App,
    act: impl FnOnce(&mut ServerShell, &mut Context<ServerShell>),
) {
    let acted = shell.update(cx, |s, cx| {
        if s.session(cx) == Some(session) {
            act(s, cx);
        }
    });
    drop(acted);
}

/// The menu of a DM's tab and its row in the Direct panel's Chats list: for
/// a group Rename Group, its icon and Leave Group, for a 1:1 DM Close DM. The current
/// client's other entries come with their features.
pub(crate) fn dm_menu_items(
    models: &Entity<ViewModels>,
    shell: &WeakEntity<ServerShell>,
    channel: ChannelId,
    cx: &App,
) -> Vec<MenuItem> {
    let m = models.read(cx);
    let Some(session) = m.navigator.read(cx).session() else {
        return Vec::new();
    };
    let Some(entry) = m.direct.read(cx).entry(session, channel) else {
        return Vec::new();
    };
    let source = shell.read_with(cx, |s, _| s.menu_source(session));
    let shared = source.map(|s| s.dm(channel, cx)).unwrap_or_default();
    let rest = if entry.row.is_group {
        let (rename, leave) = (shell.clone(), shell.clone());
        let mut items = vec![MenuItem::new(
            Text::new(Key::DmRenameGroup),
            move |window, cx| {
                on_server(&rename, session, cx, |s, cx| {
                    s.open_rename(channel, window, cx);
                });
            },
        )];
        items.extend(icon_items(shell, session, &entry.row));
        items.push(
            MenuItem::new(Text::new(Key::DmLeaveGroup), move |window, cx| {
                on_server(&leave, session, cx, |s, cx| {
                    s.ask_leave(channel, window, cx);
                });
            })
            .danger(),
        );
        items
    } else {
        let close = shell.clone();
        vec![
            MenuItem::new(Text::new(Key::DmCloseDm), move |_, cx| {
                on_server(&close, session, cx, |s, cx| s.close_dm(channel, cx));
            })
            .danger(),
        ]
    };
    shared.into_iter().chain(rest).collect()
}

/// Change Group Icon and, with one, Remove Group Icon: any member may, on a server that
/// names a group's owner (an older one has no icons).
fn icon_items(
    shell: &WeakEntity<ServerShell>,
    session: SessionId,
    row: &owncord_client::types::DmRow,
) -> Vec<MenuItem> {
    if row.owner.is_none() {
        return Vec::new();
    }
    let (place, shell) = (PicturePlace::GroupIcon(row.id.get()), shell.clone());
    let mut items = vec![MenuItem::new(
        Text::new(Key::DmChangeIcon),
        move |window, cx| {
            drop(shell.update(cx, |s, cx| {
                change_picture(&s.overlay, session, place, window, cx);
            }));
        },
    )];
    if !row.icon.is_empty() {
        items.push(MenuItem::new(Text::new(Key::DmRemoveIcon), move |_, cx| {
            remove_picture(session, place, cx)
        }));
    }
    items
}

impl super::direct::DirectDock {
    /// The menu of the DM `channel` as its tab and Direct row show it
    /// (tests).
    pub fn dm_menu(&self, channel: ChannelId, cx: &App) -> Vec<MenuItem> {
        dm_menu_items(&self.models, &self.shell, channel, cx)
    }
}

// ---- the member panel ----------------------------------------------------

/// The right panel while the main pane shows a group DM: its members (the
/// viewer first, a crown on the owner, presence) and Add People. The owner
/// gets a menu on every other member (right click or the "…" button).
pub(crate) fn group_panel(view: &GroupView, cx: &mut Context<ServerShell>) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let me = cx.entity().downgrade();
    let rows: Vec<AnyElement> =
        view.members
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let user = m.user;
                let label = if m.me {
                    Text::new(Key::GroupSelf)
                        .arg("name", m.name.clone())
                        .resolve()
                } else {
                    m.name.clone()
                };
                let actions = (view.can_manage && !m.me).then(|| {
                    let shell = me.clone();
                    let button = Button::icon(
                        ("group-member-actions", i),
                        IconName::Ellipsis,
                        Text::new(Key::GroupMoreActions).arg("name", m.name.clone()),
                    )
                    .small()
                    .with_menu_from(move |cx| {
                        shell
                            .upgrade()
                            .map(|s| s.read(cx).group_member_menu(&shell, user, cx))
                            .unwrap_or_default()
                    });
                    div()
                        .debug_selector(move || format!("group-member-actions-{}", user.get()))
                        .flex_none()
                        .child(button)
                });
                let picture = m.avatar.as_deref().and_then(|a| {
                    avatar_picture(view.session, a, Spot("group-member", user.get()))
                });
                let row = play_on_hover(div().id(("group-member", i)), &picture)
                    .debug_selector(move || format!("group-member-{}", user.get()))
                    .mx(t.space.s2)
                    .px(t.space.s2)
                    .py(px(6.))
                    .rounded(t.radius.sm)
                    .flex()
                    .items_center()
                    .gap(t.space.s3)
                    .text_size(t.text.lg)
                    .hover(move |s| s.bg(c.bg_hover))
                    .child(
                        div().flex_none().child(
                            Avatar::new(m.name.clone(), px(32.))
                                .picture(picture)
                                .status(m.status, c.bg_secondary),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(t.space.s1)
                                    .child(div().truncate().text_color(c.text_normal).child(label))
                                    .when(m.owner, |d| {
                                        d.child(
                                            div()
                                                .id(("group-owner", i))
                                                .debug_selector(move || {
                                                    format!("group-owner-{}", user.get())
                                                })
                                                .flex_none()
                                                .text_color(c.text_warning)
                                                .tooltip(owncord_ui::kit::tooltip(
                                                    Text::new(Key::GroupOwnerBadge).resolve(),
                                                ))
                                                .child(icon(IconName::Crown).size(px(14.))),
                                        )
                                    }),
                            )
                            .when_some(m.line.clone(), |d, line| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(t.text.sm)
                                        .text_color(c.text_muted)
                                        .child(streamer::line(&line, cx).0),
                                )
                            }),
                    )
                    .children(actions);
                if view.can_manage && !m.me {
                    let shell = me.clone();
                    context_menu(row, move |cx| {
                        shell
                            .upgrade()
                            .map(|s| s.read(cx).group_member_menu(&shell, user, cx))
                            .unwrap_or_default()
                    })
                    .into_any_element()
                } else {
                    row.into_any_element()
                }
            })
            .collect();
    let add = view.can_add.then(|| {
        let shell = me.clone();
        div().debug_selector(|| "group-add-people".into()).child(
            Button::new(
                "group-add-people",
                ButtonKind::Secondary,
                Text::new(Key::GroupAddPeople),
            )
            .small()
            .on_click(move |window, cx| {
                drop(shell.update(cx, |s, cx| s.open_add_people(window, cx)));
            }),
        )
    });
    div()
        .id("member-list")
        .debug_selector(|| "member-list".into())
        .w(t.layout.member_list_width)
        .flex_none()
        .rounded(t.radius.lg)
        .bg(c.bg_secondary)
        .border_1()
        .border_color(c.border)
        .overflow_y_scroll()
        .pb(t.space.s2)
        .child(
            div()
                .debug_selector(|| "group-panel".into())
                .px(t.space.s4)
                .pt(t.space.s4)
                .pb(t.space.s2)
                .flex()
                .items_center()
                .justify_between()
                .gap(t.space.s2)
                .child(
                    div()
                        .debug_selector(|| "group-member-count".into())
                        .text_size(t.text.xs)
                        .font_weight(FontWeight::BOLD)
                        .text_color(c.text_faint)
                        .child(
                            Text::new(Key::GroupMembersHeading)
                                .arg("count", view.members.len().to_string())
                                .resolve(),
                        ),
                )
                .children(add),
        )
        .children(rows)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_trimmed_line() {
        assert_eq!(
            collapse_spaces("  Trip \t to\n the  lake "),
            "Trip to the lake"
        );
        assert_eq!(collapse_spaces("   "), "");
    }

    #[test]
    fn a_refusal_has_the_words_of_its_change() {
        assert_eq!(group_error(DmError::Refused, Op::Add), Key::GroupErrCantAdd);
        assert_eq!(
            group_error(DmError::Refused, Op::Owner),
            Key::GroupErrNotOwner
        );
        assert_eq!(
            group_error(DmError::NotFound, Op::Add),
            Key::GroupErrCantAddMissing
        );
        assert_eq!(
            group_error(DmError::NotFound, Op::Owner),
            Key::GroupErrNotInGroup
        );
        assert_eq!(group_error(DmError::Full, Op::Add), Key::GroupErrFull);
        assert_eq!(
            group_error(DmError::TimedOut, Op::Owner),
            Key::GroupErrTimedOut
        );
        assert_eq!(
            group_error(DmError::RateLimited, Op::Add),
            Key::ErrorRateLimited
        );
        assert_eq!(group_error(DmError::Failed, Op::Add), Key::GroupErrGeneric);
        assert_eq!(
            group_error(DmError::Rejected, Op::Owner),
            Key::GroupErrGeneric
        );
        assert_eq!(
            group_error(DmError::Refused, Op::Rename),
            Key::DmRenameFailed
        );
        assert_eq!(group_error(DmError::Refused, Op::Leave), Key::DmLeaveFailed);
    }
}
