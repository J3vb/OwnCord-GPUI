//! A message picked with the keyboard (UI-143): Shift+Tab in a message box
//! picks the newest message in view, the arrows go to another one, and a line
//! under the box says what the keys do.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement as _,
    Keystroke, ParentElement as _, Stateful, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::{MessageKey, MessageRow};
use owncord_ui::kit::{IconName, icon, menu_focused, open_menu};
use owncord_ui::{Key, MessageListEvent, Text, Theme, focus_ring};
use owncord_viewmodel::{Fold, MessageWindow};

use super::message_actions::Shown;
use super::message_box::MessageBox;
use super::shell::ServerShell;

/// The picked message. Its row has the focus.
pub(crate) struct Picked {
    row: Arc<MessageRow>,
    shown: Shown,
    focus: FocusHandle,
    _events: [Subscription; 2],
}

/// What the keys do with the picked message besides the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PickKeys {
    pub(crate) reply: bool,
    pub(crate) edit: bool,
}

/// Whether row `ix` is a message to see: a folded one is not.
fn shows(held: &MessageWindow, ix: usize) -> bool {
    matches!(held.fold_at(ix), Fold::None | Fold::Head { open: true, .. })
}

impl Picked {
    /// What the row of the message shows of it.
    pub(super) fn shown(&self) -> impl PartialEq + use<> {
        (self.row.key, self.row.channel, self.focus.clone())
    }
}

impl ServerShell {
    /// The key of the picked message (tests).
    pub fn picked_message(&self) -> Option<MessageKey> {
        self.picked.as_ref().map(|p| p.row.key)
    }

    /// The focus of the picked message, if `row` is it.
    pub(super) fn picked_row(&self, row: &MessageRow) -> Option<&FocusHandle> {
        let p = self.picked.as_ref()?;
        (p.row.key == row.key && p.row.channel == row.channel).then_some(&p.focus)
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
        if m.control || m.alt || m.platform || m.function {
            return false;
        }
        let Some(p) = (self.picked.as_ref()).filter(|p| p.focus.is_focused(window)) else {
            return m.shift && k.key == "tab" && self.pick_newest(window, cx);
        };
        if m.shift {
            return false;
        }
        let (row, to) = {
            let held = p.shown.list.read(cx).window().read(cx);
            let rows = held.rows();
            let shown = |ix: &usize| shows(held, *ix);
            let here = rows.iter().position(|r| r.row.key == p.row.key);
            // The row as it is now: it may have changed since it was picked.
            let row = here.and_then(|at| rows.get(at)).map_or(&p.row, |r| &r.row);
            let to = match (k.key.as_str(), here) {
                ("up", Some(at)) => (0..at).rev().find(shown).or(here),
                ("down", Some(at)) => (at + 1..rows.len()).find(shown).or(here),
                ("home", _) => (0..rows.len()).find(shown),
                ("end", _) => (0..rows.len()).rev().find(shown),
                _ => None,
            };
            let to = to.and_then(|to| rows.get(to)).map(|r| Arc::clone(&r.row));
            (Arc::clone(row), to)
        };
        if let Some(to) = to {
            self.go_to(to, cx);
            return true;
        }
        match k.key.as_str() {
            "enter" => {
                // Nothing opens for a line that offers nothing.
                if !self
                    .message_menu(&cx.entity().downgrade(), &row, cx)
                    .is_empty()
                {
                    open_menu(window, cx);
                }
            }
            "escape" | "tab" => self.back_to_box(window, cx),
            "e" if self.gates_for(&row, cx).can.edit => self.start_edit(&row, window, cx),
            _ => {
                let items = self.message_menu(&cx.entity().downgrade(), &row, cx);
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
        let row = {
            let list = shown.list.read(cx);
            let newest = list.newest_in_view();
            let held = list.window().read(cx);
            let rows = held.rows();
            let at = (rows.iter().position(|r| Some(r.row.key) == newest))
                .unwrap_or(rows.len().saturating_sub(1));
            let at = (0..=at).rev().find(|ix| shows(held, *ix));
            at.and_then(|at| rows.get(at)).map(|r| Arc::clone(&r.row))
        };
        let Some(row) = row else {
            return false;
        };
        let focus = cx.focus_handle().tab_stop(true);
        let events = [
            cx.on_blur(&focus, window, Self::settle_pick),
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

    fn pick_keys(&self, row: &Arc<MessageRow>, cx: &mut Context<Self>) -> PickKeys {
        let can = self.gates_for(row, cx).can;
        PickKeys {
            reply: can.reply,
            edit: can.edit,
        }
    }

    /// Ends the pick; the message box takes the keyboard back.
    fn back_to_box(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.picked else {
            return;
        };
        let message_box = p.shown.message_box.clone();
        // A menu or a dialog of the message keeps the focus it has.
        if p.focus.is_focused(window) {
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
        if !p.focus.is_focused(window) && !menu_focused(window, cx) {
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
    focus: Option<&FocusHandle>,
    cx: &App,
) -> Stateful<gpui::Div> {
    match focus {
        Some(focus) => el.track_focus(focus).shadow(focus_ring(cx)),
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
            .child(part(name("Enter"), Key::PickMenu))
            .when(keys.reply, |d| d.child(part(name("R"), Key::PickReply)))
            .when(keys.edit, |d| d.child(part(name("E"), Key::PickEdit)))
            .child(part(name("Esc"), Key::PickBack))
            .into_any_element(),
    )
}
