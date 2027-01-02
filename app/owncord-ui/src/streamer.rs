//! Streamer mode on the screens: what must not be on a stream (a server's
//! address, an IP address, a key) goes through [`cover`], and the text field
//! that holds an address through [`crate::TextField::sensitive`]. The name of
//! a server may be its address: [`server_name`] and [`server_text`]. The app
//! says with [`set`] whether it is on. After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/styles/app/streamer-mode.css`.

use std::borrow::Cow;

use gpui::{
    AnyElement, App, Context, Global, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use owncord_client::profiles::name_is_address;

use crate::components::{body_text, label_text, line_text};
use crate::rich_text::invite_text;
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

/// Runs `on_change` in the view of `cx` when streamer mode goes on or off, for
/// a text the view keeps between draws.
pub fn observe<V: 'static>(
    window: &Window,
    cx: &mut Context<V>,
    on_change: impl FnMut(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Subscription {
    cx.observe_global_in::<Streaming>(window, on_change)
}

/// [`observe`] for what lives without a window.
pub fn observe_anywhere<V: 'static>(
    cx: &mut Context<V>,
    on_change: impl FnMut(&mut V, &mut Context<V>) + 'static,
) -> Subscription {
    cx.observe_global::<Streaming>(on_change)
}

/// `content`, under a solid bar of its size while streamer mode is on. A bar
/// and no blur: nothing can be read back from a recording.
#[must_use]
pub fn cover(content: impl IntoElement, cx: &App) -> AnyElement {
    bar("streamer-cover", content, cx)
}

fn bar(selector: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
    if !on(cx) {
        return content.into_any_element();
    }
    div()
        .debug_selector(move || selector.into())
        .max_w_full()
        .overflow_hidden()
        .rounded(px(4.))
        .bg(Theme::of(cx).colors.bg_tertiary)
        .child(div().invisible().child(content))
        .into_any_element()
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

/// The `name` shown for the server `key`, as an element of its own: under a
/// bar when it is the server's address.
#[must_use]
pub fn server_name(key: &str, name: impl Into<SharedString>, cx: &App) -> AnyElement {
    let name = name.into();
    if name_is_address(key, &name) {
        bar("server-name-cover", name, cx)
    } else {
        name.into_any_element()
    }
}

/// [`server_name`] within a text or a menu, where dots take the place of an
/// address, as they do in a field.
#[must_use]
pub fn server_text(key: &str, name: &str, cx: &App) -> SharedString {
    if on(cx) && name_is_address(key, name) {
        "\u{2022}".repeat(8).into()
    } else {
        UserText::new(name.to_owned()).0
    }
}

/// `text`, where no invite names a server while streaming.
#[must_use]
pub fn without_invites<'a>(text: &'a str, cx: &App) -> Cow<'a, str> {
    if on(cx) {
        owncord_text::replace_invites(text, &invite_text(None))
    } else {
        Cow::Borrowed(text)
    }
}

/// A message as it was written, markup and all. An invite in it names no
/// server while streaming, as in the message itself.
#[must_use]
pub fn written(text: &str, cx: &App) -> SharedString {
    body_text(&without_invites(text, cx))
}

/// [`written`] on one line of at most `max_chars` characters.
#[must_use]
pub fn one_line(text: &str, max_chars: usize, cx: &App) -> SharedString {
    line_text(&without_invites(text, cx), max_chars)
}

/// [`written`] for a short text, such as an answer of a poll.
#[must_use]
pub fn label(text: &str, cx: &App) -> SharedString {
    label_text(&without_invites(text, cx))
}

/// [`written`] for a line of words, such as a status or a thread's name.
#[must_use]
pub fn line(text: &str, cx: &App) -> UserText {
    UserText::new(without_invites(text, cx).into_owned())
}

#[cfg(test)]
mod tests {
    use gpui::{Render, TestAppContext, VisualTestContext};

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

    /// Only a name that is the address is taken out, and only while it is on.
    #[gpui::test]
    fn a_server_named_by_its_address_shows_dots_in_a_text(cx: &mut TestAppContext) {
        crate::testing::init(cx);
        let text = |name: &str, cx: &mut TestAppContext| {
            cx.read(|cx| server_text("chat.example:8443", name, cx))
        };
        assert_eq!(text("chat.example:8443", cx), "chat.example:8443");
        cx.update(|cx| set(true, cx));
        assert_eq!(text("chat.example:8443", cx), "••••••••");
        assert_eq!(text("Friends", cx), "Friends");
    }

    #[gpui::test]
    fn an_invite_in_a_written_text_names_no_server(cx: &mut TestAppContext) {
        crate::testing::init(cx);
        let text = "||a|| owncord://invite/ab?host=chat.example\n**b**";
        let reads = |cx: &mut TestAppContext| cx.read(|cx| written(text, cx));
        assert_eq!(reads(cx), text);
        cx.update(|cx| set(true, cx));
        assert_eq!(reads(cx), "||a|| Join with an invite link\n**b**");

        for link in [
            "owncord-next://invite/ab?host=chat.example&fp=00",
            "OwnCord://invite/ab?fp=00&host=chat.example:8443",
        ] {
            let status = format!("play here: {link}!");
            let shown = cx.read(|cx| line(&status, cx).0);
            assert_eq!(shown, "play here: Join with an invite link!");
        }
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
