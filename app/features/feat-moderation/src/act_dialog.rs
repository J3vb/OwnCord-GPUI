//! The small window that warns, times out, removes, signs out or bans: a
//! reason, and a length for a timeout. Whoever opens it sends the action.

use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Task,
    WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::moderation::{Act, ActionKind, MAX_REASON_CHARS, TIMEOUT_SECONDS};
use owncord_ui::dialog::{buttons_of, close_later, error_line, frame, help, present};
use owncord_ui::{
    Button, ButtonKind, FieldEvent, Key, MenuItem, OverlayHost, Text, TextField, Theme, Toast,
    ToastKind,
};

use owncord_ui::moderation_words::plain_line;

use crate::parts::{chips, field_label};

/// The lengths to pick from, in seconds; the last choice is another length.
const LENGTHS: [(Key, u32); 6] = [
    (Key::ModLength60s, 60),
    (Key::ModLength5m, 300),
    (Key::ModLength10m, 600),
    (Key::ModLength1h, 3_600),
    (Key::ModLength1d, 86_400),
    (Key::ModLength1w, 604_800),
];
/// The one that is picked first: 10 minutes.
const FIRST: usize = 2;

/// The units of another length, with their seconds.
const UNITS: [(Key, u32); 3] = [
    (Key::ModUnitMinutes, 60),
    (Key::ModUnitHours, 3_600),
    (Key::ModUnitDays, 86_400),
];

/// Sends the action with its reason. The window waits for the answer, and
/// stays with what was typed when it is a refusal.
pub type SendAct = Rc<dyn Fn(Act, String, &mut Window, &mut App) -> Task<Result<(), Text>>>;

/// The seconds of `amount` units of `unit` seconds, when the server takes
/// that length.
#[must_use]
pub fn other_length(amount: &str, unit: u32) -> Option<u32> {
    let amount = amount.trim();
    if !amount.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seconds = amount.parse::<u32>().ok()?.checked_mul(unit)?;
    TIMEOUT_SECONDS.contains(&seconds).then_some(seconds)
}

struct Words {
    title: Key,
    body: Key,
    send: Key,
    danger: bool,
}

/// The window.
pub struct ActDialog {
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    kind: ActionKind,
    /// The member, as a name in a sentence.
    name: SharedString,
    send: SendAct,
    reason: TextField,
    /// The place in [`LENGTHS`], or one past it for another length.
    length: usize,
    length_focus: Vec<FocusHandle>,
    amount: TextField,
    unit: usize,
    busy: bool,
    error: Option<Text>,
    _fields: [Subscription; 2],
}

