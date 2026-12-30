//! The buttons of a profile: what the viewer can do with the person.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, InteractiveElement as _, IntoElement, ParentElement as _, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_services::people_chat;
use owncord_ui::kit::{IconName, MenuSide, tooltip};
use owncord_ui::theme::ThemeTokens;
use owncord_ui::{Button, ButtonKind, Key, MenuItem, Text};

use super::ProfileCard;
use crate::layer::{Profiles, is_me, offline, talk_off};

/// The side of a square button of the card.
const SQUARE: f32 = 32.;
/// Its picture.
const GLYPH: f32 = 16.;

impl ProfileCard {
    /// `button` opens the menu `items` builds; nothing when that is empty
    /// now.
    pub(super) fn menu(
        &self,
        id: &'static str,
        button: Button,
        items: impl Fn(&App) -> Vec<MenuItem> + 'static,
        cx: &App,
    ) -> Option<AnyElement> {
        let open = Rc::clone(&self.menu_open);
        let closed = move |open: &Cell<_>| {
            if open.get() == Some(id) {
                open.set(None);
            }
        };
        if items(cx).is_empty() {
            // Its menu went with it.
            closed(&open);
            return None;
        }
        let toggled = move |on, _: &mut Window, _: &mut App| {
            if on {
                open.set(Some(id));
            } else {
                closed(&open);
            }
        };
        let button = button.with_menu_at(MenuSide::Below, items, toggled);
        let named = div().debug_selector(move || id.into());
        Some(named.child(button).into_any_element())
    }

    /// The row under a card; nothing on the viewer's own.
    pub(super) fn actions(&self, t: &ThemeTokens, cx: &App) -> Option<Div> {
        let m = self.models.read(cx);
        if is_me(m, self.person, cx) {
            return None;
        }
        let off = talk_off(m, self.person, cx);
        let mention_off = people_chat(cx)
            .is_none_or(|chat| !chat.can_mention(self.person, cx))
            .then_some(Key::PersonMentionOff);
        let message = Button::new(
            "profile-message-button",
            ButtonKind::Primary,
            Text::new(Key::PersonMessage),
        )
        .leading_icon(IconName::Send)
        .full_width()
        .on_click(self.on(Profiles::message));
        let call = Button::new(
            "profile-call-button",
            ButtonKind::Ghost,
            Text::new(Key::PersonCall),
        )
        .leading_icon(IconName::Phone)
        .outlined(false, cx)
        .on_click(self.on(Profiles::call));
        let (block, offline) = self.block_label(cx);
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(14.))
                .pt(px(12.))
                .border_t_1()
                .border_color(t.colors.border)
                .child(shown("profile-message", off, message).flex_1())
                .child(shown("profile-call", off, call))
                .child(shown(
                    "profile-mention",
                    mention_off,
                    square(
                        "profile-mention-button",
                        IconName::AtSign,
                        Key::PersonMention,
                        cx,
                    )
                    .on_click(self.on(Profiles::mention)),
                ))
                .child(shown(
                    "profile-report",
                    None,
                    square(
                        "profile-report-button",
                        IconName::Flag,
                        Key::MenuReport,
                        cx,
                    )
                    .on_click(self.on(Profiles::report)),
                ))
                .child(shown(
                    "profile-block",
                    offline,
                    square("profile-block-button", IconName::Ban, block, cx)
                        .label_color(t.colors.text_danger)
                        .on_click(self.on(Profiles::toggle_block)),
                )),
        )
    }

    /// Report and Block, as wide as the panel beside a direct message: there
    /// writing and calling are in its bar.
    pub(super) fn panel_actions(&self, t: &ThemeTokens, cx: &App) -> Div {
        let m = self.models.read(cx);
        if is_me(m, self.person, cx) {
            return div();
        }
        let wide = |id: &'static str, why, button: Button| {
            shown(id, why, button.full_width())
                .rounded(t.radius.sm)
                .bg(t.colors.bg_primary)
        };
        let report = Button::new(
            "profile-report-button",
            ButtonKind::Ghost,
            Text::new(Key::MenuReport),
        )
        .leading_icon(IconName::Flag)
        .on_click(self.on(Profiles::report));
        let (block, offline) = self.block_label(cx);
        let block = Button::new("profile-block-button", ButtonKind::Ghost, Text::new(block))
            .label_color(t.colors.text_danger)
            .on_click(self.on(Profiles::toggle_block));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(wide("profile-report", None, report))
            .child(wide("profile-block", offline, block))
    }

    /// Block or Unblock, and why neither works now.
    fn block_label(&self, cx: &App) -> (Key, Option<Key>) {
        let m = self.models.read(cx);
        let blocked = (m.blocks.read(cx)).is_blocked(self.person.session, self.person.user);
        let label = if blocked {
            Key::PersonUnblock
        } else {
            Key::PersonBlock
        };
        (label, offline(m, self.person, cx))
    }
}

/// An outlined square button with a picture; `label` names it.
fn square(id: &'static str, glyph: IconName, label: Key, cx: &App) -> Button {
    Button::tool(id, glyph, Text::new(label), (SQUARE, GLYPH), cx).outlined(false, cx)
}

/// `button`, grey with the reason in its tooltip when `why` is given.
fn shown(id: &'static str, why: Option<Key>, button: Button) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.into())
        .when_some(why, |d, why| d.tooltip(tooltip(Text::new(why).resolve())))
        .child(button.disabled(why.is_some()))
}
