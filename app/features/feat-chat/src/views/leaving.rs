//! "Leaving OwnCord" (UI-140, D-493): what asks before a link opens whose
//! text is not its address. It shows both, says when they do not belong
//! together, and can trust the site from now on. After J3vb/OwnCord
//! (AGPL-3.0) `Client/src/features/content-consent/MaskedLinkGuard.ts`.

use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window,
    div, px,
};
use owncord_client::link::LinkDoubt;
use owncord_ui::dialog::{frame, present};
use owncord_ui::kit::{CheckBox, IconName, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{
    Button, ButtonKind, Key, Leaving, LinkOpen, OverlayHost, RichText, Text, Theme, UserText,
    link_to_open,
};

use super::shell::ServerShell;

/// Go to site does nothing this soon: the second press of a double click on
/// the link may land on it.
const SETTLE: Duration = Duration::from_millis(500);

/// Opens link `ix` of `rich`, or asks first.
pub(super) fn follow_link(
    shell: &WeakEntity<ServerShell>,
    rich: &RichText,
    ix: u32,
    window: &mut Window,
    cx: &mut App,
) {
    let trusted = owncord_services::trusted_sites(cx);
    match link_to_open(rich, ix, |host| trusted.trusts(host)) {
        LinkOpen::Refused => {}
        LinkOpen::Open(url) => cx.open_url(&url),
        LinkOpen::Confirm(leaving) => {
            let Some(host) = shell.upgrade().map(|s| s.read(cx).overlay.clone()) else {
                return;
            };
            let dialog = cx.new(|cx| LeavingDialog {
                host: host.downgrade(),
                leaving: *leaving,
                trust: false,
                cancel: cx.focus_handle(),
                opened: cx.background_executor().now(),
            });
            present(&host, &dialog, window, cx);
            // Enter must not leave by accident.
            let cancel = dialog.read(cx).cancel.clone();
            window.focus(&cancel, cx);
        }
    }
}

struct LeavingDialog {
    host: WeakEntity<OverlayHost>,
    leaving: Leaving,
    trust: bool,
    cancel: FocusHandle,
    opened: Instant,
}

impl LeavingDialog {
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        drop(self.host.update(cx, |o, cx| o.close(me, window, cx)));
    }

    fn go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        if now.saturating_duration_since(self.opened) < SETTLE {
            return;
        }
        self.close(window, cx);
        let link = &self.leaving.link;
        if self.trust {
            owncord_services::trusted_sites(cx).trust(&link.host);
        }
        cx.open_url(link.url.as_str());
    }
}

/// The warning for `doubt`.
fn warning(doubt: LinkDoubt) -> Key {
    match doubt {
        LinkDoubt::OtherSite => Key::LeavingOtherSite,
        LinkDoubt::LookAlike => Key::LeavingLookAlike,
        LinkDoubt::UserName => Key::LeavingUserName,
    }
}

impl Render for LeavingDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let Leaving { link, says, doubt } = &self.leaving;
        let line = |label: Key| {
            div()
                .flex()
                .gap(t.space.s3)
                .px(t.space.s3)
                .py(px(10.))
                .text_size(t.text.sm)
                .child(
                    div()
                        .w(px(92.))
                        .flex_none()
                        .text_color(c.text_muted)
                        .child(Text::new(label).resolve()),
                )
        };
        let says = says.as_ref().filter(|says| !says.is_empty()).map(|says| {
            line(Key::LeavingTextSays)
                .border_b_1()
                .border_color(c.border)
                .child(
                    div()
                        .debug_selector(|| "leaving-says".into())
                        .flex_1()
                        .min_w_0()
                        .line_clamp(3)
                        .text_color(c.text_normal)
                        .child(UserText::new(says.clone()).0),
                )
        });
        let goes = line(Key::LeavingGoesTo).child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .debug_selector(|| "leaving-host".into())
                        .text_size(t.text.md)
                        .font_weight(FontWeight::BOLD)
                        .text_color(c.header_primary)
                        .child(UserText::new(link.display_host.clone()).0),
                )
                .child(
                    div()
                        .id("leaving-url")
                        .max_h(px(100.))
                        .overflow_y_scroll()
                        .text_color(c.text_muted)
                        .child(UserText::new(link.url.to_string()).0)
                        .with_bar(Bar::List),
                ),
        );
        let trust = Text::new(Key::LeavingTrust).arg("host", link.display_host.clone());
        frame(&t, Text::new(Key::LeavingTitle))
            .debug_selector(|| "leaving-dialog".into())
            .child(
                div()
                    .rounded(t.radius.sm)
                    .bg(c.bg_tertiary)
                    .children(says)
                    .child(goes),
            )
            .when_some(*doubt, |d, doubt| {
                d.child(
                    div()
                        .debug_selector(|| "leaving-doubt".into())
                        .mt(t.space.s3)
                        .flex()
                        .gap(t.space.s2)
                        .text_size(t.text.sm)
                        .text_color(c.text_warning)
                        .child(icon(IconName::TriangleAlert).size(px(16.)).flex_none())
                        .child(div().min_w_0().child(Text::new(warning(doubt)).resolve())),
                )
            })
            // An address with a user name asks each time.
            .when(*doubt != Some(LinkDoubt::UserName), |d| {
                d.child(
                    div()
                        .debug_selector(|| "leaving-trust".into())
                        .mt(t.space.s4)
                        .child(
                            CheckBox::new("leaving-trust", trust)
                                .checked(self.trust)
                                .on_change({
                                    let me = cx.entity().downgrade();
                                    move |on, _, cx| {
                                        drop(me.update(cx, |d, cx| {
                                            d.trust = on;
                                            cx.notify();
                                        }));
                                    }
                                }),
                        ),
                )
            })
            .child(
                div()
                    .mt(t.space.s5)
                    .flex()
                    .justify_end()
                    .gap(t.space.s2)
                    .child(
                        div().debug_selector(|| "leaving-cancel".into()).child(
                            Button::new(
                                "leaving-cancel",
                                ButtonKind::Secondary,
                                Text::new(Key::Cancel),
                            )
                            .track_focus(&self.cancel)
                            .on_click(pressed(cx, Self::close)),
                        ),
                    )
                    .child(
                        div().debug_selector(|| "leaving-go".into()).child(
                            Button::new(
                                "leaving-go",
                                ButtonKind::Primary,
                                Text::new(Key::LeavingGo),
                            )
                            .on_click(pressed(cx, Self::go)),
                        ),
                    ),
            )
    }
}

fn pressed(
    cx: &Context<LeavingDialog>,
    f: fn(&mut LeavingDialog, &mut Window, &mut Context<LeavingDialog>),
) -> impl Fn(&mut Window, &mut App) + 'static {
    let me = cx.entity().downgrade();
    move |window, cx| drop(me.update(cx, |d, cx| f(d, window, cx)))
}
