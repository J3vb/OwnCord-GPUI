//! What the screen shows between a finished sign-in and the moment the
//! server sent its channels and people (UI-263), after J3vb/OwnCord
//! (AGPL-3.0) `Client/src/features/connection/ConnectedOverlay.ts` and
//! `Client/src/styles/login.css` (`.connected-*`).

use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Context, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, Task,
    Window, div, px, relative, rgb,
};
use owncord_client::SavedServer;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::turning_ring::turning_ring;
use owncord_ui::{Key, Text, Theme, UserText, streamer};
use owncord_viewmodel::{ConnectionBadge, Route, ServerEntry, ViewModels};

use super::{ConnectView, Place, put_in_tab};
use crate::backend::SignedInfo;
use crate::flow::Stage;

/// How long a connected server may take to send its channels; its page opens
/// then as it is (`Client/src/app/readyDeadline.ts`).
const PATIENCE: Duration = Duration::from_secs(30);
/// "Ready!" is drawn once before the server takes its place.
const FRAME: Duration = Duration::from_millis(16);

/// The height of a line where the style sheet names none, in our font.
const LINE: f32 = 1.21;

const ICON: f32 = 72.;
const ICON_LETTER: f32 = 28.;
const BADGE: f32 = 28.;
const BADGE_SIGN: f32 = 14.;
/// How long the icon takes to pop up, the badge, and the wait before the
/// badge starts.
const ICON_POP: Duration = Duration::from_millis(400);
const BADGE_POP: Duration = Duration::from_millis(500);
const BADGE_WAIT: Duration = Duration::from_millis(100);

/// The colours an icon can have.
const TILES: [u32; 8] = [
    0x5865f2, 0x57f287, 0xfee75c, 0xeb459e, 0xed4245, 0xf0b232, 0x2ecc71, 0xe74c3c,
];

/// A server that is signed in to and not shown yet.
pub(super) struct Greeting {
    place: Place,
    user: SharedString,
    /// What the form or the code step shows until the server took the
    /// connection.
    step: Stage,
    /// The server took the connection, and said who it is.
    pub(super) up: bool,
    ready: bool,
    /// Opens the server: after [`PATIENCE`], or a frame once it is ready.
    opens: Task<()>,
}

impl ConnectView {
    /// Whether the screen says that it is connected, and whether the server
    /// is ready (tests).
    pub fn greets(&self) -> Option<bool> {
        self.greeting.as_ref().map(|g| g.ready)
    }

    /// Whether the page is there, in place of the form (tests).
    pub fn says_connected(&self) -> bool {
        self.greeting.as_ref().is_some_and(|g| g.up)
    }

    /// What the form or the code step shows: a sign-in goes on there until
    /// the server took the connection.
    pub(super) fn stage(&self) -> &Stage {
        (self.greeting.as_ref()).map_or_else(|| self.flow.stage(), |g| &g.step)
    }

    /// Whether the form waits for a sign-in.
    pub(super) fn is_busy(&self) -> bool {
        self.flow.is_busy() || self.greeting.is_some()
    }

    /// The name of the server the screen is connected to, as others may see
    /// it; empty once it is gone.
    pub fn greeted_name(&self, cx: &App) -> SharedString {
        let servers = self.models.read(cx).servers.read(cx);
        (self.greeting.as_ref())
            .and_then(|g| servers.entry(g.place.session))
            .map(|e| streamer::server_text(&e.key, &e.name, cx))
            .unwrap_or_default()
    }

    pub(super) fn connected(
        &mut self,
        info: SignedInfo,
        step: Stage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dialog = None;
        self.close_prompts(cx);
        self.password.clear_password(window, cx);
        self.servers = self.backend.saved_servers();
        self.selected = Some(info.server.to_string());
        self.boxes_chosen = false;
        let server = self.servers.iter().find(|s| *s.key == *info.server);
        let server = server.cloned();
        self.follow_server(server.as_ref(), cx);
        self.code.set_value("", window, cx);
        let typed = server.map(|s| s.username).unwrap_or_default();
        let user = info.user_name.as_deref().unwrap_or(&typed);
        let user = UserText::new(user.to_owned()).0;
        if let Some(place) = take_in(info, true, &self.models, &self.servers, cx) {
            self.greet(place, user, step, cx);
        }
    }

