//! A message picked with the keyboard (UI-143): Shift+Tab in a message box
//! picks the newest message in view, the arrows go to another one, Tab goes
//! through its buttons and pictures, and a line under the box says what the
//! keys do.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement as _, Keystroke, ParentElement as _, Pixels, Stateful, Styled as _, Subscription,
    Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{MessageKey, MessageRow};
use owncord_ui::kit::{IconName, icon, menu_focused, open_menu};
use owncord_ui::{Key, MessageListEvent, Text, Theme, focus_ring};
use owncord_viewmodel::Fold;

use super::chat_bar::{Place, note_place};
use super::message_actions::Shown;
use super::message_box::MessageBox;
use super::shell::ServerShell;

/// The picked message. Its row has the focus, or a part of it.
pub(crate) struct Picked {
    row: Arc<MessageRow>,
    shown: Shown,
    focus: FocusHandle,
    /// Where its row was drawn.
    place: Place,
    /// Around the row and the line above it that hides a blocked person's
    /// messages again.
    around: FocusHandle,
    _events: [Subscription; 4],
}

impl Picked {
    /// Whether the keyboard is on the message or on a part of it.
    fn holds(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx) || self.around.contains_focused(window, cx)
    }

    /// What the row of the message shows of it.
    pub(super) fn shown(&self) -> impl PartialEq + use<> {
        (self.row.key, self.row.channel, self.focus.clone())
    }
}

/// What the keys do with the picked message besides the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PickKeys {
    pub(crate) reply: bool,
    pub(crate) edit: bool,
    /// It is the line of blocked messages: Enter shows them.
    pub(crate) folded: bool,
}

impl ServerShell {
    /// The key of the picked message (tests).
    pub fn picked_message(&self) -> Option<MessageKey> {
        self.picked.as_ref().map(|p| p.row.key)
    }

    /// The focus and the place of the picked message, if `row` is it.
    pub(super) fn picked_row(&self, row: &MessageRow) -> Option<(FocusHandle, Place)> {
        let p = self.picked.as_ref()?;
        (p.row.key == row.key && p.row.channel == row.channel)
            .then(|| (p.focus.clone(), Rc::clone(&p.place)))
    }

    /// Where the picked message is on screen.
    pub(super) fn picked_place(&self) -> Option<Bounds<Pixels>> {
        self.picked.as_ref().map(|p| p.place.get())
    }

    /// What goes around the picked row and the line above it.
    pub(super) fn around_pick(&self) -> Option<&FocusHandle> {
        self.picked.as_ref().map(|p| &p.around)
    }

    /// A key pressed anywhere, before what has the focus sees it. Returns
    /// whether it was for picking a message.
    pub(super) fn pick_key(
        &mut self,
        k: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = &k.modifiers;
        // The menu of the message is drawn in its row and has its own keys.
        if m.control || m.alt || m.platform || m.function || menu_focused(window, cx) {
            return false;
        }
        let Some(p) = (self.picked.as_ref()).filter(|p| p.holds(window, cx)) else {
            return m.shift && k.key == "tab" && self.pick_newest(window, cx);
        };
        if m.shift {
            return false;
        }
        let (row, to) = {
            let shown = p.shown.list.read(cx).window().read(cx);
            let rows = shown.rows();
            let last = rows.len().saturating_sub(1);
            let here = rows.iter().position(|r| r.row.key == p.row.key);
            // The row as it is now: it may have changed since it was picked.
            let row = here.and_then(|at| rows.get(at)).map_or(&p.row, |r| &r.row);
            // A folded message is not drawn; the line above it is.
            let to = match (k.key.as_str(), here) {
                ("up", Some(at)) => Some(shown.drawn_row(at.saturating_sub(1))),
                ("down", Some(at)) => shown.next_drawn(at).or(Some(at)),
                ("home", _) => Some(0),
                ("end", _) => Some(shown.drawn_row(last)),
                _ => None,
            };
            let to = to.and_then(|to| rows.get(to)).map(|r| Arc::clone(&r.row));
            (Arc::clone(row), to)
        };
        let on_part = !p.focus.is_focused(window);
        if let Some(to) = to {
            window.focus(&p.focus.clone(), cx);
            self.go_to(to, cx);
            return true;
        }
        if on_part && !matches!(k.key.as_str(), "tab" | "escape") {
            return false;
        }
        self.act_on_pick(k, &row, on_part, window, cx)
    }

