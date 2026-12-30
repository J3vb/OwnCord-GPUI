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
use crate::member::act_dialog::{ActDialog, LENGTHS};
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

/// What a window says when the server refused; `failed` when nothing more is
/// known than that it did not work.
pub(crate) fn refused(e: ModerationError, failed: Key) -> Key {
    use ModerationError as E;
    match e {
        E::Forbidden | E::OwnCase => Key::ModRefusedAct,
        E::Gone => Key::ModRefusedMember,
        E::Invalid => Key::ModRefusedInvalid,
        E::RateLimited => Key::ModRefusedLimit,
        E::Unconfirmed => Key::ModRefusedUnsure,
        _ => failed,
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
    refusal: impl Fn(ModerationError) -> Key + 'static,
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
    let who = name.clone();
    let send = Rc::new(move |act, reason, _: &mut Window, cx: &mut App| {
        let who = who.clone();
        let (done, failed) = match act {
            Act::TimeOut(seconds) => (member_timed_out(who, seconds), Key::ModTimeoutFailed),
            _ => (
                Text::new(Key::ModWarned).arg("username", who),
                Key::ModWarnFailed,
            ),
        };
        let answer = call(
            &actions,
            session,
            move |api| match act {
                Act::TimeOut(seconds) => {
                    let sent = api.time_out(user, seconds, reason);
                    Box::pin(async move { sent.await.map(drop) })
                }
                _ => api.warn(user, reason),
            },
            cx,
        );
        cx.spawn(async move |cx| {
            answer.await.map_err(|e| Text::new(refused(e, failed)))?;
            cx.update(|cx| {
                Toast::new(ToastKind::Success, done).show(cx);
            });
            Ok(())
        })
    });
    ActDialog::open(host, kind, name, send, window, cx);
}

/// What the app says once the member `who` is timed out from their profile or
/// menu.
fn member_timed_out(who: SharedString, seconds: u32) -> Text {
    let picked = LENGTHS.iter().find(|(_, length)| *length == seconds);
    let length = picked.map_or_else(|| length(seconds), |(key, _)| Text::new(*key));
    Text::new(Key::ModTimedOutMember)
        .arg("username", who)
        .arg("length", length.resolve())
}

/// What the page says once somebody is timed out.
pub(crate) fn timed_out(seconds: u32, voice: VoiceHalf) -> Text {
    let done = match voice {
        VoiceHalf::Muted => Key::ModDoneTimeoutVoice,
        VoiceHalf::NotMuted => Key::ModDoneTimeout,
    };
    Text::new(done).arg("length", length(seconds).resolve())
}

/// How long a timeout is, in the largest unit that fits.
fn length(seconds: u32) -> Text {
    let minutes = seconds.div_ceil(60);
    let (n, one, many) = match minutes {
        m if m % 1_440 == 0 => (m / 1_440, Key::ModSpanDay, Key::ModSpanDays),
        m if m % 60 == 0 => (m / 60, Key::ModSpanHour, Key::ModSpanHours),
        m => (m, Key::ModSpanMinute, Key::ModSpanMinutes),
    };
    Text::new(if n == 1 { one } else { many }).arg("count", n.to_string())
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
        move |api| {
            let sent = api.time_out(user, seconds, String::new());
            Box::pin(async move { sent.await.map(drop) })
        },
        cx,
    );
    let done = member_timed_out(member.name.clone(), seconds);
    tell(answer, done, |e| refused(e, Key::ModTimeoutFailed), cx);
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
    let who = member.name.clone();
    cx.spawn(async move |cx| {
        let (kind, said) = match answer.await {
            Ok(()) => (ToastKind::Success, Key::ModTimeoutRemoved),
            // It ended, or somebody else lifted it.
            Err(ModerationError::Gone) => (ToastKind::Info, Key::ModNotTimedOut),
            Err(e) => (ToastKind::Error, refused(e, Key::ModTimeoutEndFailed)),
        };
        cx.update(|cx| Toast::new(kind, Text::new(said).arg("username", who)).show(cx));
    })
    .detach();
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
        questions::sign_out(name.clone()),
        ButtonKind::Danger,
        move |_, cx| {
            let answer = call(&actions, session, move |api| api.sign_out(user), cx);
            let done = Text::new(Key::ModForcedLogout).arg("username", name.clone());
            tell(answer, done, |e| refused(e, Key::ModLogoutFailed), cx);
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
            Err(e) => (ToastKind::Error, Text::new(refused(e, Key::ModUnbanFailed))),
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
    let (done, failed) = if on {
        (Key::ModRoleAdded, Key::ModRoleAddFailed)
    } else {
        (Key::ModRoleRemoved, Key::ModRoleRemoveFailed)
    };
    let done = Text::new(done)
        .arg("role", name)
        .arg("name", member.name.clone());
    let refusal = move |e| match e {
        // Their only role: everyone keeps one.
        ModerationError::Changed => Key::ModRoleLast,
        ModerationError::Forbidden => Key::ModRoleRefused,
        e => refused(e, failed),
    };
    tell(answer, done, refusal, cx);
}
