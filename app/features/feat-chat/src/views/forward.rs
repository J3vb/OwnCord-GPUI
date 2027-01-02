//! "Forward message" (UI-101), from the message menu: up to five channels
//! and DMs, and a text of the user's own that follows the message as one of
//! its own. While it sends, and after, the list shows how each target went;
//! only what failed is sent again.
//!
//! Up and Down move through the list while the search keeps the focus, and
//! Enter picks. The rules are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/messaging/ForwardPicker.ts`.

use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    UniformListScrollHandle, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
    uniform_list,
};
use owncord_client::types::{
    ActionOutcome, ChannelId, MAX_MESSAGE_CHARS, MessageId, MessageRow, SessionId, WsErrorCode,
};
use owncord_ui::dialog::{close_later, error_line, frame, named_buttons, present};
use owncord_ui::errors::refusal;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::scroll_bar::{Bar, barred_list};
use owncord_ui::toast::{Toast, ToastKind};
use owncord_ui::{ComposerEditor, FieldEvent, Key, OverlayHost, Text, TextField, Theme, streamer};
use owncord_viewmodel::ViewModels;
use owncord_viewmodel::forward::{
    ForwardRun, ForwardSource, ForwardStatus, ForwardTarget, MAX_FORWARD_TARGETS, TargetKind,
    find_targets, forward_targets,
};

use super::autocomplete::kind_label;
use super::plain::{plain_text, say_time};
use super::shell::ServerShell;
use crate::ChatActions;

const ROW_H: f32 = 36.;
/// The list never pushes the buttons out of a low window.
const LIST_H: f32 = 252.;
/// How much of the message the top line shows.
const PREVIEW_CHARS: usize = 120;

/// "Forward message" over the shell.
pub(crate) struct ForwardDialog {
    models: Entity<ViewModels>,
    chat: Rc<dyn ChatActions>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    session: SessionId,
    message: MessageId,
    source: ForwardSource,
    /// The message as one line, and as it reads while streaming.
    preview: [SharedString; 2],
    search: TextField,
    note: ComposerEditor,
    /// The row the keys are on.
    at: usize,
    scroll: UniformListScrollHandle,
    /// In the order they were picked.
    picked: Vec<ForwardTarget>,
    /// Set by Forward: from then on the window shows how it goes.
    run: Option<ForwardRun>,
    _events: Vec<Subscription>,
}

/// Why a target failed.
fn reason(outcome: Option<ActionOutcome>) -> Key {
    match outcome {
        Some(ActionOutcome::Refused(code)) => refusal(
            code,
            &[
                (WsErrorCode::Forbidden, Key::ForwardForbidden),
                (WsErrorCode::NotFound, Key::ForwardGone),
                (WsErrorCode::RateLimited, Key::ForwardRateLimited),
                (WsErrorCode::SlowMode, Key::ForwardSlowMode),
                (WsErrorCode::TimedOut, Key::ForwardTimedOut),
                (WsErrorCode::AttachmentsUnavailable, Key::ForwardFilesGone),
            ],
            Key::ForwardOther,
        ),
        Some(ActionOutcome::Unconfirmed) => Key::ForwardUnconfirmed,
        Some(ActionOutcome::NotSent | ActionOutcome::Done) | None => Key::ErrorNotConnected,
    }
}

fn status_text(status: ForwardStatus) -> Text {
    match status {
        ForwardStatus::Waiting => Text::new(Key::ForwardWaiting),
        ForwardStatus::Sending => Text::new(Key::ForwardSending),
        ForwardStatus::Sent => Text::new(Key::ForwardSent),
        ForwardStatus::Failed {
            outcome,
            copied: true,
        } => Text::new(Key::ForwardNoteFailed).arg("reason", Text::new(reason(outcome)).resolve()),
        ForwardStatus::Failed { outcome, .. } => {
            Text::new(Key::ForwardFailed).arg("reason", Text::new(reason(outcome)).resolve())
        }
    }
}

impl ServerShell {
    /// Opens "Forward message" for `row`.
    pub(crate) fn open_forward(
        &mut self,
        row: &MessageRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let (Some(session), Some(message)) = (self.session(cx), row.server_id()) {
            ForwardDialog::open(self, session, message, row, window, cx);
        }
    }
}

