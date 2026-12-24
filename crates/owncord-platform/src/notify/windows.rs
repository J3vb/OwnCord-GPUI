//! Windows notices: WinRT toasts with protocol activation (design note
//! section 5, D-40). A click opens the notice's `owncord-next://` link
//! through the registered handler, so it works whether or not the app
//! still runs. WinRT calls pump messages, so they run on one worker thread
//! of their own, never on GPUI's.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;

use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{
    NotificationSetting, ToastNotification, ToastNotificationManager,
};
use windows::core::{HSTRING, Result as WinResult};

use super::{NOTICE_QUEUE, NotifyOptions, OsNotice};

/// Registers `app_id` with its display name for this user and gives this
/// process that id, so its toasts, taskbar button and jump list group under
/// it. An unpackaged app's toasts show only when the
/// `HKCU\Software\Classes\AppUserModelId\<id>` key exists, so this writes it
/// before any toast, in every build. Call once in `main`, before any window
/// or notifier.
///
/// # Errors
///
/// When the key cannot be written or Windows refuses the id; the process id
/// is still set when only the key fails.
pub fn set_process_app_id(app_id: &str, display_name: &str) -> std::io::Result<()> {
    let registered = register_app_id(app_id, display_name);
    // SAFETY: the HSTRING outlives the call, which copies the id.
    let set = unsafe {
        windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(app_id))
    };
    registered?;
    set.map_err(std::io::Error::from)
}

fn register_app_id(app_id: &str, display_name: &str) -> std::io::Result<()> {
    use windows_registry::CURRENT_USER;
    let path = format!(r"Software\Classes\AppUserModelId\{app_id}");
    let named = CURRENT_USER
        .open(&path)
        .and_then(|k| k.get_string("DisplayName"));
    if named.is_ok_and(|n| n == display_name) {
        return Ok(());
    }
    CURRENT_USER
        .create(&path)
        .and_then(|k| k.set_string("DisplayName", display_name))
        .map_err(std::io::Error::from)
}

/// Why the notifier could not start.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NotifyError {
    /// The worker thread could not start.
    #[error("the notification worker could not start: {0}")]
    Worker(#[from] std::io::Error),
}

enum Command {
    Show(OsNotice),
    Withdraw(Arc<str>),
    WithdrawGroup(Arc<str>),
}

/// Shows toasts from a worker thread. Dropping it stops the worker; toasts
/// already shown stay in the Action Center and still open their links.
#[derive(Debug)]
pub struct ToastNotifier {
    commands: Option<SyncSender<Command>>,
    worker: Option<JoinHandle<()>>,
}

impl ToastNotifier {
    /// Starts the worker. The process must already carry the app id
    /// (`set_app_user_model_id`) and the id must be registered
    /// (`scheme::register_app_id`) for Windows to show the toasts.
    ///
    /// # Errors
    ///
    /// When the thread cannot start.
    pub fn start(options: NotifyOptions) -> Result<Self, NotifyError> {
        let (commands, rx) = sync_channel(NOTICE_QUEUE);
        let worker = std::thread::Builder::new()
            .name("owncord-toasts".into())
            .spawn(move || run(&options, &rx))?;
        Ok(Self {
            commands: Some(commands),
            worker: Some(worker),
        })
    }

    /// Queues `notice`; `false` when the queue is full or the worker ended.
    pub fn show(&self, notice: OsNotice) -> bool {
        self.send(Command::Show(notice))
    }

    /// Queues the removal of the toast with `tag`.
    pub fn withdraw(&self, tag: Arc<str>) -> bool {
        self.send(Command::Withdraw(tag))
    }

    /// Queues the removal of every toast of `group`, those that an earlier
    /// run left in the Action Center too.
    pub fn withdraw_group(&self, group: Arc<str>) -> bool {
        self.send(Command::WithdrawGroup(group))
    }

    fn send(&self, command: Command) -> bool {
        match self.commands.as_ref().map(|c| c.try_send(command)) {
            Some(Ok(())) => true,
            Some(Err(TrySendError::Full(_) | TrySendError::Disconnected(_))) | None => false,
        }
    }
}

impl Drop for ToastNotifier {
    fn drop(&mut self) {
        // Closing the queue ends the worker after its current call.
        self.commands = None;
        drop(self.worker.take());
    }
}

/// Whether Windows shows the notices of `app_id`: the user, the app's own
/// switch and a policy can each turn them off. `None` when Windows does not
/// say. Call off the UI thread.
pub fn allowed(app_id: &str) -> Option<bool> {
    let setting = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))
        .and_then(|n| n.Setting());
    match setting {
        Ok(setting) => Some(setting == NotificationSetting::Enabled),
        Err(e) => {
            tracing::debug!(error = %e, "the notification setting is unknown");
            None
        }
    }
}