    /// A key that does not move the pick: what it does with `row`. `on_part`:
    /// the keyboard is on a part of the message.
    fn act_on_pick(
        &mut self,
        k: &Keystroke,
        row: &Arc<MessageRow>,
        on_part: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(p) = self.picked.as_ref() else {
            return false;
        };
        let folded = self.pick_keys(row, cx).folded;
        match k.key.as_str() {
            "escape" if on_part => window.focus(&p.focus.clone(), cx),
            "tab" => {
                window.focus_next(cx);
                if !(self.picked.as_ref()).is_some_and(|p| p.holds(window, cx)) {
                    self.leave_pick(window, cx);
                }
            }
            "escape" => self.back_to_box(window, cx),
            "enter" if folded => {
                let shown = p.shown.list.read(cx).window().clone();
                shown.update(cx, |w, cx| {
                    if w.toggle_run(row.key) {
                        cx.notify();
                    }
                });
            }
            // The keys act on a message that is shown.
            _ if folded => return false,
            "enter" => {
                // Nothing opens for a line that offers nothing.
                if !self
                    .message_menu(&cx.entity().downgrade(), row, cx)
                    .is_empty()
                {
                    open_menu(window, cx);
                }
            }
            "e" if self.gates_for(row, cx).can.edit => self.start_edit(row, window, cx),
            _ => {
                let items = self.message_menu(&cx.entity().downgrade(), row, cx);
                let Some(item) = items.into_iter().find(|i| i.has_key(k)) else {
                    return false;
                };
                // The entry acts on the shell itself.
                window.defer(cx, move |window, cx| item.activate(window, cx));
            }
        }
        true
    }

    /// Picks the newest message in view of the conversation whose message
    /// box has the keyboard.
    fn pick_newest(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // The edited message holds its row, and an input method uses Tab.
        if self.editing.is_some() || self.composing(cx) {
            return false;
        }
        let Some(b) = self.focused_box(window, cx) else {
            return false;
        };
        let place = b
            .read(cx)
            .place()
            .filter(|_| !b.read(cx).autocomplete_open());
        let Some(shown) = place.and_then(|(_, channel)| self.shown(channel, cx)) else {
            return false;
        };
        let (row, held) = {
            let list = shown.list.read(cx);
            let newest = list.newest_in_view();
            let held = list.window().clone();
            let w = held.read(cx);
            let rows = w.rows();
            let at = (rows.iter().position(|r| Some(r.row.key) == newest))
                .unwrap_or(rows.len().saturating_sub(1));
            let row = rows.get(w.drawn_row(at)).map(|r| Arc::clone(&r.row));
            (row, held)
        };
        let Some(row) = row else {
            return false;
        };
        let focus = cx.focus_handle().tab_stop(true);
        let around = cx.focus_handle();
        let events = [
            cx.on_focus_out(&focus, window, |this, _, window, cx| {
                this.settle_pick(window, cx);
            }),
            cx.on_focus_out(&around, window, |this, _, window, cx| {
                this.settle_pick(window, cx);
            }),
            cx.observe(&held, |this, _, cx| this.follow_folds(cx)),
            cx.subscribe_in(&shown.list, window, |this, _, ev, window, cx| {
                if matches!(ev, MessageListEvent::HeldRowGone { .. }) && this.picked.is_some() {
                    this.back_to_box(window, cx);
                }
            }),
        ];
        window.focus(&focus, cx);
        self.picked = Some(Picked {
            row: Arc::clone(&row),
            shown,
            focus,
            place: Place::default(),
            around,
            _events: events,
        });
        self.go_to(row, cx);
        true
    }

    /// Picks `row` instead.
    fn go_to(&mut self, row: Arc<MessageRow>, cx: &mut Context<Self>) {
        let keys = self.pick_keys(&row, cx);
        let Some(p) = self.picked.as_mut() else {
            return;
        };
        let held = Some((row.key, p.focus.clone()));
        p.row = row;
        let key = p.row.key;
        p.shown.list.update(cx, |l, cx| {
            l.hold_row(held, cx);
            l.reveal_key(key, cx);
        });
        (p.shown.message_box).update(cx, |b, cx| b.set_pick_keys(Some(keys), cx));
        cx.notify();
    }

    /// The window changed: a picked message that is folded away now leaves
    /// the pick to its line, and the keys may do something else.
    fn follow_folds(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.picked else {
            return;
        };
        let to = {
            let shown = p.shown.list.read(cx).window().read(cx);
            let rows = shown.rows();
            let here = rows.iter().rposition(|r| r.row.key == p.row.key);
            here.and_then(|at| rows.get(shown.drawn_row(at)))
                .map(|r| Arc::clone(&r.row))
        };
        let Some(to) = to else {
            return;
        };
        if to.key != p.row.key {
            self.go_to(to, cx);
            return;
        }
        let of = p.shown.message_box.clone();
        let keys = self.pick_keys(&to, cx);
        of.update(cx, |b, cx| b.set_pick_keys(Some(keys), cx));
    }