impl ActDialog {
    /// Opens the window on `host` for `kind` on the member `name`. A kind
    /// this build does not know opens nothing.
    pub fn open(
        host: &Entity<OverlayHost>,
        kind: ActionKind,
        name: SharedString,
        send: SendAct,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Entity<Self>> {
        words(kind)?;
        let optional = if kind == ActionKind::Warning {
            Key::ModReason
        } else {
            Key::ModReasonOptional
        };
        let reason = TextField::new(Text::new(optional), false, window, cx);
        let amount = TextField::new(Text::new(Key::ModLengthNumber), false, window, cx);
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let on_field =
                |this: &mut Self, ev: &FieldEvent, window: &mut Window, cx: &mut Cx| match ev {
                    FieldEvent::Submit => this.submit(window, cx),
                    FieldEvent::Changed => {
                        if this.error.take().is_some() {
                            cx.notify();
                        }
                    }
                };
            let _fields = [
                reason.subscribe(window, cx, move |this: &mut Self, ev, w, cx| {
                    on_field(this, &ev, w, cx);
                }),
                amount.subscribe(window, cx, move |this: &mut Self, ev, w, cx| {
                    on_field(this, &ev, w, cx);
                }),
            ];
            Self {
                host: host.downgrade(),
                window: handle,
                kind,
                name,
                send,
                reason,
                length: FIRST,
                length_focus: (0..=LENGTHS.len())
                    .map(|_| cx.focus_handle().tab_stop(true))
                    .collect(),
                amount,
                unit: 0,
                busy: false,
                error: None,
                _fields,
            }
        });
        present(host, &dialog, window, cx);
        dialog.update(cx, |d, cx| d.reason.focus(window, cx));
        Some(dialog)
    }

    fn act(&self, cx: &App) -> Result<Act, Text> {
        Ok(match self.kind {
            ActionKind::Warning => Act::Warn,
            ActionKind::Removal => Act::Remove,
            ActionKind::Kick => Act::Kick,
            ActionKind::Ban => Act::Ban,
            ActionKind::Timeout | ActionKind::Unknown => {
                let seconds = match LENGTHS.get(self.length) {
                    Some((_, seconds)) => Some(*seconds),
                    None => other_length(&self.amount.value(cx), UNITS[self.unit].1),
                };
                Act::TimeOut(seconds.ok_or_else(|| Text::new(Key::ModLengthInvalid))?)
            }
        })
    }

    fn checked(&self, cx: &App) -> Result<(Act, String), Text> {
        let act = self.act(cx)?;
        let reason = plain_line(&self.reason.value(cx));
        if reason.is_empty() && act == Act::Warn {
            return Err(Text::new(Key::ModWarnReason));
        }
        if reason.chars().count() > MAX_REASON_CHARS {
            return Err(Text::new(Key::ModTooLong).arg("max", MAX_REASON_CHARS.to_string()));
        }
        Ok((act, reason))
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Cx) {
        if self.busy {
            return;
        }
        cx.notify();
        let (act, reason) = match self.checked(cx) {
            Ok(filled) => filled,
            Err(why) => {
                self.error = Some(why);
                return;
            }
        };
        self.busy = true;
        self.error = None;
        let send = Rc::clone(&self.send);
        let me = cx.weak_entity();
        // Outside this update: the opener may read the window.
        window.defer(cx, move |window, cx| {
            let answer = send(act, reason, window, cx);
            me.update(cx, |this, cx| this.wait(answer, cx)).ok();
        });
    }

    fn wait(&mut self, answer: Task<Result<(), Text>>, cx: &mut Cx) {
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let refused = answer.clone().err();
            let told = this.update(cx, |this, cx| {
                this.busy = false;
                match answer {
                    Ok(()) => this.close(cx),
                    Err(why) => this.error = Some(why),
                }
                cx.notify();
            });
            // The window was closed meanwhile.
            if let (Err(_), Some(why)) = (told, refused) {
                cx.update(|cx| Toast::new(ToastKind::Error, why).show(cx));
            }
        })
        .detach();
    }

    fn close(&self, cx: &mut Cx) {
        close_later(&self.host, cx.entity_id(), self.window, cx);
    }

    fn pick_length(&mut self, at: usize, window: &mut Window, cx: &mut Cx) {
        self.length = at;
        self.error = None;
        if at == LENGTHS.len() {
            self.amount.focus(window, cx);
        }
        cx.notify();
    }

    fn lengths(&self, window: &Window, cx: &mut Cx) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let mut labels: Vec<Key> = LENGTHS.iter().map(|(key, _)| *key).collect();
        labels.push(Key::ModLengthOther);
        let me = cx.weak_entity();
        let pick = Rc::new(move |at, window: &mut Window, cx: &mut App| {
            me.update(cx, |this, cx| this.pick_length(at, window, cx))
                .ok();
        });
        div()
            .mb(t.space.s3)
            .child(field_label(Key::ModLength, cx))
            .child(chips(
                "mod-length",
                &labels,
                self.length,
                &self.length_focus,
                pick,
                window,
                cx,
            ))
            .when(self.length == LENGTHS.len(), |d| d.child(self.other(cx)))
    }

    /// The number and the unit of another length.
    fn other(&self, cx: &mut Cx) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let units = UNITS.iter().enumerate().map(|(i, (label, _))| {
            let me = cx.weak_entity();
            MenuItem::new(Text::new(*label), move |_, cx| {
                me.update(cx, |this, cx| {
                    this.unit = i;
                    this.error = None;
                    cx.notify();
                })
                .ok();
            })
            .picked(i == self.unit)
        });
        let unit = Text::new(UNITS[self.unit].0);
        div()
            .mt(t.space.s2)
            .flex()
            .gap(t.space.s2)
            .child(
                div()
                    .debug_selector(|| "mod-length-amount".into())
                    .w(px(110.))
                    .child(self.amount.render("mod-length-amount-field".into())),
            )
            .child(
                div().debug_selector(|| "mod-length-unit".into()).child(
                    Button::new("mod-length-unit", ButtonKind::Secondary, unit)
                        .caret()
                        .with_menu(units.collect()),
                ),
            )
    }
}

type Cx<'a> = Context<'a, ActDialog>;

fn words(kind: ActionKind) -> Option<Words> {
    let (title, body, send, danger) = match kind {
        ActionKind::Warning => (Key::ModWarnTitle, Key::ModWarnBody, Key::ModWarnSend, false),
        ActionKind::Timeout => (
            Key::ModTimeOutTitle,
            Key::ModTimeOutBody,
            Key::ModTimeOut,
            false,
        ),
        ActionKind::Removal => (
            Key::ModRemoveTitle,
            Key::ModRemoveBody,
            Key::ModRemoveSend,
            true,
        ),
        ActionKind::Kick => (Key::ModKickTitle, Key::ModKickBody, Key::ModKickSend, true),
        ActionKind::Ban => (Key::ModBanTitle, Key::ModBanBody, Key::ModBan, true),
        ActionKind::Unknown => return None,
    };
    Some(Words {
        title,
        body,
        send,
        danger,
    })
}

impl Render for ActDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let t = *Theme::of(cx);
        let Some(w) = words(self.kind) else {
            return div();
        };
        let (cancel, send) = (cx.weak_entity(), cx.weak_entity());
        let reason = if self.kind == ActionKind::Kick {
            Key::ModReasonKept
        } else {
            Key::ModReason
        };
        let style = if w.danger {
            ButtonKind::Danger
        } else {
            ButtonKind::Primary
        };
        let lengths = (self.kind == ActionKind::Timeout).then(|| self.lengths(window, cx));
        let title = Text::new(w.title).arg("name", self.name.clone());
        frame(&t, title)
            .debug_selector(|| "mod-act".into())
            .child(help(&t, Text::new(w.body)))
            .children(lengths)
            .child(field_label(reason, cx))
            .child(
                div()
                    .debug_selector(|| "mod-act-reason".into())
                    .child(self.reason.render("mod-act-reason-field".into())),
            )
            .children(
                self.error
                    .clone()
                    .map(|e| error_line(&t, "mod-act-error", e)),
            )
            .child(buttons_of(
                &t,
                "mod-act",
                (style, Text::new(w.send)),
                true,
                self.busy,
                move |_, cx| {
                    cancel.update(cx, |d, cx| d.close(cx)).ok();
                },
                move |window, cx| {
                    send.update(cx, |d, cx| d.submit(window, cx)).ok();
                },
            ))
    }
}