fn run(options: &NotifyOptions, commands: &Receiver<Command>) {
    let app_id = HSTRING::from(options.app_id.as_str());
    let notifier = match ToastNotificationManager::CreateToastNotifierWithId(&app_id) {
        Ok(n) => n,
        Err(e) => {
            tracing::info!(error = %e, "notifications are off");
            return;
        }
    };
    while let Ok(command) = commands.recv() {
        let done = match command {
            Command::Show(notice) => toast(&notice).and_then(|t| notifier.Show(&t)),
            Command::Withdraw(tag) => ToastNotificationManager::History()
                .and_then(|h| h.RemoveGroupedTagWithId(&short(&tag), &group(&tag), &app_id)),
            Command::WithdrawGroup(group) => ToastNotificationManager::History()
                .and_then(|h| h.RemoveGroupWithId(&short(&group), &app_id)),
        };
        if let Err(e) = done {
            tracing::debug!(error = %e, "a toast call failed");
        }
    }
}

/// The toast for `notice`: replaces the toast with the same tag, and a
/// click launches its link.
fn toast(notice: &OsNotice) -> WinResult<ToastNotification> {
    let toast = ToastNotification::CreateToastNotification(&toast_xml(notice)?)?;
    toast.SetTag(&short(&notice.tag))?;
    toast.SetGroup(&group(&notice.tag))?;
    Ok(toast)
}

/// Builds the toast XML through the DOM, so no text is ever parsed as XML.
fn toast_xml(notice: &OsNotice) -> WinResult<XmlDocument> {
    let doc = XmlDocument::new()?;
    let toast = doc.CreateElement(&HSTRING::from("toast"))?;
    if let Some(link) = &notice.launch {
        toast.SetAttribute(&HSTRING::from("activationType"), &HSTRING::from("protocol"))?;
        toast.SetAttribute(&HSTRING::from("launch"), &HSTRING::from(link.as_str()))?;
    }
    doc.AppendChild(&toast)?;
    let visual = doc.CreateElement(&HSTRING::from("visual"))?;
    toast.AppendChild(&visual)?;
    let binding = doc.CreateElement(&HSTRING::from("binding"))?;
    binding.SetAttribute(&HSTRING::from("template"), &HSTRING::from("ToastGeneric"))?;
    visual.AppendChild(&binding)?;
    for text in [&notice.title, &notice.body] {
        let line = doc.CreateElement(&HSTRING::from("text"))?;
        line.SetInnerText(&HSTRING::from(text.as_str()))?;
        binding.AppendChild(&line)?;
    }
    // OwnCord plays its own chime (D-231); Windows would add a second one.
    let audio = doc.CreateElement(&HSTRING::from("audio"))?;
    audio.SetAttribute(&HSTRING::from("silent"), &HSTRING::from("true"))?;
    toast.AppendChild(&audio)?;
    Ok(doc)
}

/// The toast group of the notice with `tag`.
fn group(tag: &str) -> HSTRING {
    short(super::group_of(tag))
}

/// A toast's tag and its group are at most 64 characters each (16 before
/// Windows 10 1703): the 64-bit FNV-1a hash of `name`, as 16 hex digits.
/// The same in every run and version, so a later one finds the toasts.
fn short(name: &str) -> HSTRING {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in name.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    HSTRING::from(format!("{hash:016x}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(launch: Option<&str>) -> OsNotice {
        OsNotice {
            tag: "chat.example:8443\u{1f}4".into(),
            title: "#general <x>".into(),
            body: "owl: a & b \"c\"".into(),
            launch: launch.map(str::to_owned),
        }
    }

    #[test]
    fn the_toast_launches_its_link_and_carries_the_text_as_text() {
        let xml = toast_xml(&notice(Some(
            "owncord-next://message/4/9?host=chat.example%3A8443",
        )))
        .unwrap()
        .GetXml()
        .unwrap()
        .to_string();
        assert!(xml.contains(r#"activationType="protocol""#), "{xml}");
        assert!(
            xml.contains(r#"launch="owncord-next://message/4/9?host=chat.example%3A8443""#),
            "{xml}"
        );
        assert!(xml.contains("<text>#general &lt;x&gt;</text>"), "{xml}");
        assert!(xml.contains("owl: a &amp; b"), "{xml}");
        assert!(xml.contains(r#"<audio silent="true"/>"#), "{xml}");
        let plain = toast_xml(&notice(None))
            .unwrap()
            .GetXml()
            .unwrap()
            .to_string();
        assert!(!plain.contains("launch"), "{plain}");
    }

    #[test]
    fn a_toast_tag_is_short_and_stable() {
        let a = short("chat.example:8443\u{1f}4");
        assert_eq!(a.len(), 16);
        assert_eq!(a, short("chat.example:8443\u{1f}4"));
        assert_ne!(a, short("chat.example:8443\u{1f}5"));
        assert_eq!(short(""), "cbf29ce484222325");
    }

    #[test]
    fn the_toasts_of_a_server_share_a_group_of_their_own() {
        let one = toast(&notice(None)).unwrap();
        let server = short("chat.example:8443");
        assert_eq!(one.Group().unwrap(), server);
        assert_ne!(one.Tag().unwrap(), server);
        assert_eq!(group("chat.example:8443\u{1f}5\u{1f}call"), server);
        assert_ne!(group("chat.example:844\u{1f}4"), server);
    }
}
