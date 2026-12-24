//! What stands still in a server's tab until the user decides: the page of
//! a session that ended for good (`docs/design.md` UI-46), and the question
//! about a changed certificate (UI-03) while the session waits for the
//! answer. Other servers' tabs go on.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{PendingCert, SessionId};
use owncord_client::updater::Offer;
use owncord_services::updates::{Answer, Updates};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{
    Button, ButtonKind, CertPrompt, CertificateCard, Key, OnChoice, Text, Theme, ThemeTokens,
    streamer,
};
use owncord_viewmodel::{ComeBack, ServerEntry, SessionEnd, ViewModels};

use super::ended_call::CallTimer;
use super::shell::ServerShell;

/// The shell's state for both.
pub(crate) struct Halted {
    /// The page's main button.
    primary: FocusHandle,
    /// The end shown.
    page: Option<(SessionId, SessionEnd)>,
    /// The page's main button still has to take the focus: something
    /// covered the page when it opened.
    unfocused: bool,
    /// The question shown.
    asked: Option<(SessionId, PendingCert)>,
    card: Option<Entity<CertificateCard>>,
    /// The page of a server that wants a newer app shows how far that is.
    updates: Option<Subscription>,
    /// The time of a call on another server, under the page.
    timer: Entity<CallTimer>,
}

impl Halted {
    pub(crate) fn new(models: &Entity<ViewModels>, cx: &mut App) -> Self {
        Self {
            primary: cx.focus_handle(),
            page: None,
            unfocused: false,
            asked: None,
            card: None,
            updates: None,
            timer: cx.new(|_| CallTimer::new(models.clone())),
        }
    }

    pub(super) fn timer(&self) -> Entity<CallTimer> {
        self.timer.clone()
    }
}

/// The two texts and the look of a page.
struct Look {
    icon: IconName,
    title: Key,
    body: Key,
    /// The main button.
    action: Key,
}

fn look(end: SessionEnd) -> Look {
    let (icon, title, body, action) = match end {
        SessionEnd::SignedOut => (
            IconName::LogOut,
            Key::EndedSignedOutTitle,
            Key::EndedSignedOutBody,
            Key::EndedSignInAgain,
        ),
        SessionEnd::Elsewhere => (
            IconName::MonitorSmartphone,
            Key::EndedElsewhereTitle,
            Key::EndedElsewhereBody,
            Key::EndedUseHere,
        ),
        SessionEnd::Banned => (
            IconName::Ban,
            Key::EndedBannedTitle,
            Key::EndedBannedBody,
            Key::EndedCloseTab,
        ),
        SessionEnd::AppTooOld => (
            IconName::Download,
            Key::EndedAppTooOldTitle,
            Key::EndedAppTooOldBody,
            Key::EndedTryAgain,
        ),
        SessionEnd::ServerTooOld => (
            IconName::ServerCog,
            Key::EndedServerTooOldTitle,
            Key::EndedServerTooOldBody,
            Key::EndedTryAgain,
        ),
        SessionEnd::Incompatible => (
            IconName::ServerCog,
            Key::EndedIncompatibleTitle,
            Key::EndedIncompatibleBody,
            Key::EndedTryAgain,
        ),
        SessionEnd::NoAnswer => (
            IconName::WifiOff,
            Key::EndedNoAnswerTitle,
            Key::EndedNoAnswerBody,
            Key::EndedTryAgain,
        ),
    };
    Look {
        icon,
        title,
        body,
        action,
    }
}

/// What the page of a server that ended this way is called.
pub(super) fn title(end: SessionEnd) -> Key {
    look(end).title
}

fn tint(end: SessionEnd, t: &ThemeTokens) -> Hsla {
    match end {
        SessionEnd::Banned => t.colors.text_danger,
        SessionEnd::SignedOut | SessionEnd::Elsewhere => t.colors.accent_text,
        _ => t.colors.text_warning,
    }
}

