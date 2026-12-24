//! Linux notices over `org.freedesktop.Notifications` (Desktop
//! Notifications Specification 1.2) on one session-bus connection that both
//! sends and listens, because some servers report a click only to the
//! connection that showed the notice.

use std::collections::HashMap;
use std::sync::Arc;

use futures_util::StreamExt as _;
use tokio::sync::mpsc;
use zbus::zvariant::Value;

use super::{ClickHandler, NOTICE_QUEUE, NotifyOptions, OsNotice, REMEMBERED_NOTICES};

/// `NotificationClosed` reasons that mean the notice is gone for good.
const DISMISSED_BY_USER: u32 = 2;
const CLOSED_BY_CALL: u32 = 3;
/// Longest wait for the notification server, so a hung server cannot hold
/// the worker (the queue then fills and new notices are dropped).
const CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
/// The action a click on the notice body invokes.
const DEFAULT_ACTION: &str = "default";

#[zbus::proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications",
    gen_blocking = false
)]
trait Notifications {
    #[expect(clippy::too_many_arguments, reason = "the arguments D-Bus prescribes")]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: &[&str],
        hints: HashMap<&str, Value<'_>>,
        expire_timeout: i32,
    ) -> zbus::Result<u32>;

    fn close_notification(&self, id: u32) -> zbus::Result<()>;

    fn get_capabilities(&self) -> zbus::Result<Vec<String>>;

    #[zbus(signal)]
    fn action_invoked(&self, id: u32, action_key: String) -> zbus::Result<()>;

    /// Sent before `ActionInvoked`: the leave to take the focus.
    #[zbus(signal)]
    fn activation_token(&self, id: u32, activation_token: String) -> zbus::Result<()>;

    #[zbus(signal)]
    fn notification_closed(&self, id: u32, reason: u32) -> zbus::Result<()>;
}

/// Why the notifier could not start.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NotifyError {
    /// The session bus or the notification service is not reachable.
    #[error("the notification service is not reachable: {0}")]
    Bus(#[from] zbus::Error),
}

enum Command {
    Show(OsNotice),
    Withdraw(Arc<str>),
    WithdrawGroup(Arc<str>),
}

/// Shows notices through the desktop's notification server. Dropping it
/// stops the worker; notices already shown stay.
#[derive(Debug)]
pub struct BusNotifier {
    commands: mpsc::Sender<Command>,
    worker: tokio::task::JoinHandle<()>,
}

impl BusNotifier {
    /// Connects to the session bus and starts the worker on the current
    /// tokio runtime.
    ///
    /// # Errors
    ///
    /// When there is no session bus.
    pub async fn connect(
        options: NotifyOptions,
        on_click: ClickHandler,
    ) -> Result<Self, NotifyError> {
        let connection = zbus::Connection::session().await?;
        Self::with_connection(&connection, options, on_click).await
    }

    /// As [`Self::connect`], on a connection the caller made (tests use a
    /// peer-to-peer one).
    ///
    /// # Errors
    ///
    /// When the bus refuses the signal subscriptions. A notification server
    /// that is not up yet is asked again at the first notice.
    pub async fn with_connection(
        connection: &zbus::Connection,
        options: NotifyOptions,
        on_click: ClickHandler,
    ) -> Result<Self, NotifyError> {
        let proxy = NotificationsProxy::new(connection).await?;
        let worker = Worker {
            capabilities: capabilities(&proxy).await,
            invoked: proxy.receive_action_invoked().await?,
            tokens: proxy.receive_activation_token().await?,
            token: None,
            closed: proxy.receive_notification_closed().await?,
            proxy,
            options,
            on_click,
            shown: Vec::new(),
        };
        let (commands, rx) = mpsc::channel(NOTICE_QUEUE);
        Ok(Self {
            commands,
            worker: tokio::spawn(worker.run(rx)),
        })
    }

    /// Queues `notice`; `false` when the queue is full or the worker ended.
    pub fn show(&self, notice: OsNotice) -> bool {
        self.commands.try_send(Command::Show(notice)).is_ok()
    }