impl ForwardDialog {
    fn open(
        shell: &ServerShell,
        session: SessionId,
        message: MessageId,
        row: &MessageRow,
        window: &mut Window,
        cx: &mut App,
    ) {
        let models = shell.models.clone();
        let m = models.read(cx);
        // A thread is labelled as its parent is.
        let parent = m.threads.read(cx).get(session, row.channel);
        let channel = parent.map_or(row.channel, |t| t.parent);
        let labelled = (m.shown_tree().read(cx).channel(channel)).is_some_and(|c| c.nsfw);
        let source = ForwardSource {
            labelled,
            files: !row.attachments.is_empty(),
        };
        let watched = (m.shown_tree().clone(), m.direct.clone(), m.blocks.clone());
        let preview = [false, true].map(|streaming| {
            let (names, time) = (shell.names.borrow(), say_time(m, None, cx));
            let line = plain_text(&row.content, &names, streaming, &time);
            let line: String = line.chars().take(PREVIEW_CHARS).collect();
            line.into()
        });
        let search = TextField::new(Text::new(Key::ForwardSearch), false, window, cx);
        let note = ComposerEditor::area(Text::new(Key::ForwardNote), 2, 4, window, cx);
        let host = shell.overlay.clone();
        let handle = window.window_handle();
        let chat = Rc::clone(&shell.chat);
        let dialog = cx.new(|cx| {
            let typing = search.subscribe(window, cx, |this: &mut Self, ev, _, cx| {
                if matches!(ev, FieldEvent::Changed) {
                    this.go(0, cx);
                }
            });
            let writing = note.subscribe(window, cx, |this: &mut Self, _, _, cx| {
                if !this.note.value(cx).trim().is_empty() {
                    drop(this.host.update(cx, |o, _| o.keep_on_scrim()));
                }
                cx.notify();
            });
            let _events = vec![
                typing,
                writing,
                cx.observe(&watched.0, |_, _, cx| cx.notify()),
                cx.observe(&watched.1, |_, _, cx| cx.notify()),
                cx.observe(&watched.2, |_, _, cx| cx.notify()),
            ];
            Self {
                models,
                chat,
                host: host.downgrade(),
                window: handle,
                session,
                message,
                source,
                preview,
                search,
                note,
                at: 0,
                scroll: UniformListScrollHandle::new(),
                picked: Vec::new(),
                run: None,
                _events,
            }
        });
        present(&host, &dialog, window, cx);
        dialog.update(cx, |d, cx| d.search.focus(window, cx));
    }

    /// Every place it may go now.
    fn targets(&self, cx: &App) -> Vec<ForwardTarget> {
        let m = self.models.read(cx);
        let tree = m.shown_tree().read(cx);
        let groups = if tree.session() == Some(self.session) {
            tree.groups()
        } else {
            &[]
        };
        let dms = m.direct.read(cx).entries(self.session);
        forward_targets(groups, dms, m.blocks.read(cx), self.session, self.source)
    }

    fn listed(&self, cx: &App) -> Vec<ForwardTarget> {
        find_targets(&self.targets(cx), &self.search.value(cx))
    }

    /// The picks that can still be made: a place that went away holds no
    /// room.
    fn chosen(&self, cx: &App) -> Vec<ChannelId> {
        let all = self.targets(cx);
        let there = |id: &ChannelId| all.iter().any(|t| t.id == *id);
        self.picked.iter().map(|t| t.id).filter(there).collect()
    }

