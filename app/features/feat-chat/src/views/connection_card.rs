//! The connection card (UI-66): how good the call's connection is, its ping
//! over the last two minutes, and what goes up and down. A click on the ping
//! in the voice panel opens it above the panel.
//!
//! What it shows and its look are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/voice/widget/{statsPane,deckPopover}.ts` and
//! `Client/src/styles/app/voice-widget.css` (`.vw-stats`).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Context, Entity, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, PathBuilder, Pixels, Render, SharedString, Styled as _,
    Subscription, Window, canvas, div, point, px, relative,
};
use owncord_client::types::Traffic;
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::streamer;
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::ViewModels;
use owncord_viewmodel::call_link::{CallLink, count_text, meter_share, rate_text, total_text};

use super::ping::quality_look;
use super::voice::secured_text;

const GRAPH: Pixels = px(46.);
/// The space from the card to the panel under it; the arrow lies in it.
pub(super) const ABOVE: Pixels = px(10.);
/// The space kept to the window's edges.
pub(super) const EDGE: Pixels = px(8.);
/// Half the width and the height of the arrow: a square of 12 px on a corner.
const ARROW: Pixels = px(8.5);
/// How near the arrow comes to the card's corners.
const ARROW_INSET: Pixels = px(18.);

/// How wide the card is in `window`.
pub(super) fn card_width(window: &Window) -> Pixels {
    px(360.).min(window.viewport_size().width - EDGE * 2.)
}

/// The open card.
pub struct ConnectionCard {
    models: Entity<ViewModels>,
    /// Where the button it belongs to was drawn.
    button: Rc<Cell<Bounds<Pixels>>>,
    link: Option<CallLink>,
    _voice: Subscription,
}

fn link(models: &Entity<ViewModels>, cx: &App) -> Option<CallLink> {
    models.read(cx).voice.read(cx).link()
}

impl ConnectionCard {
    /// The connection of the call in `models`, with its arrow over `button`.
    pub fn new(
        models: Entity<ViewModels>,
        button: Rc<Cell<Bounds<Pixels>>>,
        cx: &mut Context<Self>,
    ) -> Self {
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
            button,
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
            let mut line = PathBuilder::stroke(px(1.6));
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
                window.paint_path(fill, color.opacity(0.16));
            }
            if let Ok(line) = line.build() {
                window.paint_path(line, color);
            }
        },
    )
    .w_full()
    .h(GRAPH)
}

/// The arrow from the card down to the middle of `button`.
fn arrow(button: Bounds<Pixels>, cx: &App) -> impl IntoElement + use<> {
    let c = Theme::of(cx).colors;
    canvas(
        |_, _, _| {},
        move |card, (), window, _| {
            let right = (card.right() - ARROW_INSET).max(card.left() + ARROW_INSET);
            let x = button.center().x.clamp(card.left() + ARROW_INSET, right);
            // Over the card's own line.
            let y = card.bottom() - px(1.);
            let corners = [
                point(x - ARROW, y),
                point(x, y + ARROW),
                point(x + ARROW, y),
            ];
            let (mut shape, mut edge) = (PathBuilder::fill(), PathBuilder::stroke(px(1.)));
            for (i, corner) in corners.into_iter().enumerate() {
                if i == 0 {
                    shape.move_to(corner);
                    edge.move_to(corner);
                } else {
                    shape.line_to(corner);
                    edge.line_to(corner);
                }
            }
            if let (Ok(shape), Ok(edge)) = (shape.build(), edge.build()) {
                window.paint_path(shape, c.bg_secondary);
                window.paint_path(edge, c.border_strong);
            }
        },
    )
    .absolute()
    .size_full()
    .inset_0()
}