    /// Queues the removal of the notice with `tag`.
    pub fn withdraw(&self, tag: Arc<str>) -> bool {
        self.commands.try_send(Command::Withdraw(tag)).is_ok()
    }

    /// Queues the removal of the notices of `group` that this run showed:
    /// a server gives no way to name those of an earlier one.
    pub fn withdraw_group(&self, group: Arc<str>) -> bool {
        self.commands
            .try_send(Command::WithdrawGroup(group))
            .is_ok()
    }
}

impl Drop for BusNotifier {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

#[derive(Debug, Clone, Copy)]
struct Capabilities {
    markup: bool,
    actions: bool,
}

/// What the notification server can do, or `None` when none answers.
async fn capabilities(proxy: &NotificationsProxy<'_>) -> Option<Capabilities> {
    let names = tokio::time::timeout(CALL_TIMEOUT, proxy.get_capabilities())
        .await
        .ok()?
        .ok()?;
    let has = |name: &str| names.iter().any(|c| c == name);
    Some(Capabilities {
        markup: has("body-markup"),
        actions: has("actions"),
    })
}

struct Worker {
    proxy: NotificationsProxy<'static>,
    options: NotifyOptions,
    on_click: ClickHandler,
    /// `None` until a notification server answered.
    capabilities: Option<Capabilities>,
    invoked: ActionInvokedStream,
    tokens: ActivationTokenStream,
    /// The newest activation token and the notice it came for.
    token: Option<(u32, String)>,
    closed: NotificationClosedStream,
    /// `(tag, id)`, oldest first, at most [`REMEMBERED_NOTICES`].
    shown: Vec<(Arc<str>, u32)>,
}

impl Worker {
    async fn run(mut self, mut commands: mpsc::Receiver<Command>) {
        loop {
            tokio::select! {
                // A server sends ActionInvoked before the NotificationClosed
                // that follows a click, and zbus fills the two streams in
                // that order: handle clicks first so the close cannot
                // forget the notice before its click is reported. The token
                // for a click comes before both.
                biased;
                Some(signal) = self.tokens.next() => {
                    if let Ok(args) = signal.args()
                        && crate::instance::valid_token(&args.activation_token)
                    {
                        self.token = Some((args.id, args.activation_token));
                    }
                }
                Some(signal) = self.invoked.next() => {
                    if let Ok(args) = signal.args()
                        && args.action_key == DEFAULT_ACTION
                        && let Some((tag, _)) = self.shown.iter().find(|(_, id)| *id == args.id)
                    {
                        let token = self.token.take().filter(|(id, _)| *id == args.id);
                        (self.on_click)(Arc::clone(tag), token.map(|(_, token)| token));
                    }
                }
                Some(signal) = self.closed.next() => {
                    if let Ok(args) = signal.args()
                        && matches!(args.reason, DISMISSED_BY_USER | CLOSED_BY_CALL)
                    {
                        self.shown.retain(|(_, id)| *id != args.id);
                    }
                }
                command = commands.recv() => match command {
                    Some(Command::Show(notice)) => self.show(notice).await,
                    Some(Command::Withdraw(tag)) => {
                        if let Some(id) = self.forget(&tag) {
                            self.close(id).await;
                        }
                    }
                    Some(Command::WithdrawGroup(group)) => {
                        for id in self.forget_group(&group) {
                            self.close(id).await;
                        }
                    }
                    None => return,
                },
            }
        }
    }

