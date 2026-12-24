//! Opening what a link names, now or once its server's channels are
//! loaded.

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{App, Entity, Subscription};
use owncord_client::platform::deep_link::InviteInput;
use owncord_client::platform::{DeepLink, server_key_for};
use owncord_client::types::{ChannelId, MessageId, SessionId};
use owncord_viewmodel::ViewModels;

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

/// The newest link still waiting for its server's channel tree.
#[derive(Default)]
struct PendingLink(Option<(DeepLink, Instant)>);

impl gpui::Global for PendingLink {}

/// Retries the waiting link (if any) each time the channel tree changes,
/// until it opens, is refused, or is older than [`PENDING_LINK_TTL`].
pub fn watch_pending_links(models: &Entity<ViewModels>, cx: &mut App) -> Subscription {
    let tree = models.read(cx).shown_tree().clone();
    let models = models.clone();
    cx.observe(&tree, move |_, cx| {
        let Some((link, since)) = cx.try_global::<PendingLink>().and_then(|p| p.0.clone()) else {
            return;
        };
        cx.set_global(PendingLink(None));
        if since.elapsed() <= PENDING_LINK_TTL && open_link(&link, &models, cx) == Attempt::NotYet {
            cx.set_global(PendingLink(Some((link, since))));
        }
    })
}

/// Opens `link` now, or once its server's channels are loaded.
pub(super) fn follow_link(link: DeepLink, models: &Entity<ViewModels>, cx: &mut App) {
    // The newest link wins over one still waiting.
    cx.set_global(PendingLink(None));
    if open_link(&link, models, cx) == Attempt::NotYet {
        cx.set_global(PendingLink(Some((link, Instant::now()))));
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
    /// The named server is not signed in yet, or no channel tree is loaded.
    NotYet,
    /// Another server is shown, or the channel is not in the loaded tree.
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
            ViewModels::open_invite(models, invite, cx);
            Attempt::Done
        }
    }
}

/// The signed-in session a link targets: the one whose server key equals
/// the link's host, or the active one when the link names none.
fn session_for(
    host: Option<&owncord_client::platform::LinkHost>,
    models: &Entity<ViewModels>,
    cx: &App,
) -> Option<SessionId> {
    let servers = models.read(cx).servers.read(cx);
    match host {
        None => servers.active().and_then(|e| e.session),
        Some(host) => {
            let key = server_key_for(host)?;
            servers
                .entries()
                .iter()
                .find(|e| &*e.key == key.as_str())
                .and_then(|e| e.session)
        }
    }
}

/// Opens `channel` only when it is in that session's channel tree or among
/// its direct messages, so a crafted id never reaches the server as a focus
/// change.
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
    if tree.channel(channel).is_none() && !m.direct.read(cx).is_dm(session, channel) {
        tracing::info!("a link names a channel this session does not show");
        return Attempt::Refused;
    }
    let navigator = m.navigator.clone();
    navigator.update(cx, |n, cx| {
        if n.open_channel(session, channel) {
            cx.notify();
        }
    });
    Attempt::Done
}