    fn go(&mut self, at: usize, cx: &mut Context<Self>) {
        self.at = at;
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn toggle(&mut self, target: ForwardTarget, cx: &mut Context<Self>) {
        let chosen = self.chosen(cx);
        self.picked.retain(|t| chosen.contains(&t.id));
        if let Some(at) = self.picked.iter().position(|t| t.id == target.id) {
            self.picked.remove(at);
        } else if self.picked.len() < MAX_FORWARD_TARGETS {
            self.picked.push(target);
        }
        cx.notify();
    }

    fn search_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.modified() || self.search.is_composing(cx) {
            return;
        }
        let list = self.listed(cx);
        let last = list.len().saturating_sub(1);
        let at = self.at.min(last);
        match k.key.as_str() {
            "up" => self.go(at.saturating_sub(1), cx),
            "down" => self.go((at + 1).min(last), cx),
            // A held key would pick and unpick in turns.
            "enter" if ev.is_held => {}
            "enter" => {
                if let Some(target) = list.into_iter().nth(at) {
                    self.toggle(target, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn note_too_long(&self, cx: &App) -> bool {
        self.note.value(cx).trim().chars().count() > MAX_MESSAGE_CHARS
    }

    fn is_running(&self) -> bool {
        self.run.as_ref().is_some_and(ForwardRun::is_running)
    }

    /// Forward, or Retry failed.
    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.is_running() {
            return;
        }
        if let Some(run) = &mut self.run {
            run.retry();
        } else {
            let chosen = self.chosen(cx);
            if chosen.is_empty() || self.note_too_long(cx) {
                return;
            }
            self.run = Some(ForwardRun::new(self.message, &chosen, &self.note.value(cx)));
        }
        // It stays open until every target had its turn.
        drop(self.host.update(cx, |o, _| o.hold(true)));
        let (chat, session) = (Rc::clone(&self.chat), self.session);
        cx.spawn(async move |me, cx| {
            loop {
                let next = me.update(cx, |d, _| d.run.as_mut()?.next_needs_id());
                let Ok(Some(needs_id)) = next else {
                    break;
                };
                let id = if needs_id {
                    cx.update(|cx| chat.new_message_id(session, cx)).await
                } else {
                    None
                };
                let step = me.update(cx, |d, cx| {
                    cx.notify();
                    d.run.as_mut()?.step(id)
                });
                let Ok(Some(action)) = step else {
                    continue;
                };
                let outcome = cx.update(|cx| chat.forward(session, action, cx)).await;
                let kept = me.update(cx, |d, cx| {
                    cx.notify();
                    if let Some(run) = &mut d.run {
                        run.answered(outcome);
                    }
                });
                if kept.is_err() {
                    return;
                }
            }
            drop(me.update(cx, |d, cx| d.finished(cx)));
        })
        .detach();
        cx.notify();
    }

    /// Every target had its turn: done, or the failed ones stay on screen.
    fn finished(&mut self, cx: &mut Context<Self>) {
        drop(self.host.update(cx, |o, _| o.hold(false)));
        let run = self.run.as_ref();
        if run.is_some_and(|r| r.failed() == 0) {
            let sent = run.map_or(0, |r| r.statuses().count());
            let text = Text::new(Key::ForwardToast).arg("n", sent.to_string());
            Toast::new(ToastKind::Success, text).show(cx);
            close_later(&self.host, cx.entity_id(), self.window, cx);
        }
        if let Some(text) = run.and_then(|run| self.partial(run, cx)) {
            Toast::new(ToastKind::Warning, text).show(cx);
        }
        cx.notify();
    }

    /// What a batch says that some places did not get: the first of them.
    fn partial(&self, run: &ForwardRun, cx: &App) -> Option<Text> {
        let total = run.statuses().count();
        // A copy that arrived without its note is not lost: its row says so.
        let mut lost = run.statuses().filter_map(|(target, status)| match status {
            ForwardStatus::Failed {
                outcome,
                copied: false,
            } => Some((target, outcome)),
            _ => None,
        });
        let (target, outcome) = lost.next()?;
        let sent = total - 1 - lost.count();
        let place = self.picked.iter().find(|p| p.id == target)?;
        let name = streamer::line(&place.name, cx).0;
        Some(
            Text::new(Key::ForwardPartial)
                .arg("sent", sent.to_string())
                .arg("total", total.to_string())
                .arg("name", name)
                .arg("reason", Text::new(reason(outcome)).resolve()),
        )
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.is_running() {
            close_later(&self.host, cx.entity_id(), self.window, cx);
        }
    }

    fn row(
        &self,
        i: usize,
        target: &ForwardTarget,
        (on, room, focused): (bool, bool, bool),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (id, pick) = (target.id, target.clone());
        let may = on || room;
        let tick = div()
            .flex_none()
            .size(px(18.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(t.radius.sm)
            .border_1()
            .border_color(if on { c.accent } else { c.border_control })
            .when(on, |d| {
                d.debug_selector(move || format!("forward-picked-{id}"))
                    .bg(c.accent)
                    .text_color(c.on_accent)
                    .font_weight(FontWeight::BOLD)
                    .child(icon(IconName::Check).size(px(13.)))
            });
        place_row(target, Some(tick), cx)
            .id(("forward-target", i))
            .debug_selector(move || format!("forward-target-{id}"))
            .when(on, |d| d.bg(c.bg_active))
            .border_1()
            .border_color(gpui::transparent_black())
            .when(focused, |d| d.border_color(c.border_control))
            .when(!may, |d| d.opacity(0.5))
            .when(may, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(c.bg_hover))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.toggle(pick.clone(), cx);
                        // Typing goes on after a click.
                        this.search.focus(window, cx);
                    }))
            })
            .when_some(target.category.clone(), |d, category| {
                d.child(
                    div()
                        .flex_none()
                        .max_w(px(160.))
                        .truncate()
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(SharedString::from(category)),
                )
            })
            .into_any_element()
    }

    /// The search, the list, the count and the user's own text.
    fn picking(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let list = Rc::new(self.listed(cx));
        let chosen = self.chosen(cx);
        let (count, n) = (list.len(), chosen.len());
        let at = self.at.min(count.saturating_sub(1));
        let room = n < MAX_FORWARD_TARGETS;
        let hint = if room {
            Text::new(Key::ForwardPicked).arg("n", n.to_string())
        } else {
            Text::new(Key::ForwardFull)
        };
        #[expect(clippy::cast_precision_loss, reason = "a channel count")]
        let height = (count as f32 * ROW_H).clamp(ROW_H, LIST_H);
        div()
            .child(
                div()
                    .debug_selector(|| "forward-search".into())
                    .capture_key_down(cx.listener(Self::search_key))
                    .child(self.search.render_search("forward-search".into(), cx)),
            )
            .child(div().mt(t.space.s2).h(px(height)).map(|d| {
                if count == 0 {
                    return d.child(
                        div()
                            .debug_selector(|| "forward-empty".into())
                            .p(t.space.s2)
                            .text_color(t.colors.text_muted)
                            .child(Text::new(Key::ForwardEmpty).resolve()),
                    );
                }
                let rows = cx.processor(move |this: &mut Self, range: Range<usize>, _, cx| {
                    range
                        .filter_map(|i| {
                            let target = list.get(i)?;
                            let on = chosen.contains(&target.id);
                            Some(this.row(i, target, (on, room, i == at), cx))
                        })
                        .collect()
                });
                let rows = uniform_list("forward-rows", count, rows).track_scroll(&self.scroll);
                d.child(barred_list(rows, &self.scroll, Bar::List))
            }))
            .child(
                div()
                    .debug_selector(|| "forward-count".into())
                    .my(t.space.s2)
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_muted)
                    .child(hint.arg("max", MAX_FORWARD_TARGETS.to_string()).resolve()),
            )
            .child(
                div()
                    .debug_selector(|| "forward-note".into())
                    .child(self.note.render_area("forward-note".into())),
            )
            .when(self.note_too_long(cx), |d| {
                d.child(error_line(
                    &t,
                    "forward-note-error",
                    Text::new(Key::ForwardNoteLong),
                ))
            })
            .into_any_element()
    }

