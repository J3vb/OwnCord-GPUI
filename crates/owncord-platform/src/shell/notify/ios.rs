//! Notices on an iPhone: the system's notification center (design note
//! section 5, D-723). Its calls hand the work to another process and return,
//! so there is no worker. A tap brings the link of its notice back, also of one
//! that an earlier run of the app showed.

use std::fmt;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::mpsc::sync_channel;
use std::time::Duration;

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread as _, DefinedClass as _, define_class, msg_send};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSettings, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use super::{OsNotice, group_of};

/// How long the system may take to say what the user allows.
const ANSWER_WITHIN: Duration = Duration::from_secs(5);
/// The link of a notice, in what the system keeps with it.
const LINK: &str = "link";

/// Called on the main thread with the link of a notice the user tapped; empty
/// when it had none.
pub type TapHandler = Arc<dyn Fn(&str) + Send + Sync>;

fn center() -> Retained<UNUserNotificationCenter> {
    UNUserNotificationCenter::currentNotificationCenter()
}

/// Shows notices and hears the taps on them. Once it is dropped, notices
/// still show while the app is away, and a tap only opens the app.
pub struct CenterNotifier {
    /// The center itself does not keep it.
    _taps: Retained<Taps>,
}

impl fmt::Debug for CenterNotifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CenterNotifier").finish_non_exhaustive()
    }
}

// SAFETY: after it is made, nothing but the system uses the object, and all it
// holds is a handler that every thread may call.
unsafe impl Send for CenterNotifier {}
// SAFETY: as above.
unsafe impl Sync for CenterNotifier {}

impl CenterNotifier {
    /// Hears the taps from now on. Call it once, before the app finished
    /// launching: else the tap that started the app is lost.
    #[must_use]
    pub fn start(on_tap: TapHandler) -> Self {
        let taps = Taps::new(on_tap);
        center().setDelegate(Some(ProtocolObject::from_ref(&*taps)));
        Self { _taps: taps }
    }

    /// Shows `notice` at once, without a sound: OwnCord plays its own (D-231).
    /// Nothing shows while the user does not allow it. Always takes it.
    pub fn show(&self, notice: OsNotice) -> bool {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&notice.title));
        content.setBody(&NSString::from_str(&notice.body));
        content.setThreadIdentifier(&NSString::from_str(group_of(&notice.tag)));
        if let Some(link) = &notice.launch {
            let kept = NSDictionary::from_slices(
                &[&*NSString::from_str(LINK)],
                &[&*NSString::from_str(link)],
            );
            // SAFETY: a list of any keys and values is what the call takes.
            let kept = unsafe { kept.cast_unchecked() };
            // SAFETY: a text by a text, which the system can keep.
            unsafe { content.setUserInfo(kept) };
        }
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&notice.tag),
            &content,
            None,
        );
        let done = RcBlock::new(|error: *mut NSError| {
            // SAFETY: null, or an error that lives as long as the call.
            if let Some(error) = unsafe { error.as_ref() } {
                tracing::debug!(code = error.code(), "a notice was not shown");
            }
        });
        center().addNotificationRequest_withCompletionHandler(&request, Some(&done));
        true
    }

    /// Takes the notice with `tag` back. Always takes the call.
    pub fn withdraw(&self, tag: Arc<str>) -> bool {
        remove(&[NSString::from_str(&tag)]);
        true
    }

    /// Takes every notice of `group` back, those of an earlier run too. Always
    /// takes the call.
    pub fn withdraw_group(&self, group: Arc<str>) -> bool {
        let found = RcBlock::new(move |shown: NonNull<NSArray<UNNotification>>| {
            // SAFETY: a list that lives as long as the call.
            let shown = unsafe { shown.as_ref() };
            let tags: Vec<_> = (shown.iter())
                .map(|notice| notice.request().identifier())
                .filter(|tag| group_of(&tag.to_string()) == &*group)
                .collect();
            if !tags.is_empty() {
                remove(&tags);
            }
        });
        center().getDeliveredNotificationsWithCompletionHandler(&found);
        true
    }
}

fn remove(tags: &[Retained<NSString>]) {
    let tags = NSArray::from_retained_slice(tags);
    let center = center();
    center.removePendingNotificationRequestsWithIdentifiers(&tags);
    center.removeDeliveredNotificationsWithIdentifiers(&tags);
}

define_class!(
    // SAFETY: `NSObject` asks nothing of what inherits from it, and this has
    // no `Drop` of its own.
    #[unsafe(super(NSObject))]
    #[name = "OwnCordNoticeTaps"]
    #[ivars = TapHandler]
    struct Taps;

    // SAFETY: asks nothing.
    unsafe impl NSObjectProtocol for Taps {}

    // SAFETY: the methods have the signatures of the protocol, and each calls
    // its block once.
    unsafe impl UNUserNotificationCenterDelegate for Taps {
        /// A notice comes while the app is in front: the policy above decided
        /// that it shows (D-723), so it does.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn in_front(
            &self,
            _center: &UNUserNotificationCenter,
            _notice: &UNNotification,
            show: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            show.call((
                UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List,
            ));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn tapped(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            done: &DynBlock<dyn Fn()>,
        ) {
            let content = response.notification().request().content();
            let link = (content.userInfo())
                .objectForKey(&NSString::from_str(LINK))
                .and_then(|link| link.downcast::<NSString>().ok());
            let link = link.map(|link| link.to_string());
            (self.ivars())(link.as_deref().unwrap_or_default());
            done.call(());
        }
    }
);

impl Taps {
    fn new(on_tap: TapHandler) -> Retained<Self> {
        let this = Self::alloc().set_ivars(on_tap);
        // SAFETY: the initialiser of `NSObject`.
        unsafe { msg_send![super(this), init] }
    }
}

/// What the user said about notices. Waits for the system: not for the UI
/// thread.
fn said() -> Option<UNAuthorizationStatus> {
    let (tell, told) = sync_channel(1);
    let answer = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
        // SAFETY: an object that lives as long as the call.
        let status = unsafe { settings.as_ref() }.authorizationStatus();
        tell.try_send(status).ok();
    });
    center().getNotificationSettingsWithCompletionHandler(&answer);
    told.recv_timeout(ANSWER_WITHIN).ok()
}

/// Whether the system shows the notices of the app. `None` when it does not
/// say. Call off the UI thread.
#[must_use]
pub fn allowed() -> Option<bool> {
    let no = [
        UNAuthorizationStatus::NotDetermined,
        UNAuthorizationStatus::Denied,
    ];
    said().map(|status| !no.contains(&status))
}

/// Has the system ask the user for leave to show notices, which it does one
/// time only. Returns whether the user still had to answer. Call off the UI
/// thread.
pub fn ask() -> bool {
    if said() != Some(UNAuthorizationStatus::NotDetermined) {
        return false;
    }
    let answered = RcBlock::new(|allowed: Bool, _: *mut NSError| {
        tracing::info!(
            allowed = allowed.as_bool(),
            "the user was asked for notices"
        );
    });
    center().requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert,
        &answered,
    );
    true
}
