//! One row of the Security list: what it guards, how it stands and what to
//! do about it (J3vb/OwnCord `Client/src/features/settings/status.ts`).

use gpui::{
    AnyElement, FontWeight, InteractiveElement as _, ParentElement as _, Styled as _, div, px,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Theme};

use super::{AccountPage, Cx, INDENT, Line, Row, State, name_of, note, text};
use crate::search::marked;

/// The column of the rows' titles.
const TITLE_WIDTH: f32 = 190.;

impl AccountPage {
    pub(super) fn security_row(&self, line: Line, cx: &mut Cx) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (glyph, color) = match line.state {
            _ if line.row == Row::Phone => (IconName::Smartphone, c.text_muted),
            State::Ok => (IconName::CircleCheck, c.text_positive),
            State::Warn => (IconName::TriangleAlert, c.text_warning),
            State::Unknown => (IconName::CircleCheck, c.text_faint),
        };
        let name = name_of(line.row);
        // What the two recommended steps are for, over their button.
        let about = match (line.row, line.action) {
            (Row::TwoFactor, Key::AccountTwoFactorEnable) => Some(Key::AccountTwoFactorAbout),
            (Row::Kit, Key::AccountKitCreate | Key::AccountKitReplace) => {
                Some(Key::AccountKitAbout)
            }
            _ => None,
        };
        let button = self.row_button(line.row, line.action, line.next, cx);
        let (aside, below) = match about {
            Some(about) => (None, Some((note(about, cx), button))),
            None => (Some(button), None),
        };
        let head = div()
            .min_h(px(28.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .child(icon(glyph).size(px(16.)).text_color(color))
            .child(
                div()
                    .w(px(TITLE_WIDTH))
                    .max_w_full()
                    .text_size(t.text.sm)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_normal)
                    .child(marked(text(line.title), cx)),
            )
            .child(
                div()
                    .debug_selector(move || format!("account-{name}-state"))
                    .flex_1()
                    .min_w(px(160.))
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(line.result),
            )
            .children(aside);
        let el = div()
            .py(px(8.))
            .flex()
            .flex_col()
            .child(head)
            .children(below.map(|(about, button)| {
                div()
                    .pt(px(4.))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(8.))
                    .child(about)
                    .child(button)
            }))
            .children(self.under(line.row, px(INDENT), cx));
        self.revealed(line.row, el)
    }
}
