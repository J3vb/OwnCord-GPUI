//! The keyboard on the files of the media window: they are one stop for Tab,
//! the arrows go to another file and Enter presses it. Only the rows in view
//! are drawn, so the place is kept here and not in a `RowFocus`.

use gpui::{
    Context, FocusHandle, InteractiveElement as _, KeyDownEvent, ParentElement as _, Stateful,
    Styled as _, Window, div,
};
use owncord_ui::focus_ring;
use owncord_viewmodel::media_pages::MediaRow;

use super::media_window::MediaWindow;

/// Where the keyboard is among the files.
pub(super) struct FileKeys {
    pub(super) focus: FocusHandle,
    at: usize,
}

impl FileKeys {
    pub(super) fn new(cx: &gpui::App) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            at: 0,
        }
    }

    /// The keyboard goes on from the `n`th file.
    pub(super) fn go_to(&mut self, n: usize) {
        self.at = n;
    }
}

/// The file `key` goes to from file `at`; a month's last row may be shorter
/// than the others.
fn moved(key: &str, at: usize, rows: &[MediaRow]) -> Option<usize> {
    let files: Vec<(usize, usize)> = rows
        .iter()
        .filter_map(|r| match r {
            MediaRow::Items(from, to) => Some((*from, *to)),
            MediaRow::Month(..) => None,
        })
        .collect();
    let last = files.last()?.1.checked_sub(1)?;
    let at = at.min(last);
    let here = files.iter().position(|(_, to)| at < *to)?;
    let column = at.checked_sub(files.get(here)?.0)?;
    let in_row = |row: Option<usize>| {
        row.and_then(|row| files.get(row))
            .map_or(at, |(from, to)| (from + column).min(to.saturating_sub(1)))
    };
    Some(match key {
        "left" => at.saturating_sub(1),
        "right" => (at + 1).min(last),
        "up" => in_row(here.checked_sub(1)),
        "down" => in_row(here.checked_add(1)),
        "home" => 0,
        "end" => last,
        _ => return None,
    })
}

impl MediaWindow {
    /// A key while the files have the keyboard.
    pub(super) fn file_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.keystroke.modifiers.modified() || !self.keys.focus.is_focused(window) {
            return;
        }
        let key = ev.keystroke.key.as_str();
        if matches!(key, "enter" | "space") {
            let Some(item) = self.pages.items().get(self.keys.at) else {
                return;
            };
            let (file, message) = (item.attachment.id.clone(), item.message_id);
            self.press(&file, message, cx);
        } else {
            let Some(to) = moved(key, self.keys.at, &self.rows) else {
                return;
            };
            self.keys.at = to;
            let holds = |r: &MediaRow| matches!(r, MediaRow::Items(a, b) if (*a..*b).contains(&to));
            if let Some(row) = self.rows.iter().position(holds) {
                self.drawn.list().scroll_to_reveal_item(row);
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// The ring on `el`, the `n`th file, while the keyboard is on it.
    pub(super) fn ringed(
        &self,
        el: Stateful<gpui::Div>,
        n: usize,
        window: &Window,
        cx: &gpui::App,
    ) -> Stateful<gpui::Div> {
        let at = self.keys.at.min(self.pages.items().len().saturating_sub(1));
        if n != at || !self.keys.focus.is_focused(window) || !window.last_input_was_keyboard() {
            return el;
        }
        // Over the picture, which would hide a ring of the element's own.
        let ring = div().absolute().inset_0().shadow(focus_ring(cx));
        el.relative()
            .child(ring.debug_selector(|| "media-ring".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrows_stay_inside_the_grid_and_its_columns() {
        // Three in a row, and a month that ends after two.
        let rows = [
            MediaRow::Month("2026-12".into(), 0),
            MediaRow::Items(0, 3),
            MediaRow::Items(3, 5),
            MediaRow::Month("2026-11".into(), 5),
            MediaRow::Items(5, 8),
        ];
        let to = |key, at| moved(key, at, &rows).unwrap();
        assert_eq!([to("right", 2), to("left", 3), to("left", 0)], [3, 2, 0]);
        assert_eq!([to("down", 1), to("down", 2), to("down", 4)], [4, 4, 6]);
        assert_eq!([to("up", 7), to("up", 5), to("up", 2)], [4, 3, 2]);
        assert_eq!([to("right", 7), to("down", 6)], [7, 6]);
        assert_eq!([to("home", 5), to("end", 1)], [0, 7]);
        assert_eq!(moved("a", 0, &rows), None);
        assert_eq!(moved("down", 0, &[]), None);
        assert_eq!(moved("left", 20, &rows), Some(6), "files went away");
    }
}
