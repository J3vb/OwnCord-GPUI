//! What a moderator does to a member from their profile or menu, each with
//! its own window (UI-118). Who may do what is the caller's to check: the
//! server decides again.

pub(crate) mod act_dialog;
pub(crate) mod ban_dialog;
pub(crate) mod banned;
pub(crate) mod menu;
pub(crate) mod nickname_dialog;

use std::rc::Rc;

use gpui::{App, Entity, SharedString, Task, Window};
use owncord_bridge::ask;
use owncord_client::member_actions::MemberApi;
use owncord_client::moderation::{Act, ActionKind, Answer, ModerationError, VoiceHalf};
use owncord_client::types::{RoleId, SessionId, UserId};
use owncord_ui::{ButtonKind, ConfirmDialog, Key, OverlayHost, Text, Toast, ToastKind};

use crate::MemberActions;
use crate::member::act_dialog::ActDialog;
use crate::questions;

/// Who it is about.
#[derive(Clone, PartialEq, Eq)]
pub struct Member {
    /// The server.
    pub session: SessionId,
    /// The member.
    pub user: UserId,
    /// Their name, as it stands in a sentence.
    pub name: SharedString,
}

/// What a window says when the server refused.
pub(crate) fn refused(e: ModerationError) -> Key {
    use ModerationError as E;
    match e {
        E::Forbidden | E::OwnCase => Key::ModRefusedAct,
        E::Gone => Key::ModRefusedMember,
        E::Invalid => Key::ModRefusedInvalid,
        E::RateLimited => Key::ModRefusedLimit,
        E::Unconfirmed => Key::ModRefusedUnsure,
        _ => Key::ModRefusedFailed,
    }
}

/// Makes a call about a member of `session`; `Failed` when the user is not
/// signed in there.
pub(crate) fn call<T: Send + 'static>(
    actions: &Rc<dyn MemberActions>,
    session: SessionId,
    make: impl for<'a> FnOnce(&'a dyn MemberApi) -> Answer<'a, T> + Send + 'static,
    cx: &mut App,
) -> Task<Result<T, ModerationError>> {
    let Some(api) = actions.members(session, cx) else {
        return Task::ready(Err(ModerationError::Failed));
    };
    ask(
        cx,
        ModerationError::Failed,
        async move { make(&*api).await },
    )
}

/// Shows how `answer` ended.
fn tell(
    answer: Task<Result<(), ModerationError>>,
    done: Text,
    refusal: fn(ModerationError) -> Key,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(()) => Toast::new(ToastKind::Success, done).show(cx),
            Err(e) => Toast::new(ToastKind::Error, Text::new(refusal(e))).show(cx),
        });
    })
    .detach();
}

/// Opens the window that warns `member`.
pub fn ask_warn(
    host: &Entity<OverlayHost>,
    actions: Rc<dyn MemberActions>,
    member: Member,
    window: &mut Window,
    cx: &mut App,
) {
    ask_act(host, actions, member, ActionKind::Warning, window, cx);
}

/// Opens the window that times `member` out.
pub fn ask_time_out(
    host: &Entity<OverlayHost>,
    actions: Rc<dyn MemberActions>,
    member: Member,
    window: &mut Window,
    cx: &mut App,
) {
    ask_act(host, actions, member, ActionKind::Timeout, window, cx);
}

fn ask_act(
    host: &Entity<OverlayHost>,
    actions: Rc<dyn MemberActions>,
    member: Member,
    kind: ActionKind,
    window: &mut Window,
    cx: &mut App,
) {
    let Member {
        session,
        user,
        name,
    } = member;
    let send = Rc::new(move |act, reason, _: &mut Window, cx: &mut App| {
        let answer = call(
            &actions,
            session,
            move |api| match act {
                Act::TimeOut(seconds) => {
                    let sent = api.time_out(user, seconds, reason);
                    Box::pin(async move { sent.await.map(Some) })
                }
                _ => {
                    let sent = api.warn(user, reason);
                    Box::pin(async move { sent.await.map(|()| None) })
                }
            },
            cx,
        );
        cx.spawn(async move |cx| {
            let done = match answer.await {
                Ok(None) => Key::ModDoneWarn,
                Ok(Some(half)) => timed_out(half),
                Err(e) => return Err(Text::new(refused(e))),
            };
            cx.update(|cx| {
                Toast::new(ToastKind::Success, Text::new(done)).show(cx);
            });
            Ok(())
        })
    });
    ActDialog::open(host, kind, name, send, window, cx);
}