    fn greet(&mut self, place: Place, user: SharedString, step: Stage, cx: &mut Context<Self>) {
        let servers = self.models.read(cx).servers.read(cx);
        if servers.entry(place.session).is_none() {
            return place.open(&self.models.clone(), cx);
        }
        self.greeting = Some(Greeting {
            place,
            user,
            step,
            up: false,
            ready: false,
            opens: Self::open_after(PATIENCE, cx),
        });
        // No server of the launch takes its place.
        self.in_use(cx);
        self.follow_greeted(cx);
        cx.notify();
    }

    /// Dropped with the greeting it belongs to.
    fn open_after(wait: Duration, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |v, cx| {
                v.open_greeted(cx);
                cx.notify();
            })
            .ok();
        })
    }

    /// The server that waits opens now, if there is one.
    pub(super) fn open_greeted(&mut self, cx: &mut App) {
        if let Some(greeting) = self.greeting.take() {
            greeting.place.open(&self.models, cx);
        }
    }

    /// Something changed about the servers or what is shown: the server that
    /// waits is ready, its page has something to say, or the user went
    /// elsewhere and it stays in its tab.
    pub(super) fn follow_greeted(&mut self, cx: &mut Context<Self>) {
        let Some(greeting) = &mut self.greeting else {
            return;
        };
        let models = self.models.read(cx);
        let entry = models.servers.read(cx).entry(greeting.place.session);
        match entry {
            Some(entry) if is_waited_for_here(models, cx) => {
                greeting.up |= entry.ready || entry.badge == ConnectionBadge::Connected;
                if has_news(entry) {
                    self.open_greeted(cx);
                } else if entry.ready && !greeting.ready {
                    greeting.ready = true;
                    greeting.opens = Self::open_after(FRAME, cx);
                }
            }
            _ => self.greeting = None,
        }
        cx.notify();
    }

    /// The whole page under the top bar.
    pub(super) fn greeting_page(&self, greeting: &Greeting, cx: &Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let policies = self.models.read(cx).policies(greeting.place.session);
        let motd = policies.welcome.as_deref().map(|motd| {
            div()
                .debug_selector(|| "connected-motd".into())
                .mt(px(4.))
                .max_w(px(340.))
                .text_center()
                .italic()
                .text_size(t.text.sm)
                .line_height(relative(1.5))
                .text_color(c.text_faint)
                .child(streamer::written(motd, cx))
        });
        let (sign, words) = if greeting.ready {
            let check = icon(IconName::Check).size(px(16.));
            (check.into_any_element(), Key::ConnectedReady)
        } else {
            let turns = turning_ring(14., 1.5, c.text_micro, cx);
            (turns, Key::ConnectedLoading)
        };
        let loader = div()
            .mt(px(12.))
            .flex()
            .items_center()
            .gap(px(if greeting.ready { 4. } else { 8. }))
            .text_color(c.text_micro)
            .text_size(t.text.xs)
            .child(sign)
            .child(Text::new(words).resolve());
        div()
            .debug_selector(|| "connected".into())
            .size_full()
            .px(px(24.))
            .overflow_hidden()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .line_height(relative(LINE))
            .bg(c.bg_primary)
            .child(server_face(&self.greeted_name(cx), cx))
            .child(
                div()
                    .text_size(t.text.xl)
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.header_primary)
                    .child(Text::new(Key::ConnectedTitle).resolve()),
            )
            .child(
                div().text_size(t.text.md).text_color(c.text_muted).child(
                    Text::new(Key::ConnectedAs)
                        .arg("username", greeting.user.clone())
                        .resolve(),
                ),
            )
            .children(motd)
            .child(loader)
            .into_any_element()
    }
}

