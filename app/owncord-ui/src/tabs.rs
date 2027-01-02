//! Tabs with a line under the chosen one, as the current client draws them
//! (J3vb/OwnCord `Client/src/styles/app/chat-area.css` `.mod-tabs` and
//! `media-gallery.css` `.media-gallery__tabs`, `discover.css`
//! `.discover-tabs`).

use gpui::{
    App, Div, FontWeight, InteractiveElement as _, ParentElement as _, Stateful, Styled as _, div,
    prelude::FluentBuilder as _, px, transparent_black,
};

use crate::pressable;
use crate::text::Text;
use crate::theme::Theme;

/// The height of a queue's tab at least, and its line.
const QUEUE: (f32, f32) = (24., 3.);
/// The line of a gallery's tab.
const GALLERY_LINE: f32 = 2.;
/// The height of a tab of the sign-in screen at least, and its line.
const SIGN_IN: (f32, f32) = (32., 2.);

/// Which of the current client's strips: they differ in size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabLook {
    /// Over a queue (moderation).
    Queue,
    /// Over a gallery (the media window).
    Gallery,
    /// In the head of the list of servers (the sign-in screen), which has the
    /// line under them.
    SignIn,
}

impl TabLook {
    /// The bar the tabs stand on, with its line under them.
    pub fn strip(self, cx: &App) -> Div {
        let t = *Theme::of(cx);
        let strip = div().flex().border_b_1().border_color(t.colors.border);
        match self {
            Self::Queue => strip.flex_wrap(),
            Self::Gallery => strip.gap(t.space.s1).px(t.space.s4),
            Self::SignIn => div().flex().gap(px(2.)),
        }
    }

    /// The tab `id`, with the line under it when it is the chosen one. The
    /// caller says what a click does; Tab reaches it, and Enter and Space
    /// click it.
    pub fn tab(self, id: &'static str, label: Text, on: bool, cx: &App) -> Stateful<Div> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let tab = pressable(div().id(id), cx)
            .debug_selector(move || id.into())
            .cursor_pointer()
            .text_size(t.text.md)
            .border_color(if on { c.accent } else { transparent_black() });
        let (tab, chosen) = match self {
            Self::Queue => {
                let (height, line) = QUEUE;
                let tab = tab.min_h(px(height)).px(t.space.s3).py(t.space.s1);
                (tab.border_b(px(line)), c.header_primary)
            }
            Self::Gallery => {
                let tab = tab.px(t.space.s3).py(t.space.s2);
                let tab = tab.font_weight(FontWeight::MEDIUM);
                (tab.border_b(px(GALLERY_LINE)), c.text_normal)
            }
            Self::SignIn => {
                let (height, line) = SIGN_IN;
                let tab = tab.min_h(px(height)).px(t.space.s3).flex().items_center();
                let tab = tab.text_size(t.text.sm).font_weight(FontWeight::SEMIBOLD);
                (tab.border_b(px(line)), c.header_primary)
            }
        };
        tab.text_color(if on { chosen } else { c.text_muted })
            .when(!on, |tab| tab.hover(move |s| s.text_color(c.text_normal)))
            .child(label.resolve())
    }
}
