//! The connection card (UI-66): how good the call's connection is, its ping
//! over the last two minutes, and what goes up and down. A click on the ping
//! in the voice panel opens it above the panel.
//!
//! What it shows follows J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/widget/statsPane.ts`.

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, PathBuilder, Pixels, Render, SharedString, Styled as _, Subscription,
    Window, canvas, div, point, prelude::FluentBuilder as _, px, relative,
};
use owncord_client::types::Traffic;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::streamer;
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::ViewModels;
use owncord_viewmodel::call_link::{CallLink, count_text, meter_share, rate_text, total_text};

use super::ping::quality_look;
use super::voice::secured_text;

const WIDTH: Pixels = px(320.);
const GRAPH: Pixels = px(46.);
/// Seconds between two pings.
const EVERY: usize = 2;

/// The open card.
pub struct ConnectionCard {
    models: Entity<ViewModels>,
    link: Option<CallLink>,
    _voice: Subscription,
}

fn link(models: &Entity<ViewModels>, cx: &App) -> Option<CallLink> {
    models.read(cx).voice.read(cx).link()
}

impl ConnectionCard {
    /// The connection of the call in `models`.
    pub fn new(models: Entity<ViewModels>, cx: &mut Context<Self>) -> Self {
        let voice = models.read(cx).voice.clone();
        // The call also changes with every speaking report.
        let watch = cx.observe(&voice, |this: &mut Self, _, cx| {
            let now = link(&this.models, cx);
            if now != this.link {
                this.link = now;
                cx.notify();
            }
        });
        Self {
            link: link(&models, cx),
            models,
            _voice: watch,
        }
    }

    fn server(&self, link: &CallLink, cx: &App) -> Option<AnyElement> {
        let servers = self.models.read(cx).servers.read(cx);
        let e = servers.entry(link.session)?;
        Some(streamer::server_name(&e.key, e.name.to_string(), cx))
    }
}

/// The pings as a line over a soft fill.
fn graph(link: &CallLink, color: Hsla) -> impl IntoElement + use<> {
    let points = link.graph();
    canvas(
        |_, _, _| {},
        move |b, (), window, _| {
            let at = |(x, y): (f32, f32)| {
                point(b.left() + b.size.width * x, b.top() + b.size.height * y)
            };
            let (Some(first), Some(last)) = (points.first(), points.last()) else {
                return;
            };
            let mut line = PathBuilder::stroke(px(2.));
            let mut fill = PathBuilder::fill();
            fill.move_to(at((first.0, 1.)));
            for (i, p) in points.iter().enumerate() {
                match i {
                    0 => line.move_to(at(*p)),
                    _ => line.line_to(at(*p)),
                }
                fill.line_to(at(*p));
            }
            fill.line_to(at((last.0, 1.)));
            if points.len() < 2 {
                return;
            }
            if let Ok(fill) = fill.build() {
                window.paint_path(fill, color.opacity(0.18));
            }
            if let Ok(line) = line.build() {
                window.paint_path(line, color);
            }
        },
    )
    .w_full()
    .h(GRAPH)
}

/// How long ago the graph's left edge is.
fn ago(pings: usize) -> SharedString {
    let seconds = pings.saturating_sub(1) * EVERY;
    let (key, count) = match seconds {
        0 => return SharedString::default(),
        1..58 => (Key::LinkSecondsAgo, seconds),
        _ => (Key::LinkMinutesAgo, (seconds + 30) / 60),
    };
    Text::new(key).arg("count", count.to_string()).resolve()
}

