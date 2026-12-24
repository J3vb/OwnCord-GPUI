//! The window that bans a member: how long, what of their messages goes, and
//! why.
//!
//! The ban and the deletion are one request, and the server may stop deleting
//! early. Retry then sends the very same request, which only goes on
//! deleting; so nothing in the window changes until that worked, or until the
//! server would take it for a new ban ([`BAN_RETRY`]).

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, WeakEntity, Window,
    div, prelude::FluentBuilder as _,
};
use owncord_client::member_actions::{BAN_RETRY, Ban, MAX_BAN_REASON_CHARS, Purge};
use owncord_client::moderation::ModerationError;
use owncord_ui::dialog::{
    ActButton, buttons_of_act, close_later, error_line, frame, help, present_form,
};
use owncord_ui::moderation_words::plain_line;
use owncord_ui::{
    Button, ButtonKind, FieldEvent, Key, MenuItem, OverlayHost, Text, TextField, Theme, Toast,
    ToastKind,
};

use crate::MemberActions;
use crate::StandingActions;
use crate::actions::ask;
use crate::member::{Member, refused};
use crate::parts::{OnPick, chips, field_label};

/// The lengths to pick from, in hours.
const LENGTHS: [(Key, Option<u32>); 5] = [
    (Key::ModBanForever, None),
    (Key::ModBan1h, Some(1)),
    (Key::ModBan1d, Some(24)),
    (Key::ModBan7d, Some(24 * 7)),
    (Key::ModBan30d, Some(24 * 30)),
];

/// What can be deleted along with it, in seconds back.
const DELETE: [(Key, u32); 7] = [
    (Key::ModBanKeep, 0),
    (Key::ModBanDelete1h, 3_600),
    (Key::ModBanDelete6h, 6 * 3_600),
    (Key::ModBanDelete12h, 12 * 3_600),
    (Key::ModBanDelete24h, 24 * 3_600),
    (Key::ModBanDelete3d, 3 * 86_400),
    (Key::ModBanDelete7d, 7 * 86_400),
];

/// The window.
pub struct BanDialog {
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    actions: Rc<dyn MemberActions>,
    member: Member,
    length: usize,
    /// The place in [`DELETE`]; `None` for a user who may delete nothing.
    delete: Option<usize>,
    reason: TextField,
    /// Where Enter in the reason goes.
    act: ActButton,
    busy: bool,
    /// What Retry sends again, and when that ends.
    pending: Option<(Ban, Task<()>)>,
    /// When the ban that Retry sends again went out first: the server counts
    /// from there.
    since: Option<Instant>,
    /// The server answered that the ban stands.
    banned: bool,
    /// Messages deleted so far; `None` once an answer was lost, and with it
    /// how many.
    deleted: Option<u64>,
    error: Option<Text>,
    _subscriptions: [Subscription; 2],
}

