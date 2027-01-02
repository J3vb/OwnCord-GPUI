//! The notice about a sign-in the user has not reviewed, with a way to the
//! devices list, as the current client's (J3vb/OwnCord
//! `Client/src/lib/net/sessionNotice.ts` and
//! `Client/src/features/safety/signInNotice.ts`).
//!
//! There is no push: the server marks each new sign-in `unseen`, and a
//! listing from another device clears the mark. So a mark shows in exactly
//! one listing. Every listing this app makes, the Account page's too, ends
//! in [`listed`], which keeps the marked sign-ins until the user went
//! through the devices list. The watch lists when the server connects and
//! when the window comes back to the front, at most every [`MIN_INTERVAL`],
//! and never while nobody looks at the window.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{App, AppContext as _, Context, Entity, Global, SharedString, Subscription};
use owncord_client::account::SignedInDevice;
use owncord_client::types::SessionId;
use owncord_ui::kit::IconName;
use owncord_ui::toast::{self, Toast, ToastId, ToastKind};
use owncord_ui::{Key, Text, UserText, device_text, streamer, time_text};
use owncord_viewmodel::{
    ConnectionBadge, SettingsTab, TimeFormats, TimeZone, ViewModels, device_label,
    server_time_label,
};

use crate::{SettingsActions, ask};

/// Least time between two listings of a server.
pub const MIN_INTERVAL: Duration = Duration::from_secs(30);
/// How long the notice stays: enough to read which sign-in it names.
pub const SHOWN: Duration = Duration::from_secs(12);

/// Who is looking at what: a listing goes out when it changes.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Watch {
    focused: bool,
    /// The shown server's session, once connected.
    connected: Option<SessionId>,
}

struct Installed(Entity<SignInNotice>);

impl Global for Installed {}

/// Takes in an answer to a devices listing of `session`: its marked
/// sign-ins stay new until [`reviewed`]. `in_sight` when the user is
/// looking at the list already, so no notice is due.
pub(crate) fn listed(session: SessionId, devices: &[SignedInDevice], in_sight: bool, cx: &mut App) {
    if let Some(Installed(notice)) = cx.try_global::<Installed>() {
        (notice.clone()).update(cx, |n, cx| n.take_in(session, devices, in_sight, cx));
    }
}

/// The user went through the devices list of `session`.
pub(crate) fn reviewed(session: SessionId, cx: &mut App) {
    if let Some(Installed(notice)) = cx.try_global::<Installed>() {
        notice.clone().update(cx, |n, cx| {
            if n.new.remove(&session).is_some() {
                n.say(cx);
            }
        });
    }
}

/// The new sign-ins of `session`, by device id.
pub(crate) fn new_devices(session: SessionId, cx: &App) -> Vec<i64> {
    let installed = cx.try_global::<Installed>();
    installed
        .and_then(|Installed(notice)| notice.read(cx).new.get(&session))
        .map(|new| new.devices.iter().map(|d| d.id).collect())
        .unwrap_or_default()
}

/// The sign-ins of one account that were not reviewed yet.
#[derive(Default)]
struct New {
    devices: Vec<SignedInDevice>,
    /// The notice about them is still due.
    untold: bool,
}

/// Watches for new sign-ins and says so in a toast.
pub struct SignInNotice {
    models: Entity<ViewModels>,
    actions: Rc<dyn SettingsActions>,
    watch: Watch,
    /// The last listing asked per session.
    asked: HashMap<SessionId, Instant>,
    new: HashMap<SessionId, New>,
    /// The account the notice shows for.
    shown: Option<SessionId>,
    /// Its toast, and the line it shows.
    toast: Option<(ToastId, SharedString)>,
    /// Counts notices, so an old one's timer does not close a newer one.
    count: u64,
    _subscriptions: [Subscription; 3],
}

impl SignInNotice {
    /// Starts watching the shown server.
    pub fn start(
        models: Entity<ViewModels>,
        actions: Rc<dyn SettingsActions>,
        cx: &mut gpui::App,
    ) -> Entity<Self> {
        let notice = cx.new(|cx| {
            let m = models.read(cx);
            let (navigator, servers) = (m.navigator.clone(), m.servers.clone());
            let mut this = Self {
                models,
                actions,
                watch: Watch::default(),
                asked: HashMap::new(),
                new: HashMap::new(),
                shown: None,
                toast: None,
                count: 0,
                _subscriptions: [
                    cx.observe(&navigator, |this: &mut Self, _, cx| this.look(cx)),
                    cx.observe(&servers, |this: &mut Self, _, cx| this.look(cx)),
                    streamer::observe_anywhere(cx, Self::say),
                ],
            };
            this.look(cx);
            this
        });
        cx.set_global(Installed(notice.clone()));
        notice
    }

