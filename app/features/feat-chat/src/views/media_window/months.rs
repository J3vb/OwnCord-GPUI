//! The list of months beside the files.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};
use owncord_ui::Theme;
use owncord_viewmodel::media_pages::month_label;

use super::MediaWindow;

impl MediaWindow {
    /// The months that hold files; a press starts the list there.
    pub(super) fn month_list(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let months = self.pages.months();
        let t = *Theme::of(cx);
        let c = t.colors;
        let picked = self.pages.query().month.clone();
        let mut out = Vec::new();
        let mut year = "";
        self.month_keys.begin();
        for (ix, m) in months.iter().enumerate() {
            let of = m.month.split('-').next().unwrap_or_default();
            if of != year {
                year = of;
                let heading = div()
                    .px(t.space.s2)
                    .pt(t.space.s1)
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.text_muted)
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
                    .px(t.space.s2)
                    .py(px(2.))
                    .rounded(t.radius.sm)
                    .text_size(t.text.sm)
                    .text_color(if on { c.text_normal } else { c.text_muted })
                    .cursor_pointer()
                    .when(on, |d| d.bg(c.bg_active))
                    .when(!on, |d| {
                        d.hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.jump(&month, cx)))
                    .child(month_label(&m.month, true).unwrap_or_default())
                    .child(div().text_color(c.text_muted).child(m.count.to_string()))
                    .into_any_element(),
            );
        }
        self.month_keys.end(None);
        out
    }
}