    async fn show(&mut self, notice: OsNotice) {
        if self.capabilities.is_none() {
            self.capabilities = capabilities(&self.proxy).await;
        }
        let Some(can) = self.capabilities else {
            tracing::debug!("a notice was not shown: no notification server");
            return;
        };
        let replaces = self
            .shown
            .iter()
            .find(|(t, _)| *t == notice.tag)
            .map_or(0, |(_, id)| *id);
        let body = if can.markup {
            super::escape_body_markup(&notice.body)
        } else {
            notice.body
        };
        let open = self.options.open_label.as_str();
        let actions: &[&str] = if can.actions {
            &[DEFAULT_ACTION, open]
        } else {
            &[]
        };
        // OwnCord plays its own chime (D-231).
        let hints = HashMap::from([
            ("desktop-entry", Value::from(self.options.app_id.as_str())),
            ("suppress-sound", Value::from(true)),
        ]);
        let call = self.proxy.notify(
            &self.options.app_name,
            replaces,
            "",
            &notice.title,
            &body,
            actions,
            hints,
            -1,
        );
        match tokio::time::timeout(CALL_TIMEOUT, call).await {
            Ok(Ok(id)) => {
                // Kept on failure: the old notice is still on screen.
                self.forget(&notice.tag);
                self.shown.push((notice.tag, id));
                if self.shown.len() > REMEMBERED_NOTICES {
                    self.shown.remove(0);
                }
            }
            Ok(Err(e)) => tracing::debug!(error = %e, "a notice was not shown"),
            Err(_) => tracing::debug!("the notification server did not answer in time"),
        }
    }

    async fn close(&self, id: u32) {
        let call = self.proxy.close_notification(id);
        if !matches!(tokio::time::timeout(CALL_TIMEOUT, call).await, Ok(Ok(()))) {
            tracing::debug!("a notice was not withdrawn");
        }
    }

    /// Removes and returns the id last shown under `tag`.
    fn forget(&mut self, tag: &str) -> Option<u32> {
        let at = self.shown.iter().position(|(t, _)| &**t == tag)?;
        Some(self.shown.remove(at).1)
    }

    /// Removes and returns the ids last shown under the tags of `group`.
    fn forget_group(&mut self, group: &str) -> Vec<u32> {
        let gone = self
            .shown
            .extract_if(.., |(tag, _)| super::group_of(tag) == group);
        gone.map(|(_, id)| id).collect()
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use zbus::object_server::SignalEmitter;
    use zbus::zvariant::OwnedValue;

    use super::*;

    const PATH: &str = "/org/freedesktop/Notifications";

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Shown {
        replaces: u32,
        summary: String,
        body: String,
        actions: Vec<String>,
        entry: Option<String>,
    }

    #[derive(Default)]
    struct Log {
        shown: Vec<Shown>,
        closed: Vec<u32>,
    }

    struct Stub {
        /// Capability calls that fail first, as with no server yet.
        refusals: u32,
        capabilities: Vec<String>,
        next: u32,
        log: Arc<Mutex<Log>>,
    }

    #[zbus::interface(name = "org.freedesktop.Notifications")]
    impl Stub {
        #[expect(clippy::too_many_arguments, reason = "the arguments D-Bus prescribes")]
        fn notify(
            &mut self,
            _app_name: String,
            replaces_id: u32,
            _app_icon: String,
            summary: String,
            body: String,
            actions: Vec<String>,
            hints: HashMap<String, OwnedValue>,
            _expire_timeout: i32,
        ) -> u32 {
            let entry = hints
                .get("desktop-entry")
                .and_then(|v| String::try_from(v.clone()).ok());
            self.log.lock().unwrap().shown.push(Shown {
                replaces: replaces_id,
                summary,
                body,
                actions,
                entry,
            });
            if replaces_id != 0 {
                return replaces_id;
            }
            self.next += 1;
            self.next
        }

        fn close_notification(&mut self, id: u32) {
            self.log.lock().unwrap().closed.push(id);
        }

        fn get_capabilities(&mut self) -> zbus::fdo::Result<Vec<String>> {
            if self.refusals > 0 {
                self.refusals -= 1;
                return Err(zbus::fdo::Error::ServiceUnknown("not up".into()));
            }
            Ok(self.capabilities.clone())
        }

        #[zbus(signal)]
        async fn action_invoked(
            emitter: &SignalEmitter<'_>,
            id: u32,
            action_key: &str,
        ) -> zbus::Result<()>;

        #[zbus(signal)]
        async fn activation_token(
            emitter: &SignalEmitter<'_>,
            id: u32,
            activation_token: &str,
        ) -> zbus::Result<()>;

        #[zbus(signal)]
        async fn notification_closed(
            emitter: &SignalEmitter<'_>,
            id: u32,
            reason: u32,
        ) -> zbus::Result<()>;
    }

    /// A clicked tag and the token it came with.
    type Click = (Arc<str>, Option<String>);

    struct Fixture {
        server: zbus::Connection,
        notifier: BusNotifier,
        log: Arc<Mutex<Log>>,
        clicks: Arc<Mutex<Vec<Click>>>,
        _client: zbus::Connection,
    }

    async fn fixture(capabilities: &[&str]) -> Fixture {
        late_fixture(capabilities, 0).await
    }

    async fn late_fixture(capabilities: &[&str], refusals: u32) -> Fixture {
        let (a, b) = std::os::unix::net::UnixStream::pair().unwrap();
        let log = Arc::new(Mutex::new(Log::default()));
        let stub = Stub {
            refusals,
            capabilities: capabilities.iter().map(|c| (*c).to_owned()).collect(),
            next: 0,
            log: Arc::clone(&log),
        };
        let server = zbus::connection::Builder::async_io_unix_stream(a)
            .server(zbus::Guid::generate())
            .unwrap()
            .p2p()
            .serve_at(PATH, stub)
            .unwrap()
            .build();
        let client = zbus::connection::Builder::async_io_unix_stream(b)
            .p2p()
            .build();
        let (server, client) = tokio::join!(server, client);
        let (server, client) = (server.unwrap(), client.unwrap());
        let clicks = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&clicks);
        let notifier = BusNotifier::with_connection(
            &client,
            NotifyOptions {
                app_name: "OwnCord (Native)".into(),
                app_id: "com.owncord.native".into(),
                open_label: "Open".into(),
            },
            Arc::new(move |tag, token| seen.lock().unwrap().push((tag, token))),
        )
        .await
        .unwrap();
        Fixture {
            server,
            notifier,
            log,
            clicks,
            _client: client,
        }
    }