/// A small heading, in capitals.
fn eyebrow(text: SharedString, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .text_size(t.text.xxs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .child(text)
}

/// One direction: its rate, its packets, and how busy it is.
fn direction(
    id: &'static str,
    arrow: &'static str,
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
    let label = Text::new(label).resolve().to_uppercase();
    let rate = div().mt(px(2.)).truncate().text_size(t.text.md);
    div()
        .debug_selector(move || id.into())
        .flex_1()
        .min_w_0()
        .px(px(10.))
        .py(px(8.))
        .rounded(t.radius.md)
        .bg(c.bg_tertiary)
        .border_1()
        .border_color(c.border)
        .child(
            eyebrow(arrow.into(), cx)
                .flex()
                .gap(px(4.))
                .child(div().truncate().child(label)),
        )
        .child(if idle {
            rate.font_weight(FontWeight::MEDIUM)
                .text_color(c.text_muted)
                .child(Text::new(Key::LinkIdle).resolve())
        } else {
            rate.font_weight(FontWeight::BOLD)
                .text_color(c.header_primary)
                .child(rate_text(traffic.bytes_per_sec))
        })
        .child(div().truncate().child(packets))
        .child(
            div()
                .mt(px(6.))
                .h(px(4.))
                .rounded(px(2.))
                .bg(c.bg_active)
                .child(
                    div()
                        .h_full()
                        .w(relative(meter_share(traffic.bytes_per_sec)))
                        .rounded(px(2.))
                        .bg(c.accent),
                ),
        )
}

impl ConnectionCard {
    /// What the card is about and how good the connection is; the ping
    /// beside the server and whether the call is secured.
    fn head(&self, link: &CallLink, cx: &App) -> gpui::Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let ping = link
            .ping_ms
            .map_or_else(|| "\u{2014}".into(), |ms| ms.to_string());
        let quality = link.quality.map(|q| {
            let (ink, word) = quality_look(q, cx);
            div()
                .debug_selector(|| "connection-quality".into())
                .px(px(8.))
                .py(px(1.))
                .rounded_full()
                .border_1()
                .border_color(ink.opacity(0.45))
                .bg(ink.opacity(0.14))
                .text_size(t.text.xxs)
                .font_weight(FontWeight::BOLD)
                .text_color(ink)
                .child(format!("\u{25cf} {}", Text::new(word).resolve()))
        });
        let title = Text::new(Key::LinkTitle).resolve().to_uppercase();
        let top = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(eyebrow(title.into(), cx))
            .children(quality);
        let ping = div()
            .flex_none()
            .flex()
            .items_baseline()
            .gap(px(3.))
            .text_size(t.text.sm)
            .child(
                div()
                    .debug_selector(|| "connection-ping".into())
                    .text_size(t.text.lg * 2.)
                    .line_height(relative(1.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.header_primary)
                    .child(ping),
            )
            .child(Text::new(Key::LinkPing).resolve());
        let secured = link.secured.then(|| {
            div()
                .text_color(match link.not_decrypted {
                    0 => c.text_positive,
                    _ => c.text_warning,
                })
                .child(secured_text(link.not_decrypted).0.resolve())
        });
        let place = div()
            .min_w_0()
            .flex()
            .flex_col()
            .items_end()
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .children(self.server(link, cx)),
            )
            .children(secured);
        div().child(top).child(
            div()
                .mt(px(4.))
                .flex()
                .items_end()
                .justify_between()
                .gap(px(8.))
                .child(ping)
                .child(place),
        )
    }
}

impl Render for ConnectionCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(link) = &self.link else {
            return div().into_any_element();
        };
        let t = *Theme::of(cx);
        let c = t.colors;
        let color = link.quality.map_or(c.text_muted, |q| quality_look(q, cx).0);
        let total = |arrow: &'static str, bytes: u64| {
            let ink = if bytes == 0 {
                c.text_muted
            } else {
                c.text_normal
            };
            let weight = if bytes == 0 {
                FontWeight::MEDIUM
            } else {
                FontWeight::SEMIBOLD
            };
            let bytes = div()
                .text_color(ink)
                .font_weight(weight)
                .child(total_text(bytes));
            div().flex().gap(px(2.)).child(arrow).child(bytes)
        };
        let legend = div()
            .mt(px(-6.))
            .flex()
            .justify_between()
            .text_size(t.text.xxs)
            .child(Text::new(Key::LinkHistory).resolve())
            .child(Text::new(Key::LinkNow).resolve());
        let (up, down) = ("\u{2191}", "\u{2193}");
        let (sent, received) = (link.sent, link.received);
        let directions = div()
            .flex()
            .gap(px(8.))
            .child(direction("connection-up", up, Key::LinkUpload, sent, cx))
            .child(direction(
                "connection-down",
                down,
                Key::LinkDownload,
                received,
                cx,
            ));
        let session = div()
            .pt(px(8.))
            .px(px(2.))
            .flex()
            .gap(px(8.))
            .border_t_1()
            .border_color(c.border)
            .child(div().flex_1().child(Text::new(Key::LinkSession).resolve()))
            .child(total(up, sent.total_bytes))
            .child(total(down, received.total_bytes));
        let card = div()
            .id("connection-card")
            .debug_selector(|| "connection-card".into())
            .occlude()
            .w(card_width(window))
            .max_h(window.viewport_size().height - EDGE * 2.)
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(10.))
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border_strong)
            .shadow_lg()
            .text_size(t.text.xs)
            .line_height(relative(1.25))
            .text_color(c.text_muted)
            .child(self.head(link, cx))
            .child(graph(link, color))
            .child(legend)
            .child(directions)
            .child(session)
            .with_bar(Bar::List);
        div()
            .relative()
            .child(card)
            .child(arrow(self.button.get(), cx))
            .into_any_element()
    }
}
