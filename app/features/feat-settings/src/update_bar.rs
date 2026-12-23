//! The bar under the top bar that offers a newer version (UI-130), as the
//! current client's (J3vb/OwnCord `Client/src/features/updates/UpdateNotifier.ts`).
//! It draws nothing while there is none.

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, px, relative,
};
use owncord_client::updater::{Offer, UpdateError};
use owncord_services::updates::{Progress, Updates};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};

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

/// Opens the page of the offered version.
pub(crate) fn open_page(offer: &Offer, cx: &App) {
    if offer.notes_url.starts_with("https://") {
        cx.open_url(&offer.notes_url);
    }
}

/// The bar.
pub struct UpdateBar {
    updates: Entity<Updates>,
    _changes: Subscription,
}

/// What the bar says and lets the user do.
struct Shown {
    title: SharedString,
    /// The link to the new version's page.
    link: bool,
    /// Beside or in place of it.
    detail: Option<SharedString>,
    failed: bool,
    buttons: Vec<AnyElement>,
}

impl UpdateBar {
    /// The bar of the app's updates.
    pub fn new(updates: Entity<Updates>, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            _changes: cx.observe(&updates, |_, _, cx| cx.notify()),
            updates,
        })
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

    fn shown(&self, offer: &Offer, progress: &Progress) -> Shown {
        let version = offer.version.to_string();
        let titled = |key| Text::new(key).arg("version", version.clone()).resolve();
        let later = |label| {
            self.button("update-later", ButtonKind::Secondary, label, |u, cx| {
                u.put_off(cx);
            })
        };
        let main = |label, act| self.button("update-now", ButtonKind::Primary, label, act);
        let now = |label| main(label, Updates::update_now);
        match progress {
            Progress::None if offer.package.is_some() => Shown {
                title: titled(Key::UpdateReady),
                link: true,
                detail: None,
                failed: false,
                buttons: vec![later(Key::UpdateLater), now(Key::UpdateNow)],
            },
            Progress::None => Shown {
                title: titled(Key::UpdateAvailable),
                link: true,
                detail: None,
                failed: false,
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
                title: titled(Key::UpdateDownloading),
                link: false,
                detail: progress
                    .received()
                    .zip(offer.package.as_ref())
                    .map(|(received, package)| progress_text(received, package.size)),
                failed: false,
                buttons: Vec::new(),
            },
            Progress::Waiting => Shown {
                title: titled(Key::UpdateWaiting),
                link: true,
                detail: None,
                failed: false,
                buttons: vec![now(Key::UpdateNow)],
            },
            Progress::Restarting => Shown {
                title: Text::new(Key::UpdateRestarting).resolve(),
                link: false,
                detail: None,
                failed: false,
                buttons: Vec::new(),
            },
            Progress::Failed(why) => Shown {
                title: Text::new(Key::UpdateFailed).resolve(),
                link: false,
                detail: Some(Text::new(failure_text(*why)).resolve()),
                failed: true,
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

impl Render for UpdateBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let updates = self.updates.read(cx);
        let Some(offer) = updates.in_bar().cloned() else {
            return div();
        };
        let shown = self.shown(&offer, updates.progress());
        let part = updates
            .progress()
            .received()
            .zip(offer.package.as_ref())
            .map(|(received, package)| share(received, package.size));
        let t = *Theme::of(cx);
        let c = t.colors;
        let link = shown.link.then(|| {
            div()
                .id("update-see-new")
                .debug_selector(|| "update-see-new".into())
                .text_color(c.text_link)
                .cursor_pointer()
                .hover(gpui::Styled::underline)
                .on_click(move |_, _, cx| open_page(&offer, cx))
                .child(Text::new(Key::UpdateSeeNew).resolve())
        });
        div().px(t.space.s2).pb(t.space.s2).child(
            div()
                .debug_selector(|| "update-bar".into())
                .relative()
                .overflow_hidden()
                .min_h(px(54.))
                .px(px(14.))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded(t.radius.sm)
                .border_1()
                .border_color(c.border)
                .bg(c.bg_secondary)
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(3.))
                        .bg(if shown.failed { c.red } else { c.accent }),
                )
                .child(tile(shown.failed, &t))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(t.text.sm)
                        .child(
                            div()
                                .debug_selector(|| "update-title".into())
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(c.text_normal)
                                .child(shown.title),
                        )
                        .child(
                            div()
                                .flex()
                                .text_size(t.text.xs)
                                .text_color(c.text_muted)
                                .children(link)
                                .children(shown.detail),
                        ),
                )
                .child(div().flex_none().flex().gap(px(8.)).children(shown.buttons))
                .children(part.map(|part| {
                    div()
                        .absolute()
                        .left_0()
                        .bottom_0()
                        .h(px(3.))
                        .w(relative(part))
                        .bg(c.accent)
                })),
        )
    }
}

/// How much of `total` is there, 0 to 1.
fn share(received: u64, total: u64) -> f32 {
    let percent = received.saturating_mul(100) / total.max(1);
    f32::from(u8::try_from(percent.min(100)).unwrap_or(100)) / 100.
}

/// The picture beside an offer.
pub(crate) fn tile(failed: bool, t: &owncord_ui::ThemeTokens) -> AnyElement {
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
