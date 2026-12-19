//! The import card at the top of the saved-server list (`docs/design.md`
//! UI-34): the current client's servers offered once on a first start with
//! none saved, and the result after an import.

use gpui::{
    AnyElement, App, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, div,
    prelude::FluentBuilder as _, px,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::theme::{avatar_color, avatar_initial};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText};

use crate::backend::{ImportDone, ImportRowState, ImportServer};
use crate::view::ConnectView;

/// Rows listed before "+N more".
pub const SHOWN_ROWS: usize = 5;

/// What the card shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ImportCard {
    /// No card.
    #[default]
    Hidden,
    /// The offer: Not now or Import.
    Offer,
    /// The result of an import.
    Done(ImportDone),
}

fn frame(id: &'static str, colour: Hsla, cx: &App) -> gpui::Stateful<gpui::Div> {
    let t = Theme::of(cx);
    div()
        .id(id)
        .debug_selector(move || id.into())
        .mx(t.space.s2)
        .mb(t.space.s2)
        .p(t.space.s3)
        .rounded(t.radius.md)
        .border_1()
        .border_color(colour)
        .bg(colour.opacity(0.06))
        .flex()
        .flex_col()
        .gap(t.space.s2)
}

fn heading(glyph: IconName, colour: Hsla, label: SharedString, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .child(icon(glyph).size(px(16.)).text_color(colour))
        .child(
            div()
                .font_weight(FontWeight::BOLD)
                .text_size(t.text.md)
                .text_color(t.colors.header_primary)
                .child(label),
        )
        .into_any_element()
}

fn server_line(server: &ImportServer, mark: Option<(Key, Hsla)>, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let name = server.name.to_string();
    div()
        .flex()
        .items_center()
        .gap(t.space.s3)
        .child(
            div()
                .flex_none()
                .size(px(26.))
                .rounded(t.radius.sm)
                .bg(avatar_color(&name))
                .flex()
                .items_center()
                .justify_center()
                .text_color(c.on_fill)
                .font_weight(FontWeight::BOLD)
                .text_size(t.text.sm)
                .child(avatar_initial(&name)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(t.text.sm)
                        .text_color(c.header_primary)
                        .child(UserText::new(server.name.clone()).0),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(UserText::new(server.address.clone()).0),
                ),
        )
        .when_some(mark, |d, (key, colour)| {
            d.child(
                div()
                    .flex_none()
                    .debug_selector({
                        let k = server.key.clone();
                        move || format!("import-row-{k}")
                    })
                    .text_size(t.text.xs)
                    .text_color(colour)
                    .child(Text::new(key).resolve()),
            )
        })
        .into_any_element()
}

fn note(glyph: IconName, colour: Hsla, key: Key, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .text_size(t.text.sm)
        .text_color(t.colors.text_normal)
        .child(icon(glyph).size(px(14.)).text_color(colour))
        .child(Text::new(key).resolve())
        .into_any_element()
}

