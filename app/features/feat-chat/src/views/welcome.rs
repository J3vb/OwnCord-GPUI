//! The server's welcome message (D-489): a bar over the channel until the
//! user closes it. Another text shows again.

use gpui::{
    AnyElement, App, Entity, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Button, Key, Text, Theme, UserText, streamer};
use owncord_viewmodel::ViewModels;

/// The bar for the server of the main pane, when it has something to say.
pub(crate) fn bar(models: &Entity<ViewModels>, cx: &App) -> Option<AnyElement> {
    let m = models.read(cx);
    let session = m.navigator.read(cx).session()?;
    let text = m.welcome(session, cx)?;
    let entry = m.servers.read(cx).entry(session)?;
    let name = owncord_ui::streamer::server_text(&entry.key, &entry.name, cx);
    let title = Text::new(Key::WelcomeTo).arg("server", UserText::new(name).0);
    let (server, layout) = (entry.key.clone(), m.layout.clone());
    let t = *Theme::of(cx);
    let c = t.colors;
    let shown = owncord_ui::streamer::written(&text, cx);
    Some(
        div()
            .debug_selector(|| "welcome-bar".into())
            .flex_none()
            .mx(t.space.s3)
            .mt(t.space.s2)
            .px(t.space.s3)
            .py(t.space.s2)
            .flex()
            .items_start()
            .gap(t.space.s2)
            .rounded(t.radius.md)
            .bg(c.text_link.opacity(0.08))
            .border_1()
            .border_color(c.text_link.opacity(0.35))
            .text_size(t.text.md)
            .child(
                div()
                    .flex_none()
                    .text_color(c.text_link)
                    .child(icon(IconName::Megaphone)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(c.text_normal)
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.header_primary)
                            .child(title.resolve()),
                    )
                    .child(
                        div()
                            .id("welcome-text")
                            .max_h(px(120.))
                            .overflow_y_scroll()
                            .child(shown)
                            .with_bar(Bar::List),
                    ),
            )
            .child(div().debug_selector(|| "welcome-close".into()).child(
                Button::icon("welcome-close", IconName::X, Text::new(Key::WelcomeClose)).on_click(
                    move |_, cx| {
                        layout.update(cx, |l, cx| {
                            if l.close_welcome(&server, &text) {
                                cx.notify();
                            }
                        });
                    },
                ),
            ))
            .into_any_element(),
    )
}
