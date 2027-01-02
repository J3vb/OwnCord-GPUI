//! Showing notices through the system's notifier, and remembering where a
//! click on each leads.

use std::sync::Arc;

use owncord_text::deep_link::{DeepLink, NOTICE_PARAM};

#[cfg(not(target_os = "ios"))]
use super::NotifyOptions;
use super::targets::Targets;
use super::{Notice, NoticeTag};
use owncord_platform::notify::GROUP_END;
#[cfg(any(target_os = "linux", target_os = "ios", windows))]
use owncord_platform::notify::OsNotice;

use crate::event::{NoticeTarget, PlatformEvent, PlatformEventSender};

/// Shows and withdraws notices. One implementation per OS in
/// `owncord-platform`; a click is reported as a `PlatformEvent`. Calls never
/// block: an adapter queues the work on its own task.
pub trait Notifier: Send + Sync {
    /// The target of the live notice whose link carried `token`.
    fn clicked(&self, _token: &str) -> Option<NoticeTarget> {
        None
    }

    /// Shows `notice`, replacing the previous notice with the same tag.
    fn show(&self, notice: Notice);
    /// Removes the notice with `tag`, where the OS allows it.
    fn withdraw(&self, tag: &NoticeTag);
    /// Removes every notice of the server with key `server`, as
    /// [`Self::withdraw`] does; those an earlier run left too, where the OS
    /// still knows them.
    fn withdraw_server(&self, _server: &Arc<str>) {}
    /// Tells the user something about the app itself; a click brings the
    /// window forward. Returns whether it could be shown.
    fn tell(&self, _title: &str, _body: &str) -> bool {
        false
    }
}

/// A notifier that shows nothing (no notification service, tests).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoNotifier;

impl Notifier for NoNotifier {
    fn show(&self, _notice: Notice) {}
    fn withdraw(&self, _tag: &NoticeTag) {}
}

/// The link a toast launches: `link`, which names its server, with the
/// notice's `token`.
pub(super) fn notice_link(link: &DeepLink, token: &str) -> String {
    format!("{}&{NOTICE_PARAM}={token}", link.format())
}

/// The OS key of what the app says about itself. A server's notice has a
/// [`GROUP_END`] in its key, so it cannot be this one.
pub(super) const APP_KEY: &str = "app";

/// The OS key of a tag: server key, which is its group, channel id and what
/// it is about. A server key holds no control characters, so the separator
/// cannot be forged.
pub(super) fn tag_key(tag: &NoticeTag) -> Arc<str> {
    let about = if tag.call { "\u{1f}call" } else { "" };
    format!("{}{GROUP_END}{}{about}", tag.server, tag.channel.get()).into()
}

/// What a click on the notice with `key` asks of the app, if it is known.
#[cfg(any(test, not(target_os = "ios")))]
pub(super) fn clicked_event(key: &str, targets: &Targets) -> Option<PlatformEvent> {
    if key == APP_KEY {
        return Some(PlatformEvent::Activate);
    }
    (targets.get(key)).map(PlatformEvent::NotificationActivated)
}

#[cfg(target_os = "linux")]
type OsAdapter = owncord_platform::notify::BusNotifier;
#[cfg(target_os = "ios")]
type OsAdapter = owncord_platform::notify::CenterNotifier;
#[cfg(windows)]
type OsAdapter = owncord_platform::notify::ToastNotifier;

/// The OS notifier: shows [`Notice`]s through `owncord-platform`. A click
/// becomes [`PlatformEvent::NotificationActivated`] on Linux; on Windows
/// the toast launches its `owncord-next://` link, which arrives as a later
/// launch, and an iPhone gives that link back (design note section 5).
#[derive(Debug)]
pub struct SystemNotifier {
    #[cfg(any(target_os = "linux", target_os = "ios", windows))]
    os: OsAdapter,
    targets: Arc<Targets>,
}

impl SystemNotifier {
    /// The notifier of an iPhone, which has nothing to wait for. Call it
    /// before the app finished launching.
    #[cfg(target_os = "ios")]
    #[must_use]
    pub fn at_once(events: PlatformEventSender) -> Self {
        Self {
            os: OsAdapter::start(Arc::new(move |link| {
                events.offer(PlatformEvent::from_link(link));
            })),
            targets: Arc::default(),
        }
    }

    /// Connects to the OS notification service. `None` where there is none;
    /// the app then uses [`NoNotifier`].
    #[cfg(not(target_os = "ios"))]
    pub async fn start(options: NotifyOptions, events: PlatformEventSender) -> Option<Self> {
        let targets = Arc::new(Targets::default());
        let lookup = Arc::clone(&targets);
        let on_click: owncord_platform::notify::ClickHandler = Arc::new(move |key, token| {
            if let Some(event) = clicked_event(&key, &lookup) {
                if let Some(token) = token {
                    events.offer(PlatformEvent::FocusToken(token));
                }
                events.offer(event);
            }
        });
        #[cfg(target_os = "linux")]
        let os = OsAdapter::connect(options, on_click).await;
        #[cfg(windows)]
        let os = {
            drop(on_click);
            OsAdapter::start(options)
        };
        #[cfg(any(target_os = "linux", windows))]
        match os {
            Ok(os) => Some(Self { os, targets }),
            Err(e) => {
                tracing::info!(error = %e, "notifications are off");
                None
            }
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = (options, on_click, targets);
            None
        }
    }
}

impl Notifier for SystemNotifier {
    fn clicked(&self, token: &str) -> Option<NoticeTarget> {
        self.targets.clicked(token)
    }

    fn show(&self, notice: Notice) {
        let key = tag_key(&notice.tag);
        let token = uuid::Uuid::new_v4().simple().to_string();
        let launch = notice.target.link().map(|l| notice_link(&l, &token));
        self.targets
            .remember(Arc::clone(&key), token, notice.target);
        #[cfg(any(target_os = "linux", target_os = "ios", windows))]
        if !self.os.show(OsNotice {
            tag: key,
            title: notice.title,
            body: notice.body,
            launch,
        }) {
            tracing::debug!("a notice was dropped: the queue is full");
        }
        #[cfg(not(any(target_os = "linux", target_os = "ios", windows)))]
        let _ = (key, launch, notice.title, notice.body);
    }

    fn withdraw(&self, tag: &NoticeTag) {
        let key = tag_key(tag);
        self.targets.forget(&key);
        #[cfg(any(target_os = "linux", target_os = "ios", windows))]
        if !self.os.withdraw(key) {
            tracing::debug!("a withdrawal was dropped: the queue is full");
        }
    }

    fn withdraw_server(&self, server: &Arc<str>) {
        self.targets.forget_server(server);
        #[cfg(any(target_os = "linux", target_os = "ios", windows))]
        if !self.os.withdraw_group(Arc::clone(server)) {
            tracing::debug!("a withdrawal was dropped: the queue is full");
        }
    }

    fn tell(&self, title: &str, body: &str) -> bool {
        #[cfg(any(target_os = "linux", target_os = "ios", windows))]
        return self.os.show(OsNotice {
            tag: APP_KEY.into(),
            title: title.to_owned(),
            body: body.to_owned(),
            // A link that names nothing: the launch brings the window forward.
            launch: Some(format!("{}://", owncord_text::deep_link::SCHEME)),
        });
        #[cfg(not(any(target_os = "linux", target_os = "ios", windows)))]
        {
            let _ = (title, body);
            false
        }
    }
}
