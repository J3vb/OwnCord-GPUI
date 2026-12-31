//! Privacy & safety, "Trusted servers" (UI-191): the servers whose
//! certificate the user trusts, also ones no longer in the list, each with a
//! way to be asked about it again.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};
use owncord_services::TrustedServer;
use owncord_ui::fonts::mono_font;
use owncord_ui::{
    Button, ButtonKind, ConfirmDialog, Key, OverlayHost, Question, Text, Theme, UserText, streamer,
};

use crate::keyed_rows::KeyedRows;
use crate::pages::section;
use crate::window::SettingsWindow;

/// Whether there is one to show.
pub(crate) fn any(cx: &App) -> bool {
    owncord_services::trusted_servers(cx).is_some_and(|s| !s.list().is_empty())
}

/// The section; nothing while no server is trusted.
pub(crate) struct TrustedServersList {
    overlay: Entity<OverlayHost>,
    rows: KeyedRows,
}

/// Both ends of a fingerprint: "3F:9A:0C:71 … B2:18:EE:04".
fn ends(fingerprint: &str) -> String {
    let full = fingerprint.to_uppercase();
    match (full.get(..11), full.len().checked_sub(11)) {
        (Some(first), Some(at)) if at > 11 => {
            format!("{first} \u{2026} {}", full.get(at..).unwrap_or_default())
        }
        _ => full,
    }
}

impl TrustedServersList {
    pub(crate) fn new(overlay: Entity<OverlayHost>, cx: &Context<Self>) -> Self {
        Self {
            overlay,
            rows: KeyedRows::new(cx),
        }
    }

    fn ask_forget(
        &self,
        key: Arc<str>,
        address: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let me = cx.weak_entity();
        ConfirmDialog::ask(
            &self.overlay,
            "trusted-server-forget",
            Question::new(
                Text::new(Key::TrustedServerTitle),
                Text::new(Key::TrustedServerBody).arg("address", address),
                Key::TrustedServerForget,
            ),
            ButtonKind::Danger,
            move |_, cx| {
                if let Some(servers) = owncord_services::trusted_servers(cx) {
                    servers.forget(&key);
                }
                me.update(cx, |_, cx| cx.notify()).ok();
            },
            window,
            cx,
        );
    }

    fn row(&self, at: usize, server: &TrustedServer, cx: &Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let key = Arc::clone(&server.key);
        let shown = |text: &str| UserText::new(text).0;
        let (name, address, line) = if let Some((name, address)) = &server.saved {
            let line = streamer::cover(shown(address), cx);
            (shown(name), shown(address), line)
        } else {
            let gone = Text::new(Key::TrustedServerGone).resolve();
            (shown(&key), shown(&key), gone.into_any_element())
        };
        let name = streamer::server_name(&key, name, cx);
        let address = streamer::server_text(&key, &address, cx);
        let id = format!("trusted-server-{key}");
        let me = cx.entity().downgrade();
        let mut button = Button::new(
            SharedString::from(id.clone()),
            ButtonKind::Secondary,
            Text::new(Key::TrustedServerForget),
        )
        .small()
        .on_click(move |window, cx| {
            let (key, address) = (Arc::clone(&key), address.clone());
            me.update(cx, |this, cx| this.ask_forget(key, address, window, cx))
                .ok();
        });
        if let Some((_, focus)) = self.rows.rows().get(at) {
            button = button.track_focus(focus);
        }
        div()
            .py(px(8.))
            .flex()
            .items_center()
            .gap(t.space.s3)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(
                        div()
                            .truncate()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(name),
                    )
                    .child(div().truncate().child(line))
                    .child(
                        div()
                            .truncate()
                            .font_family(mono_font())
                            .child(ends(&server.fingerprint)),
                    ),
            )
            .child(div().debug_selector(move || id.clone()).child(button))
            .into_any_element()
    }
}

impl SettingsWindow {
    /// The trusted server whose Forget has the focus.
    #[must_use]
    pub fn focused_server(&self, window: &Window, cx: &App) -> Option<Arc<str>> {
        self.trusted_servers.read(cx).rows.focused(window)
    }
}

impl Render for TrustedServersList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let servers = owncord_services::trusted_servers(cx).map(|s| s.list());
        let servers = servers.unwrap_or_default();
        let keys = servers.iter().map(|s| Arc::clone(&s.key)).collect();
        self.rows.sync(keys, window, cx);
        let all = div().track_focus(self.rows.list());
        if servers.is_empty() {
            return all;
        }
        let rows: Vec<_> = (servers.iter().enumerate())
            .map(|(at, server)| self.row(at, server, cx))
            .collect();
        all.child(section(Key::TrustedServers, rows, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::ends;

    #[test]
    fn a_fingerprint_shows_both_ends() {
        let full = (0..32).map(|n| format!("{n:02x}")).collect::<Vec<_>>();
        assert_eq!(ends(&full.join(":")), "00:01:02:03 \u{2026} 1C:1D:1E:1F");
        assert_eq!(ends("ab:cd"), "AB:CD");
        assert_eq!(ends(""), "");
    }
}