    fn pick_keys(&self, row: &Arc<MessageRow>, cx: &mut Context<Self>) -> PickKeys {
        let can = self.gates_for(row, cx).can;
        let folded = self.picked.as_ref().is_some_and(|p| {
            let shown = p.shown.list.read(cx).window().read(cx);
            let at = shown.rows().iter().rposition(|r| r.row.key == row.key);
            at.is_some_and(|at| matches!(shown.fold_at(at), Fold::Head { open: false, .. }))
        });
        PickKeys {
            reply: can.reply && !folded,
            edit: can.edit && !folded,
            folded,
        }
    }

    /// The part that had the keyboard is gone (a choice once the vote is
    /// in): the message takes it. Returns whether one is picked.
    pub(super) fn regain_pick(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let focus = (self.picked.as_ref())
            .map(|p| p.focus.clone())
            .filter(|f| f.is_rendered(window));
        if let Some(focus) = &focus {
            window.focus(focus, cx);
        }
        focus.is_some()
    }

    /// Ends the pick; the message box takes the keyboard back.
    fn back_to_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A menu or a dialog of the message keeps the focus it has.
        if (self.picked.as_ref()).is_some_and(|p| p.holds(window, cx)) {
            self.leave_pick(window, cx);
        } else {
            self.end_pick(cx);
        }
    }

    /// Ends the pick and puts the keyboard in the message box.
    fn leave_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = &self.picked {
            let message_box = p.shown.message_box.clone();
            message_box.update(cx, |b, cx| b.focus_box(window, cx));
        }
        self.end_pick(cx);
    }

    /// Ends the pick once the keyboard is elsewhere, but not in the menu of
    /// the message.
    pub(super) fn settle_pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.picked else {
            return;
        };
        if !p.holds(window, cx) && !menu_focused(window, cx) {
            self.end_pick(cx);
        }
    }

    pub(super) fn end_pick(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.picked.take() else {
            return;
        };
        // An edit started from the message holds the row now.
        if self.editing.is_none() {
            p.shown.list.update(cx, |l, cx| l.hold_row(None, cx));
        }
        (p.shown.message_box).update(cx, |b, cx| b.set_pick_keys(None, cx));
        cx.notify();
    }
}

/// Gives `el`, the element of `row` whose menu opens, the focus while it is
/// picked.
pub(super) fn picked_look(
    el: Stateful<gpui::Div>,
    picked: Option<&(FocusHandle, Place)>,
    cx: &App,
) -> Stateful<gpui::Div> {
    match picked {
        Some((focus, place)) => {
            (el.track_focus(focus).shadow(focus_ring(cx))).child(note_place(place))
        }
        None => el,
    }
}

/// The line under `of` that says what the keys do.
pub(super) fn hint(of: &Entity<MessageBox>, cx: &App) -> Option<AnyElement> {
    let keys = of.read(cx).pick_keys()?;
    let t = *Theme::of(cx);
    let c = t.colors;
    let chip = |child: AnyElement| {
        div()
            .flex_none()
            .h(px(18.))
            .min_w(px(18.))
            .px(px(4.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.border)
            .bg(c.bg_tertiary)
            .text_color(c.text_normal)
            .child(child)
    };
    let part = |chips: Vec<AnyElement>, words: Key| {
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .children(chips.into_iter().map(chip))
            .child(Text::new(words).resolve())
    };
    let enter = if keys.folded {
        Key::PickShow
    } else {
        Key::PickMenu
    };
    let name = |s: &'static str| vec![s.into_any_element()];
    let arrow = |i| icon(i).size(px(11.)).into_any_element();
    let arrows = vec![arrow(IconName::ArrowUp), arrow(IconName::ArrowDown)];
    Some(
        div()
            .debug_selector(|| "pick-hint".into())
            .pt(t.space.s2)
            .flex()
            .flex_wrap()
            .gap(t.space.s3)
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .child(part(arrows, Key::PickMove))
            .child(part(name("Enter"), enter))
            .when(keys.reply, |d| d.child(part(name("R"), Key::PickReply)))
            .when(keys.edit, |d| d.child(part(name("E"), Key::PickEdit)))
            .child(part(name("Esc"), Key::PickBack))
            .into_any_element(),
    )
}
