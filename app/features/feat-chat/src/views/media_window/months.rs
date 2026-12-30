//! The months at the right of the files.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};
use owncord_ui::Theme;
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_viewmodel::media_pages::month_label;

use super::MediaWindow;

/// The width of the rail of months.
pub(super) const RAIL: f32 = 76.;

impl MediaWindow {
    /// The rail of the months that hold files; a press starts the list there.
    pub(super) fn month_rail(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.pages.months().is_empty() {
            return None;
        }
        let t = *Theme::of(cx);
        let rail = div()
            .id("media-months")
            .on_key_down(cx.listener(|this, ev, window, cx| {
                if this.month_keys.on_key(ev, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .flex_none()
            .w(px(RAIL))
            .h_full()
            .overflow_y_scroll()
            .px(px(8.))
            .pb(px(12.))
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(t.colors.border)
            .children(self.month_list(cx))
            .with_bar_of(self.month_keys.scroll(), Bar::List);
        Some(rail.into_any_element())
    }

    fn month_list(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let picked = self.pages.query().month.clone();
        let mut out = Vec::new();
        let mut year = "";
        self.month_keys.begin();
        for (ix, m) in self.pages.months().iter().enumerate() {
            let of = m.month.split('-').next().unwrap_or_default();
            if of != year {
                year = of;
                let heading = div()
                    .px(px(4.))
                    .pt(px(8.))
                    .pb(px(4.))
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.header_secondary)
                    .child(SharedString::from(of.to_owned()));
                out.push(heading.into_any_element());
            }
            let on = picked.as_ref() == Some(&m.month);
            let month = m.month.clone();
            let key = SharedString::from(m.month.clone());
            let row = self.month_keys.row(key, cx);
            out.push(
                (row.on(div().id(("media-month", ix)), cx))
                    .debug_selector(move || format!("media-month-{ix}"))
                    .flex()
                    .justify_between()
                    .gap(px(4.))
                    .p(px(4.))
                    .rounded(t.radius.sm)
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .cursor_pointer()
                    .when(on, |d| d.bg(c.bg_active).text_color(c.text_normal))
                    .when(!on, |d| {
                        d.hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.jump(&month, cx)))
                    .child(month_label(&m.month, true).unwrap_or_default())
                    .child(div().child(m.count.to_string()))
                    .into_any_element(),
            );
        }
        self.month_keys.end(None);
        out
    }
}