impl ServerShell {
    /// The entry of the server shown.
    fn shown_server<'a>(&self, cx: &'a App) -> Option<&'a ServerEntry> {
        let m = self.models.read(cx);
        let session = m.navigator.read(cx).session()?;
        m.servers.read(cx).entry(session)
    }

    /// Follows the server shown: its page takes the focus when the session
    /// ended, its certificate question opens and closes. Both wait while
    /// the settings window or a dialog covers them.
    pub(crate) fn sync_halted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.shown_server(cx);
        let session = entry.and_then(|e| e.session);
        let page = session.zip(entry.and_then(|e| e.ended));
        let asked = session.zip(entry.and_then(|e| e.certificate.clone()));
        if page != self.halted.page {
            self.halted.page = page;
            self.halted.unfocused = page.is_some();
            if let Some((_, SessionEnd::AppTooOld)) = page {
                self.look_for_update(cx);
            }
            cx.notify();
        }
        // Something else cleared the dialogs, the question with them.
        if self.overlay.read(cx).depth() == 0 {
            self.halted.card = None;
        }
        let settings = self.under_settings(cx);
        if asked != self.halted.asked {
            if let Some(card) = self.halted.card.take() {
                let card = card.entity_id();
                self.overlay.update(cx, |o, cx| o.close_view(card, cx));
                let here = session.is_some() && page.is_none() && !settings;
                if here && self.overlay.read(cx).depth() == 0 {
                    self.focus_composer(window, cx);
                }
            }
            self.halted.asked = asked;
        }
        if settings || self.overlay.read(cx).depth() > 0 {
            return;
        }
        if std::mem::take(&mut self.halted.unfocused) {
            window.focus(&self.halted.primary, cx);
        }
        if let Some((session, pending)) = self.halted.asked.clone() {
            self.ask_about_certificate(session, pending, window, cx);
        }
    }

    /// A server wants a newer app: asks at once whether there is one, unless
    /// the user turned that off.
    fn look_for_update(&mut self, cx: &mut Context<Self>) {
        let Some(updates) = Updates::global(cx) else {
            return;
        };
        self.halted.updates = Some(cx.observe(&updates, |_, _, cx| cx.notify()));
        if updates.read(cx).background() {
            updates.update(cx, Updates::check_now);
        }
    }

    /// Opens the question. It comes up by itself, under whatever the user is
    /// typing, so no key answers it: no button has the focus yet, and Escape
    /// and a click outside leave it open.
    fn ask_about_certificate(
        &mut self,
        session: SessionId,
        pending: PendingCert,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prompt = CertPrompt {
            host: SharedString::from(pending.server_key().as_str().to_owned()),
            fingerprint: SharedString::from(pending.fingerprint().to_owned()),
            previous: pending.previous().map(|p| p.to_owned().into()),
        };
        let shell = cx.entity().downgrade();
        let accept: OnChoice = {
            let shell = shell.clone();
            Rc::new(move |_, cx| {
                let pending = pending.clone();
                shell
                    .update(cx, |s, cx| s.trust_certificate(session, pending, cx))
                    .ok();
            })
        };
        let reject: OnChoice = Rc::new(move |_, cx| {
            shell.update(cx, |s, cx| s.refuse(session, cx)).ok();
        });
        let card = cx.new(|cx| CertificateCard::new(prompt, accept, reject, window, cx));
        self.overlay.update(cx, |o, cx| {
            o.push(card.clone().into(), None, window, cx);
            o.leave_top_bar();
        });
        self.halted.card = Some(card);
    }

    /// The certificate question shown, if any (tests).
    pub fn certificate_card(&self) -> Option<Entity<CertificateCard>> {
        self.halted.card.clone()
    }

    fn trust_certificate(
        &mut self,
        session: SessionId,
        pending: PendingCert,
        cx: &mut Context<Self>,
    ) {
        if self.halted.asked.as_ref() != Some(&(session, pending.clone())) {
            return;
        }
        self.chat.trust_certificate(session, pending, cx);
        self.answered(session, cx);
    }

    /// The question goes with the answer; it opens again when the server
    /// still shows a certificate that is not trusted.
    fn answered(&self, session: SessionId, cx: &mut Context<Self>) {
        let servers = self.models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            if s.certificate_answered(session) {
                cx.notify();
            }
        });
    }

    /// The certificate was not accepted: the session is closed, which leaves
    /// the server saved.
    fn refuse(&mut self, session: SessionId, cx: &mut Context<Self>) {
        self.chat.close_server(session, cx);
        self.answered(session, cx);
    }

    /// The page's main button.
    fn answer_end(&mut self, cx: &mut Context<Self>) {
        match self.halted.page {
            Some((_, SessionEnd::Banned)) => self.close_tab(cx),
            Some(_) => self.come_back(cx),
            None => {}
        }
    }

    /// Closes the ended session's tab; the server stays saved.
    fn close_tab(&mut self, cx: &mut Context<Self>) {
        if let Some((session, _)) = self.halted.page {
            self.close_server_tab(session, cx);
        }
    }

    /// Use here, Sign in again, Try again: the ended session is closed and
    /// the sign-in screen signs in to the same server.
    fn come_back(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.shown_server(cx) else {
            return;
        };
        let to = ComeBack {
            server: Arc::clone(&entry.key),
            user: entry.user,
        };
        let Some(session) = entry.session else {
            return;
        };
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, _| n.come_back_to(session, to));
        self.chat.close_server(session, cx);
    }
}

