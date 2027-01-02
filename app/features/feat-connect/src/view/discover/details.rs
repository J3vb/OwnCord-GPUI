//! What the picked server says about itself, and the way in (J3vb/OwnCord
//! `Client/src/features/discovery/DiscoverDetails.ts`, AGPL-3.0).

use gpui::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, div, prelude::FluentBuilder as _, px, relative,
};
use owncord_client::ServerHealth;
use owncord_client::server_list::ListedServer;
use owncord_ui::fonts::mono_font;
use owncord_ui::{
    Button, ButtonKind, Key, Text, Theme, UserText, language_name, listed_tile, region_text,
    streamer, tag_text,
};

use super::cards::web_link;
use super::{ConnectView, LINE, Look};
use crate::view::narrow::Room;

/// The widest the details are on the narrow page.
const WIDEST: f32 = 440.;
/// The column with the names of the facts, in widths of their letters.
const NAMES: f32 = 5.6;

/// One line of the facts.
fn fact(key: Key, value: Div, cx: &App) -> Div {
    let t = Theme::of(cx);
    div()
        .flex()
        .items_baseline()
        .gap(px(16.))
        .child(
            div()
                .flex_none()
                .w(t.text.xs * NAMES)
                .text_size(t.text.xs)
                .text_color(t.colors.text_muted)
                .child(Text::new(key).resolve()),
        )
        .child(value.flex_1().min_w_0())
}

/// A box with a line in the colour of a warning beside it.
fn warning(id: &'static str, key: Key, cx: &App) -> Div {
    let t = Theme::of(cx);
    let c = t.colors;
    let line = div().absolute().left_0().top_0().bottom_0().w(px(3.));
    div()
        .debug_selector(move || id.into())
        .relative()
        .overflow_hidden()
        .pl(px(14.))
        .pr(px(12.))
        .py(px(10.))
        .border_1()
        .border_color(c.border)
        .rounded(t.radius.sm)
        .line_height(relative(1.45))
        .child(line.bg(c.text_warning))
        .child(Text::new(key).resolve())
}

/// Whether the server answers, in the colour of that.
fn status(look: Option<&Look>, cx: &App) -> Div {
    let c = Theme::of(cx).colors;
    let (text, color) = match look.and_then(|l| l.health.as_ref()) {
        None => (Text::new(Key::DiscoverChecking), c.text_normal),
        Some(ServerHealth::Unreachable) => (Text::new(Key::DiscoverOffline), c.text_danger),
        Some(ServerHealth::Up { latency, .. }) => {
            let ms = latency.as_millis().to_string();
            (Text::new(Key::DiscoverPing).arg("ms", ms), c.text_positive)
        }
        Some(_) => (Text::new(Key::DiscoverReachable), c.text_positive),
    };
    div()
        .debug_selector(|| "listed-status".into())
        .text_color(color)
        .child(text.resolve())
}

impl ConnectView {
    /// The words of the status line of the picked server (tests).
    pub fn listed_health(&self) -> Option<&ServerHealth> {
        let look = self.browse.looks.get(self.browse.picked.as_deref()?)?;
        look.health.as_ref()
    }

    /// What stands in place of the form while the public list is shown.
    pub(in crate::view) fn listed_details(&self, room: Room, cx: &Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let Some(server) = self.browse.picked() else {
            let text = Text::new(Key::DiscoverNone).resolve();
            return div()
                .debug_selector(|| "listed-none".into())
                // Beside the button to the settings.
                .when(room == Room::Wide, |d| d.px(px(28.)))
                .py(px(20.))
                .text_center()
                .text_size(t.text.sm)
                .text_color(t.colors.text_muted)
                .child(text)
                .into_any_element();
        };
        let c = t.colors;
        let saved = self.saved_address(server.key.as_str()).is_some();
        let outdated = server.needs_update().map(|side| match side {
            ServerHealth::NeedsServerUpdate => Key::DiscoverNeedsServerUpdate,
            _ => Key::DiscoverNeedsAppUpdate,
        });
        let title = div()
            .text_size(t.text.xl)
            .font_weight(FontWeight::BOLD)
            .text_color(c.header_primary)
            .child(UserText::new(server.name.clone()).0);
        let about = div()
            .line_height(relative(1.45))
            .child(UserText::new(server.description.clone()).0);
        let details = div()
            .debug_selector(|| "listed-details".into())
            .flex()
            .flex_col()
            .gap(px(14.))
            .text_size(t.text.sm)
            .line_height(relative(LINE))
            .child(listed_tile(&server.name, px(56.), t.text.xxl, cx))
            .child(title)
            .child(about)
            .child(self.listed_facts(server, cx))
            .children(outdated.map(|key| warning("listed-outdated", key, cx)))
            .child(warning("listed-warning", Key::DiscoverWarning, cx))
            .child(self.join_button(server, saved, cx))
            .child(
                div().flex().child(
                    web_link(
                        "listed-report",
                        Key::DiscoverReport,
                        server.report_url(),
                        cx,
                    )
                    .min_h(px(24.)),
                ),
            );
        let details = self.reveal.mark(details);
        if room == Room::Wide {
            return details.into_any_element();
        }
        let column = details.w_full().max_w(px(WIDEST));
        div()
            .flex()
            .justify_center()
            .child(column)
            .into_any_element()
    }

    fn join_button(&self, server: &ListedServer, saved: bool, cx: &Context<Self>) -> Div {
        let key = if saved {
            Key::DiscoverSignIn
        } else {
            Key::DiscoverJoin
        };
        let label = Text::new(key).arg("name", server.name.clone());
        let me = cx.entity().downgrade();
        let button = Button::new("listed-join", ButtonKind::Primary, label)
            .large()
            .full_width()
            .on_click(move |window, cx| {
                me.update(cx, |v, cx| v.join_picked(window, cx)).ok();
            });
        self.reveal.part("listed-join", div(), cx).child(button)
    }

    fn listed_facts(&self, server: &ListedServer, cx: &App) -> Div {
        let t = Theme::of(cx);
        let c = t.colors;
        let joined =
            |names: Vec<SharedString>| (!names.is_empty()).then(|| div().child(names.join(", ")));
        let address = div()
            .debug_selector(|| "listed-address".into())
            .font_family(mono_font())
            .child(streamer::cover(UserText::new(server.host.clone()).0, cx));
        let sign_up = if server.needs_approval {
            Key::DiscoverSignUpApproval
        } else {
            Key::DiscoverSignUpOpen
        };
        let languages = server.languages.iter().map(|code| language_name(code));
        let tags = server.tags.iter().map(|tag| tag_text(*tag).resolve());
        let region = server.region.map(|r| div().child(region_text(r).resolve()));
        let look = self.browse.looks.get(server.key.as_str());
        let facts = [
            (Key::DiscoverStatus, Some(status(look, cx))),
            (Key::DiscoverAddress, Some(address)),
            (
                Key::DiscoverSignUp,
                Some(div().child(Text::new(sign_up).resolve())),
            ),
            (Key::DiscoverLanguages, joined(languages.collect())),
            (Key::DiscoverRegion, region),
            (Key::DiscoverTags, joined(tags.collect())),
        ];
        let lines = facts.into_iter();
        div()
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(9.))
            .border_1()
            .border_color(c.border)
            .rounded(t.radius.sm)
            .bg(c.bg_tertiary)
            .children(lines.filter_map(|(key, value)| Some(fact(key, value?, cx))))
    }
}