    fn notice(tag: &str, body: &str) -> OsNotice {
        OsNotice {
            tag: tag.into(),
            title: "#general".into(),
            body: body.into(),
            launch: None,
        }
    }

    /// Waits (in real time: the bus runs on its own executor) until `done`.
    async fn until(mut done: impl FnMut() -> bool) {
        for _ in 0..200 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("timed out");
    }

    #[tokio::test]
    async fn a_markup_server_gets_an_escaped_body_and_a_tag_replaces_its_notice() {
        let f = fixture(&["body", "body-markup", "actions"]).await;
        assert!(f.notifier.show(notice("s/1", "a <b>bold</b> & co")));
        assert!(f.notifier.show(notice("s/1", "second")));
        assert!(f.notifier.show(notice("s/2", "other channel")));
        until(|| f.log.lock().unwrap().shown.len() == 3).await;
        let log = f.log.lock().unwrap();
        assert_eq!(log.shown[0].body, "a &lt;b&gt;bold&lt;/b&gt; &amp; co");
        assert_eq!(log.shown[0].summary, "#general");
        assert_eq!(log.shown[0].actions, ["default", "Open"]);
        assert_eq!(log.shown[0].entry.as_deref(), Some("com.owncord.native"));
        assert_eq!(log.shown[0].replaces, 0);
        assert_eq!(log.shown[1].replaces, 1, "the same tag replaces its notice");
        assert_eq!(log.shown[2].replaces, 0, "another tag is a new notice");
    }

    #[tokio::test]
    async fn a_server_that_comes_up_later_gets_the_next_notice() {
        let f = late_fixture(&["body"], 2).await;
        assert!(f.notifier.show(notice("s/1", "lost")));
        assert!(f.notifier.show(notice("s/1", "shown")));
        until(|| f.log.lock().unwrap().shown.len() == 1).await;
        assert_eq!(f.log.lock().unwrap().shown[0].body, "shown");
    }