/// The newer version there is for a server that wants one: also one that
/// other servers do not take yet, as this server is lost without.
fn newer(u: &Updates) -> Option<&Offer> {
    u.offer().or(u.waits().map(|w| &w.offer))
}

/// The way to the newer app, on the page of a server that wants one.
fn update_button(end: SessionEnd, cx: &App) -> Option<AnyElement> {
    let updates = Updates::global(cx).filter(|_| end == SessionEnd::AppTooOld)?;
    let u = updates.read(cx);
    let asking = u.answer() == Answer::Checking;
    let (label, act): (Key, fn(&mut Updates, &mut Context<Updates>)) = match newer(u) {
        Some(offer) if offer.package.is_some() => (Key::UpdateNow, Updates::update_anyway),
        Some(offer) => {
            offer.page()?;
            (Key::UpdateDownload, |u, cx| {
                if let Some(page) = newer(u).and_then(Offer::page) {
                    cx.open_url(page);
                }
            })
        }
        None => (Key::UpdatesCheck, Updates::check_now),
    };
    let button = Button::new("ended-update", ButtonKind::Primary, Text::new(label))
        .loading(asking || u.progress().busy())
        .on_click({
            let updates = updates.downgrade();
            move |_, cx| {
                updates.update(cx, act).ok();
            }
        });
    let sel = div().debug_selector(|| "ended-update".into());
    Some(sel.child(button).into_any_element())
}

/// What the page of a server that wants a newer app says about it while there
/// is none to get.
fn update_answer(end: SessionEnd, cx: &App) -> Option<Key> {
    if end != SessionEnd::AppTooOld {
        return None;
    }
    let Some(updates) = Updates::global(cx) else {
        return Some(Key::UpdatesNone);
    };
    let u = updates.read(cx);
    match u.answer() {
        Answer::Checking => Some(Key::UpdatesChecking),
        Answer::Failed(_) if newer(u).is_none() => Some(Key::UpdatesFailed),
        Answer::Done if newer(u).is_none() => Some(Key::UpdatesUpToDate),
        _ => None,
    }
}

