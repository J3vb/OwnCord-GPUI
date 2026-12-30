//! What the settings search marks on the open page: every label, note and
//! heading drawn through [`marked`], as the current client's
//! (J3vb/OwnCord `Client/src/features/settings/settingsSearch.ts`). The
//! first hit is brought into view once after the words or the page change.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Global, HighlightStyle, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, ScrollHandle, SharedString, Styled as _, StyledText, Window,
    canvas, div, px,
};
use owncord_ui::{Key, Text, Theme};

use crate::SettingsWindow;

/// The words looked for, as they are compared: trimmed, ASCII lower case.
/// Empty means no search.
#[must_use]
pub fn normalized(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// Where `query` ([`normalized`]) stands in `text`, whatever the case.
fn hits(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    // ASCII lower case keeps every byte in its place.
    text.to_ascii_lowercase()
        .match_indices(query)
        .map(|(at, m)| at..at + m.len())
        .collect()
}

/// Whether `text` has `query` ([`normalized`]) in it.
#[must_use]
pub fn found_in(text: &str, query: &str) -> bool {
    text.to_ascii_lowercase().contains(query)
}

/// Whether the words looked for stand in one of `labels`.
pub(crate) fn sought(labels: &[Key], cx: &App) -> bool {
    cx.try_global::<Search>().is_some_and(|search| {
        !search.query.is_empty()
            && (labels.iter()).any(|&k| found_in(&Text::new(k).resolve(), &search.query))
    })
}

/// The search of the settings window that is open.
struct Search {
    query: String,
    scroll: ScrollHandle,
    /// The next hit drawn is brought into view.
    jump: Rc<Cell<bool>>,
}

impl Global for Search {}

/// Marks `query` ([`normalized`]) on the page that `scroll` scrolls and
/// brings its first hit into view; an empty one marks nothing.
pub(crate) fn mark(query: String, scroll: &ScrollHandle, cx: &mut App) {
    let jump = Rc::new(Cell::new(!query.is_empty()));
    cx.set_global(Search {
        query,
        scroll: scroll.clone(),
        jump,
    });
}

impl SettingsWindow {
    /// Whether the page leaves out the row or heading `label` on this PC.
    pub(crate) fn left_out(&self, label: Key) -> bool {
        match label {
            Key::ShareHeading
            | Key::ShareSetMode
            | Key::ShareSetQuality
            | Key::ShareSetFps
            | Key::ShareSetCursor
            | Key::ShareSetCopy => !self.actions.can_share_screens(),
            Key::GraphicsCard => self.cards.0.is_empty(),
            Key::ShareSetWindowsPicker => !cfg!(windows),
            Key::LaunchAtLogin => self.advanced.launch_at_login().is_none(),
            _ => false,
        }
    }
}

/// How far to scroll so that `hit` stands in the middle of `view`, within
/// what there is to scroll (`offset` runs from 0 down to `-max`).
fn centred(view: Bounds<Pixels>, hit: Bounds<Pixels>, offset: Pixels, max: Pixels) -> Pixels {
    let by = view.center().y - hit.center().y;
    (offset + by).clamp(-max, px(0.))
}

fn bring_into_view(
    scroll: &ScrollHandle,
    hit: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let view = scroll.bounds();
    // A hit above the scrolled part (the sample chat) shows already.
    if window.content_mask().bounds.top() < view.top() {
        return false;
    }
    let mut offset = scroll.offset();
    let y = centred(view, hit, offset.y, scroll.max_offset().y);
    if y != offset.y {
        offset.y = y;
        scroll.set_offset(offset);
        window.defer(cx, |window, _| window.refresh());
    }
    true
}

/// `text` with the words looked for marked in it.
#[must_use]
pub fn marked(text: SharedString, cx: &App) -> AnyElement {
    let Some(search) = cx.try_global::<Search>() else {
        return text.into_any_element();
    };
    let hits = hits(&text, &search.query);
    if hits.is_empty() {
        return text.into_any_element();
    }
    let mut fill = Theme::of(cx).colors.yellow;
    fill.a = 0.4;
    let style = HighlightStyle {
        background_color: Some(fill),
        ..HighlightStyle::default()
    };
    let (scroll, jump) = (search.scroll.clone(), Rc::clone(&search.jump));
    let name = text.clone();
    let styled = StyledText::new(text).with_highlights(hits.into_iter().map(|r| (r, style)));
    div()
        .debug_selector(move || format!("settings-hit-{name}"))
        .relative()
        .child(styled)
        .child(
            canvas(
                move |bounds, window, cx| {
                    if jump.get() && bring_into_view(&scroll, bounds, window, cx) {
                        jump.set(false);
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn hits_are_found_in_any_case_and_keep_their_place() {
        assert_eq!(hits("Font size, FONT", "font"), [0..4, 11..15]);
        assert_eq!(
            hits("Größe, Größe", "e, gr"),
            vec![Range { start: 6, end: 11 }]
        );
        assert!(hits("Font size", "").is_empty());
        assert_eq!(normalized("  Font "), "font");
        assert!(found_in("Two-factor", "two-f"));
    }

    #[test]
    fn a_hit_is_centred_within_what_scrolls() {
        let view = Bounds::new(point(px(0.), px(100.)), size(px(300.), px(400.)));
        let hit = |y: f32| Bounds::new(point(px(0.), px(y)), size(px(300.), px(20.)));
        assert_eq!(centred(view, hit(890.), px(0.), px(2000.)), px(-600.));
        assert_eq!(centred(view, hit(110.), px(0.), px(2000.)), px(0.), "top");
        assert_eq!(centred(view, hit(890.), px(0.), px(250.)), px(-250.), "end");
        assert_eq!(centred(view, hit(290.), px(-50.), px(2000.)), px(-50.));
    }
}
