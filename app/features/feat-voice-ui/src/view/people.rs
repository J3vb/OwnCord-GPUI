//! The people without video: a card for each, all of them as cards or in a
//! strip beside the tiles.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::UserId;
use owncord_services::{Person, opens_profile};
use owncord_ui::kit::context_menu;
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{RowFocus, Theme, opens_person};
use owncord_viewmodel::{PackRect, TileKey};

use super::call_view::CallView;
use super::tile::{name_plate, tile_id};

/// The width of a card in the strip, and its height.
const CARD: (f32, f32) = (132., 80.);
/// The same where nobody shows video.
const BIG_CARD: (f32, f32) = (224., 150.);

impl CallView {
    /// Somebody without video, as large as `area` or its parent. A click
    /// opens their profile, a right click their menu.
    pub(super) fn person_card(
        &self,
        user: UserId,
        size: f32,
        area: Option<(f32, f32)>,
        rows: &RowFocus,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let person = self.grid(cx).person(user).cloned();
        let speaking = person.as_ref().is_some_and(|p| p.speaking);
        let id = tile_id(TileKey::Person(user));
        let selector = id.clone();
        let focus = rows.row(id.clone(), cx);
        let card = focus
            .framed(div().id(id))
            .debug_selector(move || format!("tile-{selector}"))
            .flex_none()
            .map(|d| match area {
                Some((w, h)) => d.w(px(w)).h(px(h)),
                None => d.size_full(),
            })
            .rounded(t.radius.md)
            .overflow_hidden()
            .bg(c.bg_secondary)
            .border_2()
            .border_color(if speaking { c.green } else { c.border })
            .focus_visible(move |s| s.border_color(c.focus_ring))
            .child(self.face(person.as_ref(), size, cx))
            .child(name_plate(person.as_ref(), (false, false), cx));
        let Some((session, _)) = self.grid(cx).place() else {
            return card.into_any_element();
        };
        let person = Person { session, user };
        let card = opens_person(
            card.hover(move |s| s.border_color(c.border_strong)),
            opens_profile(person),
        );
        let me = cx.entity().downgrade();
        context_menu(card, move |cx| {
            let entries = me.read_with(cx, |v, cx| v.person_entries(&me, person, cx));
            entries.unwrap_or_default()
        })
        .into_any_element()
    }

    /// Everybody as cards: nobody shows video.
    pub(crate) fn people_cards(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let users: Vec<UserId> = self.grid(cx).without_video().map(|p| p.user).collect();
        div()
            .id("call-cards")
            .debug_selector(|| "call-cards".into())
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            // Centred while they fit, scrolled from the start when not.
            .child(div().flex_1())
            .child(
                div()
                    .flex_none()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(t.space.s2)
                    .children(
                        (users.into_iter())
                            .map(|u| self.person_card(u, 56., Some(BIG_CARD), &self.people, cx)),
                    ),
            )
            .child(div().flex_1())
            .with_bar_of(self.people.scroll(), Bar::List)
            .into_any_element()
    }

    /// The strip with the people without video.
    pub(crate) fn people_strip(
        &self,
        area: PackRect,
        side: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let users: Vec<UserId> = self.grid(cx).without_video().map(|p| p.user).collect();
        let cards: Vec<_> = users
            .into_iter()
            .map(|u| self.person_card(u, 36., Some(CARD), &self.people, cx))
            .collect();
        div()
            .id("call-strip")
            .debug_selector(|| "call-strip".into())
            .absolute()
            .left(px(area.x))
            .top(px(area.y))
            .w(px(area.width))
            .h(px(area.height))
            .p(t.space.s2)
            .flex()
            .gap(t.space.s2)
            .map(|d| {
                if side {
                    d.flex_col().items_center().overflow_y_scroll()
                } else {
                    d.items_center().overflow_x_scroll()
                }
            })
            // Centred while they fit, scrolled from the start when not.
            .child(div().flex_1())
            .children(cards)
            .child(div().flex_1())
            .into_any_element()
    }
}
