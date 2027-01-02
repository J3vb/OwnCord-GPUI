//! The button in the top bar that offers a newer version, with the card it
//! opens (UI-130). What it says is the current client's (J3vb/OwnCord
//! `Client/src/features/updates/UpdateNotifier.ts`). It draws nothing while
//! there is no newer version.

use std::cell::Cell;
use std::fmt::Write as _;
use std::rc::Rc;

use gpui::{
    Anchor, AnchoredPositionMode, AnyElement, App, AppContext as _, Bounds, Context, Entity,
    FocusHandle, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseDownEvent, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, Subscription, Window, anchored,
    canvas, deferred, div, point, prelude::FluentBuilder as _, px, relative,
};
use owncord_client::updater::{Offer, UpdateError};
use owncord_services::updates::{Answer, Progress, Updates};
use owncord_ui::chrome::TopBarControl as _;
use owncord_ui::dialog::popup;
use owncord_ui::kit::{FocusTrapElement as _, IconName, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::streamer::server_text;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, ThemeTokens, pressable};

/// What the app says about an update that did not work.
#[must_use]
pub fn failure_text(why: UpdateError) -> Key {
    match why {
        UpdateError::Network => Key::UpdateFailedNetwork,
        UpdateError::Disk | UpdateError::State => Key::UpdateFailedDisk,
        UpdateError::Install | UpdateError::NotSetUp => Key::UpdateFailedInstall,
        UpdateError::Expired | UpdateError::Replayed => Key::UpdateFailedOld,
        _ => Key::UpdateFailedDamaged,
    }
}

/// "12 of 84 MB".
#[must_use]
pub fn progress_text(received: u64, total: u64) -> SharedString {
    let mb = |bytes: u64| (bytes / 1_000_000).to_string();
    Text::new(Key::UpdateProgress)
        .arg("received", mb(received.min(total)))
        .arg("total", mb(total))
        .resolve()
}

/// The button that takes `offer`.
#[must_use]
pub(crate) fn take_label(offer: &Offer) -> Key {
    if offer.strangers.is_empty() {
        Key::UpdateNow
    } else {
        Key::UpdateAnyway
    }
}

/// The most servers named in a warning.
const NAMED: usize = 4;

/// Which saved servers `offer` does not work with yet (UI-192).
pub(crate) fn strangers(offer: &Offer, cx: &App) -> Option<AnyElement> {
    let t = Theme::of(cx);
    let (first, more) = offer.strangers.split_at(offer.strangers.len().min(NAMED));
    let first = first.iter().map(|s| server_text(&s.key, &s.name, cx));
    let mut names = first.collect::<Vec<_>>().join(", ");
    let key = match offer.strangers.len() {
        0 => return None,
        1 => Key::UpdateLeaves,
        _ => Key::UpdateLeavesMany,
    };
    if !more.is_empty() {
        write!(names, ", +{}", more.len()).ok();
    }
    let text = Text::new(key).arg("servers", names.clone()).resolve();
    let bold = HighlightStyle {
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    };
    let named = (text.find(&names)).map(|at| (at..at + names.len(), bold));
    let c = t.colors;
    let notice = div()
        .debug_selector(|| "update-strangers".into())
        .flex()
        .gap(t.space.s2)
        .p(t.space.s2)
        .rounded(t.radius.sm)
        .border_1()
        .border_color(c.text_warning.opacity(0.3))
        .bg(c.text_warning.opacity(0.12))
        .text_size(t.text.sm)
        .text_color(c.text_warning)
        .child(
            icon(IconName::TriangleAlert)
                .mt(px(2.))
                .size(px(16.))
                .flex_none(),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(StyledText::new(text).with_highlights(named)),
        );
    Some(notice.into_any_element())
}

/// Opens the page of the offered version.
pub(crate) fn open_page(offer: &Offer, cx: &App) {
    if let Some(page) = offer.page() {
        cx.open_url(page);
    }
}

/// The distance between the button and its card.
const GAP: Pixels = px(8.);
/// How far the card starts to the left of the button.
const CARD_LEFT: Pixels = px(40.);
const CARD_WIDTH: Pixels = px(334.);
/// The least distance between the card and the window's edge.
const EDGE: Pixels = px(8.);

/// The button, with its card while that is open.
pub struct UpdateButton {
    updates: Entity<Updates>,
    open: bool,
    /// Where the button was drawn: a press on it is not one outside the card.
    at: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
    /// What had the focus before the card.
    back: Option<FocusHandle>,
    _changes: Subscription,
}

