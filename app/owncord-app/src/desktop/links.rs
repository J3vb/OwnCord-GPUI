//! `owncord://` links: each opens at once, or waits for what it still needs.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{App, Entity, Subscription};
use owncord_client::platform::deep_link::InviteInput;
use owncord_client::platform::{
    self as os, DeepLink, Launch, LinkHost, PlatformEventSender, server_key_for,
};
use owncord_client::types::{ChannelId, JumpLanding, MessageId, SessionId};
use owncord_viewmodel::ViewModels;

use crate::desktop::notices::{AfterSettings, open_after_settings, uncover};
use crate::desktop::thread_links;
use crate::window::main::main_window;

/// Takes the links the system hands to the running app: an iPhone gives them
/// so, also the one that started the app. Elsewhere a link is a launch.
pub fn given_by_the_system(events: PlatformEventSender) -> impl FnMut(Vec<String>) {
    move |links| {
        for link in links {
            events.offer(os::event_for(&Launch::OpenLink(link)));
        }
    }
}

/// Scrolls a conversation to a message.
pub type Jump = Rc<dyn Fn(SessionId, ChannelId, MessageId, &mut App)>;

struct JumpTo(Jump);

impl gpui::Global for JumpTo {}

/// A notice click or a message link goes to its message with `jump`.
pub fn set_jump(jump: Jump, cx: &mut App) {
    cx.set_global(JumpTo(jump));
}

/// How long a link that arrived before its server's channels loaded (a
/// link that started the app) waits for them.
pub const PENDING_LINK_TTL: Duration = Duration::from_secs(60);

/// How long after a thread could not be read a waiting link asks again.
const READ_AGAIN: Duration = Duration::from_secs(5);

/// The newest link still waiting for its server's channel tree, or for the
/// thread it names.
#[derive(Default)]
struct PendingLink(Option<Waiting>);

#[derive(Clone)]
struct Waiting {
    link: DeepLink,
    since: Instant,
    /// The server was asked for the thread the link names.
    asked: bool,
}

impl gpui::Global for PendingLink {}

/// Retries the waiting link (if any) each time the channel tree, the members
/// or the known threads change, until it opens, is refused, or is older than
/// [`PENDING_LINK_TTL`].
pub fn watch_pending_links(models: &Entity<ViewModels>, cx: &mut App) -> Subscription {
    let m = models.read(cx);
    let (tree, members) = (m.shown_tree().clone(), m.shown_members().clone());
    let threads = m.threads.clone();
    let on = || models.clone();
    let (on_tree, on_members, on_threads) = (on(), on(), on());
    Subscription::join(
        Subscription::join(
            cx.observe(&tree, move |_, cx| retry_link(&on_tree, cx)),
            cx.observe(&members, move |_, cx| retry_link(&on_members, cx)),
        ),
        cx.observe(&threads, move |_, cx| retry_link(&on_threads, cx)),
    )
}

fn waited(waiting: &Waiting, cx: &App) -> Duration {
    let now = cx.background_executor().now();
    now.saturating_duration_since(waiting.since)
}

fn retry_link(models: &Entity<ViewModels>, cx: &mut App) {
    let waiting = cx.try_global::<PendingLink>().and_then(|p| p.0.clone());
    if let Some(waiting) = waiting {
        cx.set_global(PendingLink(None));
        if waited(&waiting, cx) <= PENDING_LINK_TTL {
            try_link(waiting, models, cx);
        }
    }
}

/// Opens `link` now, or once its server's channels are loaded.
pub(super) fn follow_link(link: DeepLink, models: &Entity<ViewModels>, cx: &mut App) {
    // The newest link wins over what still waits.
    cx.set_global(PendingLink(None));
    cx.set_global(AfterSettings { _watch: None });
    let waiting = Waiting {
        link,
        since: cx.background_executor().now(),
        asked: false,
    };
    try_link(waiting, models, cx);
}

/// Opens the link, or keeps it waiting for what it still needs.
fn try_link(mut waiting: Waiting, models: &Entity<ViewModels>, cx: &mut App) {
    match open_link(&waiting.link, models, cx) {
        Attempt::Done | Attempt::Refused => {}
        Attempt::NotYet => cx.set_global(PendingLink(Some(waiting))),
        Attempt::Unlisted(session, channel) => {
            let link = waiting.link.clone();
            let ask = !std::mem::replace(&mut waiting.asked, true);
            cx.set_global(PendingLink(Some(waiting)));
            if ask {
                let models = models.clone();
                let answered = move |landing, cx: &mut App| {
                    if let Some(waiting) = take_link(&link, cx) {
                        thread_read(waiting, landing, models, cx);
                    }
                };
                thread_links::read(session, channel, answered, cx);
            }
        }
    }
}

/// Takes `link` out, when it is still the one waiting.
fn take_link(link: &DeepLink, cx: &mut App) -> Option<Waiting> {
    let waits = cx.try_global::<PendingLink>().and_then(|p| p.0.clone());
    let same = waits.filter(|w| w.link == *link)?;
    cx.set_global(PendingLink(None));
    Some(same)
}