    #[tokio::test]
    async fn a_plain_server_gets_the_text_as_is_and_no_actions() {
        let f = fixture(&["body"]).await;
        assert!(f.notifier.show(notice("s/1", "a <b> & c")));
        until(|| f.log.lock().unwrap().shown.len() == 1).await;
        let log = f.log.lock().unwrap();
        assert_eq!(log.shown[0].body, "a <b> & c");
        assert!(log.shown[0].actions.is_empty());
    }

    #[tokio::test]
    async fn a_click_reports_the_tag_and_a_withdrawn_notice_is_closed() {
        let f = fixture(&["actions"]).await;
        assert!(f.notifier.show(notice("s/1", "one")));
        assert!(f.notifier.show(notice("s/2", "two")));
        until(|| f.log.lock().unwrap().shown.len() == 2).await;
        let iface = f
            .server
            .object_server()
            .interface::<_, Stub>(PATH)
            .await
            .unwrap();
        // The token of another notice never goes with this click.
        for (id, token) in [(2, "for-two"), (1, "for-one"), (2, "not a token")] {
            Stub::activation_token(iface.signal_emitter(), id, token)
                .await
                .unwrap();
        }
        Stub::action_invoked(iface.signal_emitter(), 99, "default")
            .await
            .unwrap();
        Stub::action_invoked(iface.signal_emitter(), 2, "other")
            .await
            .unwrap();
        Stub::action_invoked(iface.signal_emitter(), 2, "default")
            .await
            .unwrap();
        until(|| !f.clicks.lock().unwrap().is_empty()).await;
        Stub::activation_token(iface.signal_emitter(), 2, "for-two")
            .await
            .unwrap();
        Stub::action_invoked(iface.signal_emitter(), 2, "default")
            .await
            .unwrap();
        until(|| f.clicks.lock().unwrap().len() == 2).await;
        assert!(f.notifier.withdraw("s/1".into()));
        until(|| !f.log.lock().unwrap().closed.is_empty()).await;
        let two = Arc::<str>::from("s/2");
        assert_eq!(
            *f.clicks.lock().unwrap(),
            [(Arc::clone(&two), None), (two, Some("for-two".into()))]
        );
        assert_eq!(f.log.lock().unwrap().closed, [1]);
    }

    #[tokio::test]
    async fn a_group_goes_at_once_and_the_others_stay() {
        let f = fixture(&["actions"]).await;
        let tags = ["a:1\u{1f}4", "a:1\u{1f}5\u{1f}call", "a:10\u{1f}4", "app"];
        for tag in tags {
            assert!(f.notifier.show(notice(tag, "text")));
        }
        until(|| f.log.lock().unwrap().shown.len() == tags.len()).await;
        assert!(f.notifier.withdraw_group("a:1".into()));
        until(|| f.log.lock().unwrap().closed.len() == 2).await;
        // The one after it shows that nothing more went.
        assert!(f.notifier.withdraw("app".into()));
        until(|| f.log.lock().unwrap().closed.len() == 3).await;
        assert_eq!(f.log.lock().unwrap().closed, [1, 2, 4]);
    }

    /// A click followed at once by its close (GNOME, dunst) still reports
    /// the click; a dismissed notice is then forgotten, so the next notice
    /// with its tag is a new one.
    #[tokio::test]
    async fn a_click_then_its_close_reports_the_click_and_forgets_the_notice() {
        let f = fixture(&["actions"]).await;
        assert!(f.notifier.show(notice("s/1", "one")));
        until(|| f.log.lock().unwrap().shown.len() == 1).await;
        let iface = f
            .server
            .object_server()
            .interface::<_, Stub>(PATH)
            .await
            .unwrap();
        for _ in 0..20 {
            Stub::action_invoked(iface.signal_emitter(), 1, "default")
                .await
                .unwrap();
        }
        Stub::notification_closed(iface.signal_emitter(), 1, DISMISSED_BY_USER)
            .await
            .unwrap();
        until(|| f.clicks.lock().unwrap().len() == 20).await;
        assert!(f.notifier.show(notice("s/1", "two")));
        until(|| f.log.lock().unwrap().shown.len() == 2).await;
        assert_eq!(f.log.lock().unwrap().shown[1].replaces, 0);
    }
}