/// What the card says and lets the user do.
struct Shown {
    title: SharedString,
    /// The link to the new version's page.
    link: bool,
    detail: Option<SharedString>,
    failed: bool,
    /// The user can still leave it.
    asks: bool,
    buttons: Vec<AnyElement>,
}

impl UpdateButton {
    /// The button for the app's updates.
    pub fn new(updates: Entity<Updates>, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            _changes: cx.observe(&updates, |this: &mut Self, updates, cx| {
                // The next offer starts with its card closed.
                this.open &= updates.read(cx).offer().is_some();
                cx.notify();
            }),
            updates,
            open: false,
            at: Rc::default(),
            focus: cx.focus_handle(),
            back: None,
        })
    }

    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.close(window, cx);
            return;
        }
        self.open = true;
        self.back = window.focused(cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        // A click elsewhere has given the focus to something else already.
        let back = self.back.take();
        if self.focus.contains_focused(window, cx)
            && let Some(back) = back
        {
            window.focus(&back, cx);
        }
        cx.notify();
    }

    fn press_outside(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.at.get().contains(&ev.position) {
            self.close(window, cx);
        }
    }

    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.key == "escape" {
            self.close(window, cx);
            cx.stop_propagation();
        }
    }

    fn card(&self, offer: Offer, window: &Window, cx: &Context<Self>) -> AnyElement {
        let progress = self.updates.read(cx).progress();
        let shown = self.shown(&offer, progress, cx);
        let part = progress
            .received()
            .zip(offer.package.as_ref())
            .map(|(received, package)| share(received, package.size));
        let t = *Theme::of(cx);
        let c = t.colors;
        let warning = shown.asks.then(|| strangers(&offer, cx)).flatten();
        let link = shown.link.then(|| {
            pressable(div().id("update-see-new"), cx)
                .debug_selector(|| "update-see-new".into())
                .text_color(c.text_link)
                .cursor_pointer()
                .hover(gpui::Styled::underline)
                .on_click(move |_, _, cx| open_page(&offer, cx))
                .child(Text::new(Key::UpdateSeeNew).resolve())
        });
        let card = popup(&t)
            .id("update-card")
            .debug_selector(|| "update-card".into())
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down_out(cx.listener(Self::press_outside))
            .w(CARD_WIDTH)
            .max_h(owncord_ui::room(window).height - EDGE * 2.)
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(tile(shown.failed, &t))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .debug_selector(|| "update-title".into())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c.text_normal)
                                    .child(shown.title),
                            )
                            .children(link.map(|link| div().flex().child(link)))
                            .children(shown.detail.map(|text| {
                                let name = format!("update-detail {text}");
                                div().debug_selector(move || name).child(text)
                            })),
                    ),
            )
            .children(warning)
            .children(part.map(|part| {
                div()
                    .h(px(4.))
                    .rounded_full()
                    .bg(c.bg_tertiary)
                    .child(div().h_full().w(relative(part)).rounded_full().bg(c.accent))
            }))
            .when(!shown.buttons.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .children(shown.buttons),
                )
            })
            .with_bar(Bar::List);
        // Escape closes it only while the keyboard is inside.
        let card = div()
            .child(card)
            .focus_trap("update-card-trap", &self.focus);
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Local)
                .anchor(Anchor::TopLeft)
                // From where it stands in the layout: under the button.
                .position(point(-CARD_LEFT, GAP))
                .snap_to_window_with_margin(EDGE)
                .child(card),
        )
        .with_priority(1)
        .into_any_element()
    }

    fn button(
        &self,
        id: &'static str,
        kind: ButtonKind,
        label: Key,
        act: fn(&mut Updates, &mut Context<Updates>),
    ) -> AnyElement {
        let updates = self.updates.downgrade();
        let button = Button::new(id, kind, Text::new(label))
            .small()
            .on_click(move |_, cx| {
                updates.update(cx, act).ok();
            });
        div()
            .flex_none()
            .debug_selector(move || id.into())
            .child(button)
            .into_any_element()
    }

    /// Closes the card, and forgets a failure it told of.
    fn later(&self, label: Key, cx: &Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let button = Button::new("update-later", ButtonKind::Secondary, Text::new(label))
            .small()
            .on_click(move |window, cx| {
                me.update(cx, |this, cx| {
                    this.updates.update(cx, Updates::dismiss_failure);
                    this.close(window, cx);
                })
                .ok();
            });
        div()
            .flex_none()
            .debug_selector(|| "update-later".into())
            .child(button)
            .into_any_element()
    }

    fn shown(&self, offer: &Offer, progress: &Progress, cx: &Context<Self>) -> Shown {
        let version = offer.version.to_string();
        let titled = |key| Text::new(key).arg("version", version.clone()).resolve();
        let later = |label| self.later(label, cx);
        let main = |label, act| self.button("update-now", ButtonKind::Primary, label, act);
        let now = |label| main(label, Updates::update_now);
        match progress {
            Progress::None if offer.package.is_some() => Shown {
                title: titled(Key::UpdateReady),
                link: true,
                detail: None,
                failed: false,
                asks: true,
                buttons: vec![later(Key::UpdateLater), now(take_label(offer))],
            },
            Progress::None => Shown {
                title: titled(Key::UpdateAvailable),
                link: true,
                detail: None,
                failed: false,
                asks: true,
                buttons: vec![
                    later(Key::UpdateLater),
                    main(Key::UpdateDownload, |u, cx| {
                        if let Some(offer) = u.offer() {
                            open_page(offer, cx);
                        }
                    }),
                ],
            },
            Progress::Downloading(_) => Shown {
                title: (progress.received().zip(offer.package.as_ref())).map_or_else(
                    || Text::new(Key::UpdateDownloading).resolve(),
                    |(received, package)| {
                        let percent = (share(received, package.size) * 100.).round();
                        Text::new(Key::UpdateDownloadingPercent)
                            .arg("percent", percent.to_string())
                            .resolve()
                    },
                ),
                link: false,
                detail: progress
                    .received()
                    .zip(offer.package.as_ref())
                    .map(|(received, package)| progress_text(received, package.size)),
                failed: false,
                asks: false,
                buttons: Vec::new(),
            },
            Progress::Waiting => Shown {
                title: titled(Key::UpdateWaiting),
                link: true,
                detail: None,
                failed: false,
                asks: true,
                buttons: vec![now(take_label(offer))],
            },
            Progress::Restarting => Shown {
                title: Text::new(Key::UpdateRestarting).resolve(),
                link: false,
                detail: None,
                failed: false,
                asks: false,
                buttons: Vec::new(),
            },
            Progress::Failed(why) => Shown {
                title: Text::new(Key::UpdateFailed).resolve(),
                link: false,
                // "Check for updates" is asked for here as well.
                detail: Some(
                    Text::new(match self.updates.read(cx).answer() {
                        Answer::Checking => Key::UpdatesChecking,
                        Answer::Failed(_) => Key::UpdatesFailed,
                        _ => failure_text(*why),
                    })
                    .resolve(),
                ),
                failed: true,
                asks: true,
                buttons: vec![
                    later(Key::UpdateDismiss),
                    // The same offer would be too old again.
                    if failure_text(*why) == Key::UpdateFailedOld {
                        main(Key::UpdatesCheck, |u, cx| u.check_now(cx))
                    } else {
                        now(Key::UpdateRetry)
                    },
                ],
            },
        }
    }
}