impl BanDialog {
    /// Opens the window on `host`; `deletes` when the user may delete the
    /// messages of others.
    pub fn open(
        host: &Entity<OverlayHost>,
        actions: Rc<dyn MemberActions>,
        member: Member,
        deletes: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let reason = TextField::new(Text::new(Key::ModReasonOptional), false, window, cx);
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let _subscriptions = [
                reason.subscribe(window, cx, |this: &mut Self, ev, window, cx| match ev {
                    FieldEvent::Submit => this.act.enter(window, cx),
                    FieldEvent::Changed => {
                        if this.pending.is_none() && this.error.take().is_some() {
                            cx.notify();
                        }
                    }
                }),
                cx.on_release(|this: &mut Self, cx| this.closed(cx)),
            ];
            Self {
                host: host.downgrade(),
                window: handle,
                actions,
                member,
                length: 0,
                delete: deletes.then_some(0),
                reason,
                act: ActButton::new(cx),
                busy: false,
                pending: None,
                since: None,
                banned: false,
                deleted: Some(0),
                error: None,
                _subscriptions,
            }
        });
        present_form(host, &dialog, window, cx);
        dialog.update(cx, |d, cx| d.reason.focus(window, cx));
    }

    fn filled(&self, cx: &App) -> Result<Ban, Text> {
        let reason = plain_line(&self.reason.value(cx));
        if reason.chars().count() > MAX_BAN_REASON_CHARS {
            return Err(Text::new(Key::ModTooLong).arg("max", MAX_BAN_REASON_CHARS.to_string()));
        }
        Ok(Ban {
            reason,
            hours: LENGTHS[self.length].1,
            delete_seconds: self.delete.map_or(0, |at| DELETE[at].1),
        })
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        cx.notify();
        let ban = match &self.pending {
            Some((same, _)) => Ok(same.clone()),
            None => self.filled(cx),
        };
        let ban = match ban {
            Ok(ban) => ban,
            Err(why) => {
                self.error = Some(why);
                return;
            }
        };
        let Some(api) = self.actions.members(self.member.session, cx) else {
            self.error = Some(Text::new(Key::ModRefusedFailed));
            return;
        };
        if self.pending.is_none() {
            self.since = Some(cx.background_executor().now());
            self.deleted = Some(0);
        }
        self.set_busy(true, cx);
        self.error = None;
        let (user, sent) = (self.member.user, ban.clone());
        let actions: &dyn StandingActions = &*self.actions;
        let answer = ask(actions, async move { api.ban(user, sent).await }, cx);
        // Held by the task: the answer is told also when the window went with
        // its server.
        let this = cx.entity();
        cx.spawn(async move |_, cx| {
            let answer = answer.await;
            this.update(cx, |this, cx| this.answered(ban, answer, cx));
        })
        .detach();
    }

    fn answered(
        &mut self,
        ban: Ban,
        answer: Result<Option<Purge>, ModerationError>,
        cx: &mut Context<Self>,
    ) {
        self.set_busy(false, cx);
        cx.notify();
        let deletes = ban.delete_seconds > 0;
        let purge = match answer {
            Ok(purge) => purge,
            Err(e) => {
                // It may have been banned before the connection dropped.
                if deletes && e == ModerationError::Unconfirmed {
                    self.deleted = None;
                    self.hold(ban, cx);
                }
                let why = Text::new(refused(e));
                let gone = self.host.read_with(cx, |h, _| h.depth() == 0);
                if gone.unwrap_or(true) && self.pending.is_none() {
                    Toast::new(ToastKind::Error, why.clone()).show(cx);
                }
                self.error = Some(why);
                return;
            }
        };
        self.banned = true;
        let name = self.banned_name(&ban);
        let (kind, said) = match purge {
            // This server cannot delete along with a ban.
            None if deletes => (ToastKind::Warning, Text::new(Key::ModBannedKept)),
            Some(purge) if deletes => {
                self.deleted = self.deleted.map(|n| n.saturating_add(purge.deleted));
                if !purge.complete {
                    self.error = Some(self.counted([
                        Key::ModBanPart,
                        Key::ModBanPartOne,
                        Key::ModBanPartSome,
                    ]));
                    self.hold(ban, cx);
                    return;
                }
                let said = self.counted([
                    Key::ModBannedDeleted,
                    Key::ModBannedDeletedOne,
                    Key::ModBannedDeletedAll,
                ]);
                (ToastKind::Success, said)
            }
            _ => (ToastKind::Success, Text::new(Key::ModBanned)),
        };
        self.pending = None;
        Toast::new(kind, said.arg("name", name)).show(cx);
        close_later(&self.host, cx.entity_id(), self.window, cx);
    }

    /// While a ban is on its way the window stays: it says how it ended.
    fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        self.reason.set_locked(self.locked(), cx);
        self.host.update(cx, |h, _| h.hold(busy)).ok();
    }

    fn cancel(&self, cx: &mut Context<Self>) {
        if !self.busy {
            close_later(&self.host, cx.entity_id(), self.window, cx);
        }
    }

    /// Who is banned and, unless it is forever, for how long.
    fn banned_name(&self, ban: &Ban) -> SharedString {
        let name = self.member.name.clone();
        let length = LENGTHS.iter().find(|(_, hours)| *hours == ban.hours);
        match length.filter(|(_, hours)| hours.is_some()) {
            Some((length, _)) => Text::new(Key::ModBannedFor)
                .arg("name", name)
                .arg("length", Text::new(*length).resolve())
                .resolve(),
            None => name,
        }
    }

    /// How many messages went, in the words for many, for one and for when
    /// that is not known.
    fn counted(&self, [many, one, some]: [Key; 3]) -> Text {
        let words = |key| Text::new(key).arg("name", self.member.name.clone());
        match self.deleted {
            Some(1) => words(one).arg("count", "1"),
            Some(n) => words(many).arg("count", n.to_string()),
            None => words(some),
        }
    }

    /// Keeps `ban` for Retry, as long as the server takes it for the same.
    fn hold(&mut self, ban: Ban, cx: &mut Context<Self>) {
        let clock = cx.background_executor();
        let gone = (self.since).map_or(BAN_RETRY, |at| clock.now().duration_since(at));
        let over = clock.timer(BAN_RETRY.saturating_sub(gone));
        let ends = cx.spawn(async move |this, cx| {
            over.await;
            this.update(cx, |this, cx| {
                this.pending = None;
                this.reason.set_locked(this.locked(), cx);
                this.error = Some(Text::new(Key::ModBanRetryOver));
                cx.notify();
            })
            .ok();
        });
        self.pending = Some((ban, ends));
        self.reason.set_locked(true, cx);
    }

    /// Closed with something left to retry: say how it stands.
    fn closed(&self, cx: &mut App) {
        if self.pending.is_none() {
            return;
        }
        let said = if self.banned {
            self.counted([
                Key::ModBanStopped,
                Key::ModBanStoppedOne,
                Key::ModBanStoppedSome,
            ])
        } else {
            Text::new(Key::ModBanUnconfirmed).arg("name", self.member.name.clone())
        };
        Toast::new(ToastKind::Warning, said).show(cx);
    }

    fn locked(&self) -> bool {
        self.busy || self.pending.is_some()
    }

    fn deleting(&self, at: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let items = DELETE.iter().enumerate().map(|(i, (label, _))| {
            let me = cx.weak_entity();
            MenuItem::new(Text::new(*label), move |_, cx| {
                me.update(cx, |this, cx| {
                    if !this.locked() {
                        this.delete = Some(i);
                    }
                    cx.notify();
                })
                .ok();
            })
            .picked(i == at)
        });
        let picked = Text::new(DELETE[at].0);
        let button = Button::new("mod-ban-delete", ButtonKind::Secondary, picked)
            .caret()
            .disabled(self.locked())
            .with_menu(items.collect());
        div()
            .mb(t.space.s3)
            .child(field_label(Key::ModBanDelete, cx))
            .child(
                div().flex().child(
                    div()
                        .debug_selector(|| "mod-ban-delete".into())
                        .child(button),
                ),
            )
    }
}

