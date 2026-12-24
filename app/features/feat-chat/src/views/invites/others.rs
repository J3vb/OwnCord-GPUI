//! The links besides the one on top, in a box of their own. Many of them are
//! built only as far as they are in view.

use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use owncord_client::invites::Invite;
use owncord_ui::scroll_bar::{Bar, WithBar as _, barred_list};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::invites::InviteState;

use super::{Invites, Links};

/// The height of the box.
const MAX_HEIGHT: f32 = 240.;
/// Less than a row is high.
const LEAST_ROW: f32 = 40.;

/// A link's row: its id and what its height goes by, which is whether it is
/// the first and whether it still works.
pub(super) type RowId = (i64, bool, bool);

impl Invites {
    /// The links besides `shared` under how many they are; `None` when there
    /// are none.
    pub(super) fn others(
        &self,
        all: &[Invite],
        shared: Option<&Invite>,
        now: i64,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let shown: Vec<usize> = (all.iter().enumerate())
            .filter(|(_, i)| shared.is_none_or(|s| s.id != i.id))
            .map(|(at, _)| at)
            .collect();
        if shown.is_empty() {
            self.drawn.none(&self.scroll, cx);
            return None;
        }
        let t = *Theme::of(cx);
        let heading = match shared {
            Some(_) => Key::InviteOtherLinks,
            None => Key::InviteActiveLinks,
        };
        let heading = Text::new(heading).arg("count", shown.len().to_string());
        let heading = div()
            .mt(t.space.s4)
            .pt(t.space.s4)
            .border_t_1()
            .border_color(t.colors.border)
            .text_size(t.text.xs)
            .font_weight(FontWeight::BOLD)
            .text_color(t.colors.text_muted)
            .child(heading.resolve().to_uppercase());
        let links = self.links_box(all, shown, now, window, cx);
        Some(div().child(heading).child(links))
    }

    /// The links `shown` of `all`, by their places.
    fn links_box(
        &self,
        all: &[Invite],
        shown: Vec<usize>,
        now: i64,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let fill = px(LEAST_ROW) * shown.len() >= px(MAX_HEIGHT);
        let keys = || {
            let links = shown.iter().filter_map(|&at| all.get(at));
            let works = |i| InviteState::of(i, now).works();
            (links.enumerate())
                .map(|(row, i)| (i.id, row == 0, works(i)))
                .collect()
        };
        if let Some(rows) = (self.drawn).in_view(fill, keys, &self.scroll, window, cx) {
            let me = cx.weak_entity();
            let list = rows.element(move |row, _, cx| {
                let link = me.update(cx, |this, cx| {
                    let Links::Known { all, .. } = &this.links else {
                        return None;
                    };
                    let link = all.get(*shown.get(row)?)?;
                    Some(this.row(link, row == 0, now, cx))
                });
                let link = link.ok().flatten();
                div().w_full().children(link).into_any_element()
            });
            return div()
                .h(px(MAX_HEIGHT))
                .child(barred_list(list, &rows.list(), Bar::List))
                .into_any_element();
        }
        let links = shown.iter().filter_map(|&at| all.get(at));
        div()
            .id("invite-list")
            .max_h(px(MAX_HEIGHT))
            .overflow_y_scroll()
            .children(
                links
                    .enumerate()
                    .map(|(row, i)| self.row(i, row == 0, now, cx)),
            )
            .with_bar_of(&self.scroll, Bar::List)
            .into_any_element()
    }
}