impl Render for UpdateButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let updates = self.updates.read(cx);
        let Some(offer) = updates.offer().cloned() else {
            return div();
        };
        let picture = match updates.progress() {
            Progress::Failed(_) => IconName::TriangleAlert,
            _ => IconName::Download,
        };
        let me = cx.entity().downgrade();
        let at = Rc::clone(&self.at);
        div()
            .debug_selector(|| "update-button".into())
            .flex_none()
            .mx(Theme::of(cx).space.s3)
            .relative()
            .top_bar_control()
            .child(
                canvas(move |b, _, _| at.set(b), |_, (), _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(
                Button::new(
                    "update-button",
                    ButtonKind::Primary,
                    Text::new(Key::UpdateButton),
                )
                .leading_icon(picture)
                .small()
                .on_click(move |window, cx| {
                    me.update(cx, |this, cx| this.toggle(window, cx)).ok();
                }),
            )
            .when(self.open, |d| d.child(self.card(offer, window, cx)))
    }
}

/// How much of `total` is there, 0 to 1.
fn share(received: u64, total: u64) -> f32 {
    let percent = received.saturating_mul(100) / total.max(1);
    f32::from(u8::try_from(percent.min(100)).unwrap_or(100)) / 100.
}

/// The picture beside an offer.
pub(crate) fn tile(failed: bool, t: &ThemeTokens) -> AnyElement {
    let c = t.colors;
    let (picture, color) = if failed {
        (IconName::TriangleAlert, c.text_danger)
    } else {
        (IconName::Download, c.accent_text)
    };
    let mut fill = color;
    fill.a = 0.15;
    div()
        .flex_none()
        .size(px(32.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(t.radius.sm)
        .bg(fill)
        .child(icon(picture).size(px(18.)).text_color(color))
        .into_any_element()
}