/// The server answered for the thread a waiting link names. While it cannot
/// be asked (the connection is down), the link asks again until its time is
/// up.
fn thread_read(
    mut waiting: Waiting,
    landing: JumpLanding,
    models: Entity<ViewModels>,
    cx: &mut App,
) {
    match landing {
        // It opens when the thread arrives with the deltas.
        JumpLanding::Found => cx.set_global(PendingLink(Some(waiting))),
        JumpLanding::Gone => thread_links::unavailable(cx),
        JumpLanding::Failed if waited(&waiting, cx) + READ_AGAIN <= PENDING_LINK_TTL => {
            waiting.asked = false;
            cx.set_global(PendingLink(Some(waiting)));
            cx.spawn(async move |cx| {
                cx.background_executor().timer(READ_AGAIN).await;
                cx.update(|cx| retry_link(&models, cx));
            })
            .detach();
        }
        JumpLanding::Failed => thread_links::not_read(cx),
    }
}

pub(super) fn jump(session: SessionId, channel: ChannelId, message: MessageId, cx: &mut App) {
    if let Some(jump) = cx.try_global::<JumpTo>().map(|j| Rc::clone(&j.0)) {
        jump(session, channel, message, cx);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attempt {
    /// Opened, or nothing to open.
    Done,
    /// The named server is not signed in yet, or its lists are not here.
    NotYet,
    /// No list names the channel: it may be a thread the server knows.
    Unlisted(SessionId, ChannelId),
    /// Another server is shown, or a thread's channel is not in the tree.
    Refused,
}

/// A link may only navigate or pre-fill (DL-2).
fn open_link(link: &DeepLink, models: &Entity<ViewModels>, cx: &mut App) -> Attempt {
    match link {
        DeepLink::Message { channel, host, .. } | DeepLink::Channel { channel, host } => {
            let Some(session) = session_for(host.as_ref(), models, cx) else {
                return Attempt::NotYet;
            };
            let attempt = open_channel(session, *channel, models, cx);
            if attempt == Attempt::Done
                && let DeepLink::Message { message, .. } = link
            {
                jump(session, *channel, *message, cx);
            }
            attempt
        }
        DeepLink::Invite { code, host, cert } => {
            let invite = InviteInput {
                code: code.clone(),
                host: host.clone(),
                cert: cert.clone(),
            };
            let navigator = models.read(cx).navigator.clone();
            if main_window(cx).is_some() && navigator.read(cx).settings().is_some() {
                let models = models.clone();
                let open = move |cx: &mut App| {
                    ViewModels::open_invite(&models, invite.clone(), cx);
                };
                open_after_settings(&navigator, open, cx);
            } else {
                navigator.update(cx, |n, _| n.close_settings());
                ViewModels::open_invite(models, invite, cx);
            }
            Attempt::Done
        }
    }
}

/// The signed-in session a link targets: the one whose server key equals
/// the link's host, or the active one when the link names none.
fn session_for(
    host: Option<&LinkHost>,
    models: &Entity<ViewModels>,
    cx: &App,
) -> Option<SessionId> {
    let m = models.read(cx);
    match host {
        None => m.servers.read(cx).active()?.session,
        Some(host) => m.session_of(server_key_for(host)?.as_str(), cx),
    }
}

/// Opens `channel` only when it is in that session's channel tree, among
/// its direct messages or a known thread, so a crafted id never reaches the
/// server as a focus change.
fn open_channel(
    session: SessionId,
    channel: ChannelId,
    models: &Entity<ViewModels>,
    cx: &mut App,
) -> Attempt {
    let m = models.read(cx);
    let tree = m.shown_tree().read(cx);
    match tree.session() {
        // Still loading: wait for it.
        None => return Attempt::NotYet,
        // Another server is shown; links never switch servers.
        Some(shown) if shown != session => {
            tracing::info!("a link names a server that is not the one shown");
            return Attempt::Refused;
        }
        Some(_) => {}
    }
    if !m.knows_conversation(session, channel, cx) {
        // Until the server's own lists are here (the members come with
        // them), the channels are those of the last run, without the direct
        // messages.
        if m.shown_members().read(cx).session() != Some(session) {
            return Attempt::NotYet;
        }
        return match thread_links::open_known(session, channel, models, cx) {
            Some(true) => Attempt::Done,
            Some(false) => {
                tracing::info!("a link names a channel this session does not show");
                thread_links::unavailable(cx);
                Attempt::Refused
            }
            None => Attempt::Unlisted(session, channel),
        };
    }
    let navigator = m.navigator.clone();
    let window_open = main_window(cx).is_some();
    navigator.update(cx, |n, cx| {
        let opened = n.open_channel(session, channel);
        if uncover(n, window_open) || opened {
            cx.notify();
        }
    });
    Attempt::Done
}
