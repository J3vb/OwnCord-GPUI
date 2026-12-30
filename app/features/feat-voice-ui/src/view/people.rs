//! The people without video (UI-222): a card for each, all of them as cards or
//! in a strip beside the tiles. Their sizes are those of J3vb/OwnCord
//! (AGPL-3.0) `Client/src/styles/app/video.css`.

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::UserId;
use owncord_services::{Person, opens_profile};
use owncord_ui::kit::{calling, context_menu, scrim, tooltip};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Key, RowFocus, Text, Theme, opens_person};
use owncord_viewmodel::{Attendance, CallPerson, PackRect, TileKey};

use super::call_view::CallView;
use super::plate::{person_name, sound_badge};
use super::tile::{ring, tile_id};

/// The narrowest and the widest card where nobody shows video, and its share
/// of the room between.
const CARD: (f32, f32) = (140., 220.);
const CARD_SHARE: f32 = 0.3;
/// Its width over its height.
const CARD_SHAPE: f32 = 10. / 9.;
/// The space in it, and between it and the others.
const CARD_GAP: f32 = 12.;
/// The space around all of them.
const AROUND: f32 = 12.;

/// The width of a card in the strip below the tiles, and its height.
const LOW_CARD: (f32, f32) = (120., 76.);
/// The height of one in the strip beside them, and its picture.
const SIDE_CARD: (f32, f32) = (56., 40.);

/// Where somebody without video is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum PersonPlace {
    /// A card this wide: nobody shows video.
    Card(f32),
    /// The strip below the tiles.
    Below,
    /// The strip beside them.
    Beside,
    /// Among the tiles, this wide.
    Tile(f32),
}

impl PersonPlace {
    /// How large their picture is.
    fn avatar(self) -> f32 {
        match self {
            Self::Card(w) => (0.6 * (w - 2. * CARD_GAP)).min(80.),
            Self::Below => 0.55 * LOW_CARD.0,
            Self::Beside => SIDE_CARD.1,
            Self::Tile(w) => (0.55 * w).min(80.),
        }
    }
}

/// How wide a card is in `room`.
fn card_width(room: f32) -> f32 {
    (CARD_SHARE * (room - 2. * AROUND)).clamp(CARD.0, CARD.1)
}

impl CallView {
    /// Their picture: with a wave while the call rings at them, and faint
    /// while they are not in it.
    fn attending(&self, person: Option<&CallPerson>, size: f32, cx: &App) -> AnyElement {
        let face = self.avatar(person, size, cx);
        let Some(p) = person else {
            return face.into_any_element();
        };
        let id = p.user.get().unsigned_abs();
        match p.there {
            Attendance::Here => face.into_any_element(),
            Attendance::Ringing => calling(("tile-rings", id), face, cx),
            Attendance::Absent => div()
                .id(("tile-absent", id))
                .debug_selector(move || format!("tile-absent-{id}"))
                .opacity(0.4)
                .tooltip(tooltip(Text::new(Key::CallNotIn).resolve()))
                .child(face)
                .into_any_element(),
        }
    }

    /// Somebody without video at their `place`. A click opens their profile,
    /// a right click their menu.
    pub(super) fn person_card(
        &self,
        user: UserId,
        place: PersonPlace,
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
        let name = div()
            .debug_selector(|| "person-name".into())
            .min_w_0()
            .truncate()
            .text_size(t.text.sm)
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child(person_name(person.as_ref()));
        // On the picture's own ground, or under or beside it.
        let on_scrim = |name: gpui::Div, edge: f32| {
            name.absolute()
                .left(px(edge))
                .bottom(px(edge))
                .max_w(gpui::relative(0.9))
                .px(px(6.))
                .py(px(2.))
                .rounded(t.radius.sm)
                .bg(scrim())
                .text_color(gpui::white())
        };
        let plain = |name: gpui::Div| name.max_w_full().text_color(c.text_normal);
        let card = focus
            .framed(div().id(id))
            .debug_selector(move || format!("tile-{selector}"))
            .flex_none()
            .flex()
            .items_center()
            .map(|d| match place {
                PersonPlace::Card(w) => (d.w(px(w)).h(px(w / CARD_SHAPE)))
                    .flex_col()
                    .justify_center()
                    .gap(px(CARD_GAP))
                    .p(px(CARD_GAP)),
                PersonPlace::Below => (d.w(px(LOW_CARD.0)).h(px(LOW_CARD.1))).justify_center(),
                PersonPlace::Beside => (d.w_full().h(px(SIDE_CARD.0))).px(px(8.)).gap(px(8.)),
                PersonPlace::Tile(_) => d.size_full().justify_center(),
            })
            .rounded(t.radius.sm)
            .overflow_hidden()
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .when(speaking, |d| d.shadow(ring(c.text_positive)))
            .focus_visible(move |s| s.border_color(c.focus_ring))
            .child(self.attending(person.as_ref(), place.avatar(), cx))
            .child(match place {
                PersonPlace::Card(_) => plain(name),
                PersonPlace::Beside => plain(name).flex_1(),
                PersonPlace::Below => on_scrim(name, 4.),
                PersonPlace::Tile(_) => on_scrim(name, 8.),
            })
            .children(sound_badge(person.as_ref(), 8., cx));
        let Some((session, _)) = self.grid(cx).place() else {
            return card.into_any_element();
        };
        let person = Person { session, user };
        let card = opens_person(card, opens_profile(person));
        let me = cx.entity().downgrade();
        context_menu(card, move |cx| {
            let entries = me.read_with(cx, |v, cx| v.person_entries(&me, person, cx));
            entries.unwrap_or_default()
        })
        .into_any_element()
    }

    /// Everybody as cards: nobody shows video.
    pub(crate) fn people_cards(&self, cx: &mut Context<Self>) -> AnyElement {
        let place = PersonPlace::Card(card_width(self.width()));
        let users: Vec<UserId> = self.grid(cx).without_video().map(|p| p.user).collect();
        let cards: Vec<_> = (users.into_iter())
            .map(|u| self.person_card(u, place, &self.people, cx))
            .collect();
        div()
            .id("call-cards")
            .debug_selector(|| "call-cards".into())
            .size_full()
            .overflow_y_scroll()
            .p(px(AROUND))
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
                    .gap(px(CARD_GAP))
                    .children(cards),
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
        let place = if side {
            PersonPlace::Beside
        } else {
            PersonPlace::Below
        };
        let users: Vec<UserId> = self.grid(cx).without_video().map(|p| p.user).collect();
        let cards: Vec<_> = users
            .into_iter()
            .map(|u| self.person_card(u, place, &self.people, cx))
            .collect();
        div()
            .id("call-strip")
            .debug_selector(|| "call-strip".into())
            .absolute()
            .left(px(area.x))
            .top(px(area.y))
            .w(px(area.width))
            .h(px(area.height))
            .p(px(4.))
            .flex()
            .gap(px(6.))
            .map(|d| {
                if side {
                    d.flex_col().overflow_y_scroll()
                } else {
                    d.items_start().overflow_x_scroll()
                }
            })
            .children(cards)
            .into_any_element()
    }
}
