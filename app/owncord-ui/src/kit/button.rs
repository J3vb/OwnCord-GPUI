//! More ways to press a [`Button`].

use gpui::{App, Window};

use super::Button;

impl Button {
    /// As [`Self::on_click`], but the second press of a double click does
    /// nothing: for a button that takes its own row away, where the next row's
    /// button lies under the pointer by then.
    #[must_use]
    pub fn on_first_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.inner = self.inner.on_click(move |click, w, cx| {
            if click.click_count() <= 1 {
                f(w, cx);
            }
        });
        self
    }
}