    /// How each target went.
    fn results(&self, run: &ForwardRun, cx: &App) -> AnyElement {
        let t = Theme::of(cx);
        let rows = run.statuses().filter_map(|(id, status)| {
            let target = self.picked.iter().find(|t| t.id == id)?;
            let color = match status {
                ForwardStatus::Sent => t.colors.text_positive,
                ForwardStatus::Failed { .. } => t.colors.text_danger,
                _ => t.colors.text_muted,
            };
            Some(
                place_row(target, None, cx).child(
                    div()
                        .debug_selector(move || format!("forward-result-{id}"))
                        .flex_none()
                        .max_w(px(280.))
                        .text_size(t.text.sm)
                        .text_color(color)
                        .child(status_text(status).resolve()),
                ),
            )
        });
        div()
            .debug_selector(|| "forward-results".into())
            .children(rows)
            .into_any_element()
    }
}

/// The icon and name of a place, after `first`.
fn place_row(target: &ForwardTarget, first: Option<gpui::Div>, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    let glyph = match target.kind {
        TargetKind::Channel(kind) => kind_label(kind).0,
        TargetKind::Dm(false) => IconName::User,
        TargetKind::Dm(true) => IconName::Users,
    };
    div()
        .w_full()
        .min_h(px(ROW_H))
        .px(t.space.s2)
        .flex()
        .items_center()
        .gap(t.space.s2)
        .rounded(t.radius.sm)
        .children(first)
        .child(
            icon(glyph)
                .size(px(16.))
                .text_color(t.colors.text_muted)
                .flex_none(),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(t.colors.header_primary)
                .child(streamer::line(&target.name, cx).0),
        )
}

impl Render for ForwardDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let (cancel, send) = (cx.entity().downgrade(), cx.entity().downgrade());
        let busy = self.is_running();
        let [shown, streamed] = &self.preview;
        let preview = if streamer::on(cx) {
            streamed.clone()
        } else {
            shown.clone()
        };
        let (body, labels, enabled) = match &self.run {
            Some(run) => (
                self.results(run, cx),
                (Key::ForwardDone, Key::ForwardRetry),
                busy || run.failed() > 0,
            ),
            None => {
                let ready = !self.chosen(cx).is_empty() && !self.note_too_long(cx);
                (self.picking(cx), (Key::Cancel, Key::ForwardSend), ready)
            }
        };
        frame(&t, Text::new(Key::ForwardTitle))
            .debug_selector(|| "forward".into())
            .when(!preview.is_empty(), |d| {
                d.child(
                    div()
                        .mb(t.space.s3)
                        .pl(t.space.s3)
                        .border_l_4()
                        .border_color(t.colors.border_control)
                        .text_size(t.text.sm)
                        .text_color(t.colors.text_muted)
                        .truncate()
                        .child(preview),
                )
            })
            .child(body)
            .child(named_buttons(
                &t,
                "forward",
                (Text::new(labels.0), Text::new(labels.1)),
                enabled,
                busy,
                move |_, cx| drop(cancel.update(cx, |d, cx| d.cancel(cx))),
                move |_, cx| drop(send.update(cx, |d, cx| d.submit(cx))),
            ))
    }
}