    fn now(&self, cx: &Context<Self>) -> Watch {
        let m = self.models.read(cx);
        let servers = m.servers.read(cx);
        Watch {
            focused: m.navigator.read(cx).window_focused(),
            connected: servers
                .active()
                .filter(|e| e.badge == ConnectionBadge::Connected)
                .and_then(|e| e.session),
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let now = self.now(cx);
        let before = std::mem::replace(&mut self.watch, now);
        if before == now {
            return;
        }
        let servers = self.models.read(cx).servers.clone();
        self.asked
            .retain(|s, _| servers.read(cx).entry(*s).is_some());
        self.new.retain(|s, _| servers.read(cx).entry(*s).is_some());
        if now.focused && !before.focused && self.shown.is_some() {
            // Its time starts when the user can see it.
            self.close_later(cx);
        }
        // Another server shows, or this one signed out.
        if self.shown.is_some() && self.shown != self.active(cx) {
            self.close(cx);
        }
        self.tell(cx);
        if let (true, Some(session)) = (now.focused, now.connected) {
            self.list(session, cx);
        }
    }

    fn list(&mut self, session: SessionId, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let recent = (self.asked.get(&session))
            .is_some_and(|at| now.saturating_duration_since(*at) < MIN_INTERVAL);
        if recent {
            return;
        }
        let Some(api) = self.actions.account(session, cx) else {
            return;
        };
        self.asked.insert(session, now);
        let listing = ask(&*self.actions, async move { api.devices().await }, cx);
        cx.spawn(async move |this, cx| {
            let Ok(devices) = listing.await else { return };
            this.update(cx, |this, cx| this.take_in(session, &devices, false, cx))
                .ok();
        })
        .detach();
    }

    fn active(&self, cx: &Context<Self>) -> Option<SessionId> {
        let servers = self.models.read(cx).servers.read(cx);
        servers.active().and_then(|e| e.session)
    }

    /// This device's own sign-in keeps its mark until another device lists
    /// it, so it does not count.
    fn take_in(
        &mut self,
        session: SessionId,
        devices: &[SignedInDevice],
        in_sight: bool,
        cx: &mut Context<Self>,
    ) {
        let new = self.new.entry(session).or_default();
        // One that signed out meanwhile needs no review.
        new.devices
            .retain(|d| devices.iter().any(|now| now.id == d.id));
        let known: Vec<i64> = new.devices.iter().map(|d| d.id).collect();
        let fresh: Vec<_> = (devices.iter())
            .filter(|d| d.unseen && !d.is_current && !known.contains(&d.id))
            .cloned()
            .collect();
        if !fresh.is_empty() {
            new.untold |= !in_sight;
            new.devices.splice(0..0, fresh);
        }
        if new.devices.is_empty() {
            self.new.remove(&session);
        }
        self.tell(cx);
        self.say(cx);
    }

    /// Shows the notice that is due for the server on screen; another
    /// server's waits until that one shows.
    fn tell(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.active(cx) else {
            return;
        };
        if let Some(new) = self.new.get_mut(&session)
            && std::mem::take(&mut new.untold)
        {
            self.shown = Some(session);
            self.close_later(cx);
            self.say(cx);
        }
    }

    fn close_later(&mut self, cx: &mut Context<Self>) {
        self.count += 1;
        let count = self.count;
        let timer = cx.background_executor().timer(SHOWN);
        cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                // Behind another window it waits to be seen.
                if this.count == count && this.watch.focused {
                    this.close(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.shown = None;
        self.say(cx);
    }

    /// Brings the toast in line with what there is to say. It stays until
    /// [`Self::close`]: its time runs only while the user is at the window.
    fn say(&mut self, cx: &mut Context<Self>) {
        let new = self.shown.and_then(|session| self.new.get(&session));
        let line = new.and_then(|new| {
            let m = self.models.read(cx);
            let times = m.times.read(cx);
            detail(&new.devices, streamer::on(cx), times, m.tz())
        });
        if self.toast.as_ref().map(|(_, said)| said) == line.as_ref() {
            return;
        }
        if let Some((old, _)) = self.toast.take() {
            toast::dismiss(old, cx);
        }
        self.toast = line.map(|line| {
            let me = cx.weak_entity();
            let title = Text::new(Key::AccountSignInNoticeTitle);
            let toast = Toast::new(ToastKind::Info, title)
                .detail(line.clone())
                .icon(IconName::ShieldAlert)
                .action(Text::new(Key::AccountSignInNoticeReview), move |_, cx| {
                    me.update(cx, Self::review).ok();
                })
                .sticky();
            (toast.show(cx), line)
        });
    }

    fn review(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_settings(SettingsTab::Account);
            n.request_devices();
            cx.notify();
        });
    }
}

/// What the notice says about the unreviewed sign-ins, newest first:
/// "Chrome on Windows · 203.0.113.7 · Today at 09:09"; `None` when there
/// are none. While streaming the address is left out.
fn detail(
    new: &[SignedInDevice],
    streaming: bool,
    times: &TimeFormats,
    tz: &TimeZone,
) -> Option<SharedString> {
    let (newest, more) = new.split_first()?;
    let mut parts = vec![device_text(device_label(&newest.device))];
    if !newest.ip.is_empty() && !streaming {
        parts.push(UserText::new(newest.ip.clone()).0);
    }
    parts.extend(server_time_label(&newest.created_at, times, tz).map(time_text));
    let detail = SharedString::from(parts.join(" · "));
    Some(match more.len() {
        0 => detail,
        more => Text::new(Key::AccountSignInNoticeMore)
            .arg("detail", detail)
            .arg("count", more.to_string())
            .resolve(),
    })
}
