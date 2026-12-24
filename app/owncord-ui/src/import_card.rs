//! The import card (`docs/design.md` UI-34): the current client's servers
//! offered, and the result after an import. The sign-in screen and
//! Settings > Advanced draw the same card, each with its own handlers.

use gpui::{
    AnyElement, App, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};

use crate::kit::{IconName, icon};
use crate::theme::{avatar_color, avatar_initial};
use crate::{Button, ButtonKind, Key, Text, Theme, UserText, streamer};

/// Rows listed before "+N more".
pub const SHOWN_ROWS: usize = 5;

/// A server the current client has saved, offered for import (UI-34).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportServer {
    /// Its server key.
    pub key: SharedString,
    /// The name it has there.
    pub name: SharedString,
    /// Its address.
    pub address: SharedString,
}

/// What an import did with one offered server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportRowState {
    /// Added to the saved servers.
    Imported,
    /// Already saved here; left as it is.
    AlreadyHere,
    /// Not added (the list is full, or its file is not saved this run).
    Skipped,
}

/// The result of an import, per offered server in offer order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportDone {
    /// Each offered server and what happened to it.
    pub rows: Vec<(ImportServer, ImportRowState)>,
    /// Some trusted certificates or voice keys could not be read or kept.
    pub pins_missed: bool,
    /// How many settings came over from the current client.
    pub settings: usize,
}

impl ImportDone {
    /// How many rows are in `state`.
    #[must_use]
    pub fn count(&self, state: ImportRowState) -> usize {
        self.rows.iter().filter(|(_, s)| *s == state).count()
    }
}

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
                        .child(streamer::server_name(
                            &server.key,
                            UserText::new(server.name.clone()).0,
                            cx,
                        )),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(streamer::cover(UserText::new(server.address.clone()).0, cx)),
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
/// Import; `busy` disables Import.
pub fn offer(
    offer: &[ImportServer],
    busy: bool,
    not_now: impl Fn(&mut Window, &mut App) + 'static,
    import: impl Fn(&mut Window, &mut App) + 'static,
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
    frame("import-card", c.accent, cx)
        .child(heading(
            IconName::Download,
            c.accent_text,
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
            c.text_positive,
            Key::ImportPinsCome,
            cx,
        ))
        .child(note(
            IconName::KeyRound,
            c.text_warning,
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
                    .on_click(not_now),
                )
                .child(
                    Button::new("import-now", ButtonKind::Primary, button)
                        .disabled(busy)
                        .on_click(import),
                ),
        )
        .into_any_element()
}

/// "2 servers imported, 1 already here".
fn done_title(imported: usize, already: usize) -> String {
    let mut title = match imported {
        0 => Text::new(Key::ImportDoneNone),
        1 => Text::new(Key::ImportDoneImportedOne),
        n => Text::new(Key::ImportDoneImported).arg("count", n.to_string()),
    }
    .resolve()
    .to_string();
    if already > 0 {
        let here = Text::new(Key::ImportDoneAlready).arg("count", already.to_string());
        title.push_str(&here.resolve());
    }
    title
}

/// The result: counts, each row's mark, the note and Done.
pub fn done(
    done: &ImportDone,
    close: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let imported = done.count(ImportRowState::Imported);
    let title = done_title(imported, done.count(ImportRowState::AlreadyHere));
    frame("import-done", c.green, cx)
        .child(heading(
            IconName::CircleCheck,
            c.text_positive,
            SharedString::from(title),
            cx,
        ))
        .children(done.rows.iter().map(|(server, state)| {
            let mark = match state {
                ImportRowState::Imported => (Key::ImportRowImported, c.text_positive),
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
        .when(imported > 0, |card| {
            card.child(
                div()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(Text::new(Key::ImportDoneNote).resolve()),
            )
        })
        .when(imported > 0 || done.settings > 0, |card| {
            card.child(
                div()
                    .debug_selector(|| "import-left".into())
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(Text::new(Key::ImportDoneLeft).resolve()),
            )
        })
        .child(
            div().flex().justify_end().child(
                Button::new(
                    "import-done-close",
                    ButtonKind::Secondary,
                    Text::new(Key::ImportDone),
                )
                .on_click(close),
            ),
        )
        .into_any_element()
}

/// The link under Add Server that brings the offer back.
pub fn link(open: impl Fn(&mut Window, &mut App) + 'static, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    crate::pressable(div().id("import-link"), cx)
        .debug_selector(|| "import-link".into())
        .pt(t.space.s2)
        .flex()
        .justify_center()
        .cursor_pointer()
        .text_size(t.text.sm)
        .text_color(t.colors.text_link)
        .underline()
        .child(Text::new(Key::ImportLink).resolve())
        .on_click(move |_, window, cx| open(window, cx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::done_title;

    #[test]
    fn an_import_that_brings_nothing_says_so() {
        assert_eq!(done_title(0, 3), "No servers imported, 3 already here");
        assert_eq!(done_title(0, 0), "No servers imported");
        assert_eq!(done_title(1, 0), "1 server imported");
        assert_eq!(done_title(2, 1), "2 servers imported, 1 already here");
    }
}