/// The server's letter with the green check at its corner; both pop up.
fn server_face(name: &str, cx: &App) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let color = tile_color(name);
    let first: SharedString = (name.chars().next())
        .map(|first| first.to_uppercase().to_string())
        .unwrap_or_default()
        .into();
    let tile = move |grown: f32| {
        div()
            .size(px(ICON * grown))
            .opacity(grown)
            .rounded(t.radius.lg * grown)
            .bg(color)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(ICON_LETTER * grown))
            .font_weight(FontWeight::BOLD)
            .text_color(c.on_fill)
            .child(first.clone())
    };
    let badge = move |grown: f32| {
        div()
            .size(px(BADGE * grown))
            .opacity(grown)
            .rounded_full()
            .border(px(3. * grown))
            .border_color(c.bg_primary)
            .bg(c.green)
            .flex()
            .items_center()
            .justify_center()
            .text_color(c.on_fill)
            .child(icon(IconName::Check).size(px(BADGE_SIGN * grown)))
    };
    div()
        .relative()
        .mb(px(4.))
        .size(px(ICON))
        .child(pops("connected-icon", ICON_POP, Duration::ZERO, tile, cx).size_full())
        .child(
            pops("connected-badge", BADGE_POP, BADGE_WAIT, badge, cx)
                .absolute()
                .size(px(BADGE))
                .bottom(px(-4.))
                .right(px(-4.)),
        )
}

/// `part`, drawn at a share of its size, grows from nothing around its
/// middle; whole at once where the user wants less motion.
fn pops(
    id: &'static str,
    takes: Duration,
    after: Duration,
    part: impl Fn(f32) -> gpui::Div + 'static,
    cx: &App,
) -> gpui::Div {
    let place = div().flex().items_center().justify_center();
    if cx.reduce_motion() {
        return place.child(part(1.));
    }
    let whole = after + takes;
    place.child(div().flex().items_center().justify_center().with_animation(
        id,
        Animation::new(whole),
        move |d, at| {
            let gone = whole.mul_f32(at).saturating_sub(after);
            d.child(part(pop(gone.div_duration_f32(takes))))
        },
    ))
}

/// How much is there after the share `at` of the time: fast first, as
/// `cubic-bezier(0.16, 1, 0.3, 1)`.
fn pop(at: f32) -> f32 {
    if at >= 1. {
        1.
    } else {
        1. - 2f32.powf(-10. * at)
    }
}

/// The colour of a server called `name`.
fn tile_color(name: &str) -> Hsla {
    let hash = name.encode_utf16().fold(0i32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(i32::from(unit))
    });
    let at = hash.unsigned_abs() as usize % TILES.len();
    rgb(TILES.get(at).copied().unwrap_or_default()).into()
}

/// Whether the page of `entry` has something else to show than its channels.
fn has_news(entry: &ServerEntry) -> bool {
    entry.ended.is_some()
        || entry.certificate.is_some()
        || entry.lost.is_some()
        || entry.missed.is_some()
        || entry.filtered
        || !matches!(
            entry.badge,
            ConnectionBadge::Connecting | ConnectionBadge::Connected
        )
}

/// Whether the user still looks at this screen and wants nothing else on it.
fn is_waited_for_here(models: &ViewModels, cx: &App) -> bool {
    let n = models.navigator.read(cx);
    n.main() == Route::Connect && !n.is_wanted_on_connect()
}

/// Puts a finished sign-in into the app: its drafts and its tab. Returns
/// where it opens when the user waits for it here; otherwise the server waits
/// in its tab, as it does when the screen is not `free`. Needs no window.
pub(super) fn take_in(
    info: SignedInfo,
    free: bool,
    models: &Entity<ViewModels>,
    saved: &[SavedServer],
    cx: &mut App,
) -> Option<Place> {
    let shows = free && is_waited_for_here(models.read(cx), cx);
    let behind: &[Arc<str>] = &[];
    let place = put_in_tab(info, models, saved, (!shows).then_some(behind), cx);
    shows.then_some(place)
}

#[cfg(test)]
mod tests {
    use gpui::rgb;

    use super::{pop, tile_color};

    /// The colours `serverIconColor` of the current client gives.
    #[test]
    fn a_server_has_the_colour_it_has_in_the_current_client() {
        for (name, color) in [
            ("A", 0x57f287),
            ("Home", 0xe74c3c),
            ("chat.example", 0xed4245),
        ] {
            assert_eq!(tile_color(name), rgb(color).into(), "{name}");
        }
    }

    #[test]
    fn a_part_grows_from_nothing_to_its_size() {
        assert_eq!(pop(0.), 0.);
        assert!(pop(0.3) > 0.8 && pop(0.3) < 1.);
        assert_eq!(pop(1.), 1.);
    }
}