/// The offer: the first [`SHOWN_ROWS`] servers, the two notes, Not now and
/// Import; Import waits while a sign-in runs.
pub fn offer(
    offer: &[ImportServer],
    me: &WeakEntity<ConnectView>,
    busy: bool,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let n = offer.len();
    let found = if n == 1 {
        Text::new(Key::ImportFoundOne)
    } else {
        Text::new(Key::ImportFound).arg("count", n.to_string())
    };
    let button = if n == 1 {
        Text::new(Key::ImportButtonOne)
    } else {
        Text::new(Key::ImportButton).arg("count", n.to_string())
    };
    let (later, now) = (me.clone(), me.clone());
    frame("import-card", c.accent, cx)
        .child(heading(
            IconName::Download,
            c.accent,
            Text::new(Key::ImportTitle).resolve(),
            cx,
        ))
        .child(
            div()
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .child(found.resolve()),
        )
        .children(
            offer
                .iter()
                .take(SHOWN_ROWS)
                .map(|s| server_line(s, None, cx)),
        )
        .when(n > SHOWN_ROWS, |d| {
            d.child(
                div().text_size(t.text.sm).text_color(c.text_muted).child(
                    Text::new(Key::ImportMore)
                        .arg("count", (n - SHOWN_ROWS).to_string())
                        .resolve(),
                ),
            )
        })
        .child(note(
            IconName::ShieldCheck,
            c.green,
            Key::ImportPinsCome,
            cx,
        ))
        .child(note(
            IconName::KeyRound,
            c.yellow,
            Key::ImportNoPasswords,
            cx,
        ))
        .child(
            div()
                .flex()
                .justify_end()
                .gap(t.space.s2)
                .child(
                    Button::new(
                        "import-not-now",
                        ButtonKind::Secondary,
                        Text::new(Key::ImportNotNow),
                    )
                    .on_click(move |_, cx| {
                        later.update(cx, |v, cx| v.decline_import(cx)).ok();
                    }),
                )
                .child(
                    Button::new("import-now", ButtonKind::Primary, button)
                        .disabled(busy)
                        .on_click(move |window, cx| {
                            now.update(cx, |v, cx| v.import_now(window, cx)).ok();
                        }),
                ),
        )
        .into_any_element()
}

/// The result: counts, each row's mark, the note and Done.
pub fn done(done: &ImportDone, me: &WeakEntity<ConnectView>, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let imported = done.count(ImportRowState::Imported);
    let already = done.count(ImportRowState::AlreadyHere);
    let mut title = if imported == 1 {
        Text::new(Key::ImportDoneImportedOne).resolve().to_string()
    } else {
        Text::new(Key::ImportDoneImported)
            .arg("count", imported.to_string())
            .resolve()
            .to_string()
    };
    if already > 0 {
        title.push_str(
            &Text::new(Key::ImportDoneAlready)
                .arg("count", already.to_string())
                .resolve(),
        );
    }
    let close = me.clone();
    frame("import-done", c.green, cx)
        .child(heading(
            IconName::CircleCheck,
            c.green,
            SharedString::from(title),
            cx,
        ))
        .children(done.rows.iter().map(|(server, state)| {
            let mark = match state {
                ImportRowState::Imported => (Key::ImportRowImported, c.green),
                ImportRowState::AlreadyHere => (Key::ImportRowAlready, c.text_muted),
                ImportRowState::Skipped => (Key::ImportRowSkipped, c.text_warning),
            };
            server_line(server, Some(mark), cx)
        }))
        .when(done.settings > 0, |card| {
            card.child(
                div()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(Text::new(Key::ImportDoneSettings).resolve()),
            )
        })
        .when(done.pins_missed, |card| {
            card.child(
                div()
                    .text_size(t.text.sm)
                    .text_color(c.text_warning)
                    .child(Text::new(Key::ImportDonePinsMissed).resolve()),
            )
        })
        .child(
            div()
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .child(Text::new(Key::ImportDoneNote).resolve()),
        )
        .child(
            div().flex().justify_end().child(
                Button::new(
                    "import-done-close",
                    ButtonKind::Secondary,
                    Text::new(Key::ImportDone),
                )
                .on_click(move |_, cx| {
                    close.update(cx, |v, cx| v.close_import(cx)).ok();
                }),
            ),
        )
        .into_any_element()
}

/// The link under Add Server that brings the offer back.
pub fn link(me: &WeakEntity<ConnectView>, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let me = me.clone();
    div()
        .id("import-link")
        .debug_selector(|| "import-link".into())
        .pt(t.space.s2)
        .flex()
        .justify_center()
        .cursor_pointer()
        .text_size(t.text.sm)
        .text_color(t.colors.text_link)
        .underline()
        .child(Text::new(Key::ImportLink).resolve())
        .on_click(move |_, _, cx| {
            me.update(cx, |v, cx| v.open_import(cx)).ok();
        })
        .into_any_element()
}