/// The page of the server shown, when its session ended.
///
/// `over_bar`: the bottom bar is under it, with its own gap.
pub(crate) fn page(
    shell: &ServerShell,
    over_bar: bool,
    cx: &mut Context<ServerShell>,
) -> Option<AnyElement> {
    let entry = shell.shown_server(cx)?;
    let end = entry.ended?;
    let server = streamer::server_name(&entry.name, &entry.key, cx);
    let t = *Theme::of(cx);
    let c = t.colors;
    let look = look(end);
    let banned = end == SessionEnd::Banned;
    let update = update_button(end, cx);
    let (me, other) = (cx.entity().downgrade(), cx.entity().downgrade());
    let second_id = if banned {
        "ended-remove"
    } else {
        "ended-close"
    };
    let second = if banned {
        Button::new(
            second_id,
            ButtonKind::Secondary,
            Text::new(Key::EndedRemoveServer),
        )
        .on_click(move |window, cx| {
            other
                .update(cx, |s, cx| {
                    if let Some((session, _)) = s.halted.page {
                        s.confirm_remove_server(session, window, cx);
                    }
                })
                .ok();
        })
    } else {
        Button::new(
            second_id,
            ButtonKind::Secondary,
            Text::new(Key::EndedCloseTab),
        )
        .on_click(move |_, cx| {
            other.update(cx, |s, cx| s.close_tab(cx)).ok();
        })
    };
    let appeal = banned.then(|| {
        div()
            .debug_selector(|| "ended-appeal".into())
            .mt(t.space.s2)
            .w_full()
            .px(t.space.s4)
            .py(t.space.s3)
            .rounded(t.radius.md)
            .bg(c.bg_tertiary)
            .border_1()
            .border_color(c.border)
            .flex()
            .gap(t.space.s1)
            .text_size(t.text.md)
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(Text::new(Key::EndedAppealLabel).resolve()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Text::new(Key::EndedAppealBody).resolve()),
            )
    });
    Some(
        div()
            .debug_selector(|| "ended-page".into())
            .flex_1()
            .min_h_0()
            .m(t.space.s2)
            .when(over_bar, |d| d.mb_0())
            .p(t.space.s6)
            .rounded(t.radius.lg)
            .bg(c.bg_primary)
            .border_1()
            .border_color(c.border)
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(520.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(t.space.s3)
                    .child(
                        div()
                            .size(px(64.))
                            .rounded_full()
                            .bg(c.bg_hover)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(tint(end, &t))
                            .child(icon(look.icon).size(px(28.))),
                    )
                    .child(
                        div()
                            .text_center()
                            .text_size(t.text.xl)
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.header_primary)
                            .child(
                                Text::new(look.title)
                                    .arg("server", server.clone())
                                    .resolve(),
                            ),
                    )
                    .child(
                        div()
                            .text_center()
                            .text_size(t.text.md)
                            .text_color(c.text_muted)
                            .child(Text::new(look.body).arg("server", server).resolve()),
                    )
                    .children(appeal)
                    .child(
                        div()
                            .mt(t.space.s2)
                            .flex()
                            .gap(t.space.s2)
                            .child(div().debug_selector(move || second_id.into()).child(second))
                            .child(
                                div().debug_selector(|| "ended-main".into()).child(
                                    Button::new(
                                        "ended-main",
                                        if update.is_some() {
                                            ButtonKind::Secondary
                                        } else {
                                            ButtonKind::Primary
                                        },
                                        Text::new(look.action),
                                    )
                                    .track_focus(&shell.halted.primary)
                                    .on_click(move |_, cx| {
                                        me.update(cx, |s, cx| s.answer_end(cx)).ok();
                                    }),
                                ),
                            )
                            .children(update),
                    )
                    .children(update_answer(end, cx).map(|key| {
                        div()
                            .debug_selector(move || format!("ended-{key:?}"))
                            .text_center()
                            .text_size(t.text.sm)
                            .text_color(c.text_muted)
                            .child(Text::new(key).resolve())
                    })),
            )
            .into_any_element(),
    )
}