/// One direction: its rate, its packets, and how busy it is.
fn direction(
    id: &'static str,
    glyph: IconName,
    label: Key,
    traffic: Traffic,
    cx: &App,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let idle = traffic.bytes_per_sec == 0;
    let packets = match traffic.packets {
        0 => Text::new(Key::LinkNoPackets).resolve(),
        1 => Text::new(Key::LinkOnePacket).resolve(),
        n => Text::new(Key::LinkPackets)
            .arg("count", count_text(n))
            .resolve(),
    };
    div()
        .debug_selector(move || id.into())
        .flex_1()
        .min_w_0()
        .p(px(10.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .rounded(t.radius.md)
        .bg(c.bg_tertiary)
        .border_1()
        .border_color(c.border)
        .text_size(t.text.xs)
        .text_color(c.text_muted)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .child(icon(glyph).size(px(12.)))
                .child(Text::new(label).resolve()),
        )
        .child(
            div()
                .truncate()
                .text_size(t.text.md)
                .font_weight(FontWeight::BOLD)
                .text_color(if idle { c.text_muted } else { c.header_primary })
                .child(match idle {
                    true => Text::new(Key::LinkIdle).resolve(),
                    false => rate_text(traffic.bytes_per_sec).into(),
                }),
        )
        .child(div().truncate().child(packets))
        .child(
            div()
                .mt(px(6.))
                .h(px(3.))
                .rounded_full()
                .bg(c.bg_active)
                .child(
                    div()
                        .h_full()
                        .w(relative(meter_share(traffic.bytes_per_sec)))
                        .rounded_full()
                        .bg(c.accent),
                ),
        )
}

impl Render for ConnectionCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(link) = &self.link else {
            return div().into_any_element();
        };
        let t = *Theme::of(cx);
        let c = t.colors;
        let look = link.quality.map(|q| quality_look(q, cx));
        let color = look.map_or(c.text_muted, |(color, _)| color);
        let ping = link
            .ping_ms
            .map_or_else(|| "\u{2014}".into(), |ms| ms.to_string());
        let total = |glyph, bytes| {
            div()
                .flex()
                .items_center()
                .gap(px(3.))
                .child(icon(glyph).size(px(12.)))
                .child(total_text(bytes))
        };
        div()
            .id("connection-card")
            .debug_selector(|| "connection-card".into())
            .occlude()
            .w(WIDTH)
            .max_h(window.viewport_size().height - px(16.))
            .p(px(14.))
            .flex()
            .flex_col()
            .rounded(t.radius.lg)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .shadow_lg()
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .child(
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(Text::new(Key::LinkTitle).resolve().to_uppercase()),
                    )
                    .when_some(look, |d, (color, word)| {
                        d.child(
                            div()
                                .debug_selector(|| "connection-quality".into())
                                .px(px(8.))
                                .rounded_full()
                                .border_1()
                                .border_color(color.opacity(0.6))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(color)
                                .child(Text::new(word).resolve()),
                        )
                    }),
            )
            .child(
                div()
                    .mt(px(4.))
                    .flex()
                    .items_end()
                    .justify_between()
                    .gap(t.space.s2)
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_baseline()
                            .gap(px(4.))
                            .text_size(t.text.sm)
                            .child(
                                div()
                                    .debug_selector(|| "connection-ping".into())
                                    .text_size(t.text.between(30.))
                                    .line_height(t.text.between(36.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(c.header_primary)
                                    .child(ping),
                            )
                            .child(Text::new(Key::LinkPing).resolve()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .items_end()
                            .text_size(t.text.sm)
                            .child(
                                div()
                                    .max_w_full()
                                    .truncate()
                                    .text_color(c.text_normal)
                                    .children(self.server(link, cx)),
                            )
                            .when(link.secured, |d| {
                                d.child(
                                    div()
                                        .text_color(match link.not_decrypted {
                                            0 => c.text_positive,
                                            _ => c.text_warning,
                                        })
                                        .child(secured_text(link.not_decrypted).0.resolve()),
                                )
                            }),
                    ),
            )
            .child(div().mt(px(8.)).child(graph(link, color)))
            .child(
                div()
                    .mt(px(4.))
                    .flex()
                    .justify_between()
                    .child(ago(link.pings.len()))
                    .child(Text::new(Key::LinkNow).resolve()),
            )
            .child(
                div()
                    .mt(px(10.))
                    .flex()
                    .gap(px(8.))
                    .child(direction(
                        "connection-up",
                        IconName::ArrowUp,
                        Key::LinkUpload,
                        link.sent,
                        cx,
                    ))
                    .child(direction(
                        "connection-down",
                        IconName::ArrowDown,
                        Key::LinkDownload,
                        link.received,
                        cx,
                    )),
            )
            .child(
                div()
                    .mt(px(10.))
                    .flex()
                    .gap(px(10.))
                    .child(div().flex_1().child(Text::new(Key::LinkSession).resolve()))
                    .child(total(IconName::ArrowUp, link.sent.total_bytes))
                    .child(total(IconName::ArrowDown, link.received.total_bytes)),
            )
            .with_bar(Bar::List)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_graph_says_how_far_back_it_goes() {
        let texts = [0, 1, 2, 29, 30, 60].map(|n| ago(n).to_string());
        assert_eq!(
            texts,
            ["", "", "2 s ago", "56 s ago", "1 min ago", "2 min ago"]
        );
    }
}
