//! Streamer mode on the screens: what must not be on a stream (a server's
//! address, an IP address, a key) goes through [`cover`], and the text field
//! that holds an address through [`crate::TextField::sensitive`]. The app
//! says with [`set`] whether it is on. After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/styles/app/streamer-mode.css`.

use gpui::{
    AnyElement, App, Global, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, div, px,
};

use crate::text::UserText;
use crate::theme::Theme;

/// Whether streamer mode is on.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Streaming(bool);

impl Global for Streaming {}

/// Whether streamer mode is on now.
#[must_use]
pub fn on(cx: &App) -> bool {
    cx.try_global::<Streaming>().is_some_and(|s| s.0)
}

/// Turns it on or off on every screen.
pub fn set(streaming: bool, cx: &mut App) {
    if on(cx) != streaming {
        cx.set_global(Streaming(streaming));
        cx.refresh_windows();
    }
}

/// `content`, under a solid bar of its size while streamer mode is on. A bar
/// and no blur: nothing can be read back from a recording.
#[must_use]
pub fn cover(content: impl IntoElement, cx: &App) -> AnyElement {
    if !on(cx) {
        return content.into_any_element();
    }
    div()
        .debug_selector(|| "streamer-cover".into())
        .max_w_full()
        .overflow_hidden()
        .rounded(px(4.))
        .bg(Theme::of(cx).colors.bg_tertiary)
        .child(div().invisible().child(content))
        .into_any_element()
}

/// The name of the server `key` for the middle of a sentence. A server that
/// was never named goes by its address, which is its key: that is masked while
/// streamer mode is on, as in a text field.
#[must_use]
pub fn server_name(name: &str, key: &str, cx: &App) -> SharedString {
    if on(cx) && name == key {
        return "\u{2022}".repeat(6).into();
    }
    UserText::new(name.to_owned()).0
}

/// `text` in one line, with only `secret` in it covered.
#[must_use]
pub fn cover_in(text: SharedString, secret: &str, cx: &App) -> AnyElement {
    match text.split_once(secret) {
        Some((before, after)) if on(cx) && !secret.is_empty() => div()
            .flex()
            // The space at an end of a text takes no room of its own.
            .whitespace_nowrap()
            .child(before.replace(' ', "\u{a0}"))
            .child(cover(secret.to_owned(), cx))
            .child(after.replace(' ', "\u{a0}"))
            .into_any_element(),
        _ => text.into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Context, Render, TestAppContext, VisualTestContext, Window};

    use super::*;

    struct Page;

    impl Render for Page {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let secret = div()
                .debug_selector(|| "secret".into())
                .child("chat.example");
            div()
                .flex()
                .flex_col()
                .items_start()
                .child(cover(secret, cx))
                .child(cover_in("203.0.113.7 · today".into(), "203.0.113.7", cx))
        }
    }

    /// Only an address is masked, not a name somebody chose.
    #[gpui::test]
    fn a_server_without_a_name_is_masked_in_a_sentence(cx: &mut TestAppContext) {
        let shown = |cx: &mut TestAppContext, name| {
            cx.update(|cx| server_name(name, "chat.example:443", cx).to_string())
        };
        assert_eq!(shown(cx, "chat.example:443"), "chat.example:443");
        cx.update(|cx| set(true, cx));
        assert!(!shown(cx, "chat.example:443").contains("chat"));
        assert_eq!(shown(cx, "Friends"), "Friends");
    }

    /// The bar is as large as what it hides, which is not drawn at all.
    #[gpui::test]
    fn a_covered_text_is_not_drawn(cx: &mut TestAppContext) {
        crate::testing::init(cx);
        let window = cx.add_window(|_, _| Page);
        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.run_until_parked();
        let open = vcx.debug_bounds("secret").unwrap();
        assert!(vcx.debug_bounds("streamer-cover").is_none());

        vcx.update(|_, cx| set(true, cx));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("secret").is_none());
        assert!(vcx.debug_bounds("streamer-cover").is_some());

        vcx.update(|_, cx| set(false, cx));
        vcx.run_until_parked();
        assert_eq!(vcx.debug_bounds("secret"), Some(open));
    }
}