/// What a window says once somebody is timed out.
fn timed_out(voice: VoiceHalf) -> Key {
    match voice {
        VoiceHalf::Muted => Key::ModDoneTimeoutVoice,
        VoiceHalf::NotMuted => Key::ModDoneTimeout,
    }
}

/// Times `member` out for `seconds` without a reason, as a length picked in
/// their menu does.
pub(crate) fn time_out_now(
    actions: &Rc<dyn MemberActions>,
    member: &Member,
    seconds: u32,
    cx: &mut App,
) {
    let user = member.user;
    let answer = call(
        actions,
        member.session,
        move |api| api.time_out(user, seconds, String::new()),
        cx,
    );
    cx.spawn(async move |cx| {
        let answer = answer.await;
        cx.update(|cx| match answer {
            Ok(half) => Toast::new(ToastKind::Success, Text::new(timed_out(half))).show(cx),
            Err(e) => Toast::new(ToastKind::Error, Text::new(refused(e))).show(cx),
        });
    })
    .detach();
}

/// Ends the timeout of `member`.
pub fn end_timeout(actions: &Rc<dyn MemberActions>, member: &Member, cx: &mut App) {
    let user = member.user;
    let answer = call(
        actions,
        member.session,
        move |api| api.end_timeout(user),
        cx,
    );
    let refusal = |e| match e {
        ModerationError::Gone => Key::ModRefusedLift,
        e => refused(e),
    };
    tell(answer, Text::new(Key::ModDoneLift), refusal, cx);
}

/// Asks before `member` is signed out on every device.
pub fn ask_sign_out(
    host: &Entity<OverlayHost>,
    actions: Rc<dyn MemberActions>,
    member: Member,
    window: &mut Window,
    cx: &mut App,
) {
    let Member {
        session,
        user,
        name,
    } = member;
    ConfirmDialog::ask(
        host,
        "mod-sign-out",
        questions::sign_out(name),
        ButtonKind::Danger,
        move |_, cx| {
            let answer = call(&actions, session, move |api| api.sign_out(user), cx);
            tell(answer, Text::new(Key::ModDoneKick), refused, cx);
        },
        window,
        cx,
    );
}

/// Lifts the ban of `member`; the answer says whether that worked.
pub fn unban(actions: &Rc<dyn MemberActions>, member: &Member, cx: &mut App) -> Task<bool> {
    let user = member.user;
    let answer = call(actions, member.session, move |api| api.unban(user), cx);
    let done = Text::new(Key::ModUnbanned).arg("name", member.name.clone());
    cx.spawn(async move |cx| {
        let answer = answer.await;
        let (kind, said) = match answer {
            Ok(()) => (ToastKind::Success, done),
            Err(e) => (ToastKind::Error, Text::new(refused(e))),
        };
        cx.update(|cx| {
            Toast::new(kind, said).show(cx);
        });
        answer.is_ok()
    })
}

/// Gives `member` the role `role`, named `name`, or takes it from them.
pub fn set_role(
    actions: &Rc<dyn MemberActions>,
    member: &Member,
    (role, name): (RoleId, SharedString),
    on: bool,
    cx: &mut App,
) {
    let user = member.user;
    let answer = call(
        actions,
        member.session,
        move |api| api.set_role(user, role, on),
        cx,
    );
    let done = if on {
        Key::ModRoleAdded
    } else {
        Key::ModRoleRemoved
    };
    let done = Text::new(done)
        .arg("role", name)
        .arg("name", member.name.clone());
    let refusal = |e| match e {
        // Their only role: everyone keeps one.
        ModerationError::Changed => Key::ModRoleLast,
        ModerationError::Forbidden => Key::ModRoleRefused,
        e => refused(e),
    };
    tell(answer, done, refusal, cx);
}