impl Render for BanDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (cancel, send, me) = (cx.weak_entity(), cx.weak_entity(), cx.weak_entity());
        let labels = LENGTHS.map(|(key, _)| key);
        let pick: OnPick = Rc::new(move |at, _, cx| {
            me.update(cx, |this, cx| {
                if !this.locked() {
                    this.length = at;
                }
                cx.notify();
            })
            .ok();
        });
        let lengths = chips("mod-ban-length", &labels, self.length, &pick, cx);
        let deleting = self.delete.map(|at| self.deleting(at, cx));
        let confirm = if self.pending.is_some() {
            Key::ModBanRetry
        } else {
            Key::ModBan
        };
        let locked = self.locked();
        let title = Text::new(Key::ModBanTitle).arg("name", self.member.name.clone());
        (self.act.guard(frame(&t, title)))
            .debug_selector(|| "mod-ban".into())
            .child(help(&t, Text::new(Key::ModBanMemberBody)))
            .child(
                div()
                    .mb(t.space.s3)
                    .when(locked, |d| d.opacity(0.5))
                    .child(field_label(Key::ModBanLength, cx))
                    .child(lengths),
            )
            .children(deleting)
            .child(field_label(Key::ModBanReason, cx))
            .child(
                div()
                    .debug_selector(|| "mod-ban-reason".into())
                    .when(locked, |d| d.opacity(0.5))
                    .child(self.reason.render("mod-ban-reason-field".into())),
            )
            .children(
                self.error
                    .clone()
                    .map(|e| error_line(&t, "mod-ban-error", e)),
            )
            .child(buttons_of_act(
                &t,
                "mod-ban",
                (ButtonKind::Danger, Text::new(confirm)),
                (self.busy, true),
                &self.act,
                move |_, cx| {
                    cancel.update(cx, |d, cx| d.cancel(cx)).ok();
                },
                move |_, cx| {
                    send.update(cx, |d, cx| d.submit(cx)).ok();
                },
            ))
    }
}
