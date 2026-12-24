//! The system's notices about direct message calls: one while a call rings,
//! taken down when it no longer does, and one for a missed call, with the
//! toast that says it in the app.
//!
//! The rules follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/direct-messages/callAlerts.ts`: Do Not Disturb shows
//! no notice, but the taskbar flashes.

use std::collections::HashMap;
use std::time::Instant;

use gpui::App;
use owncord_client::notify::AlertView as _;
use owncord_client::platform::{NoticeTag, NoticeTarget, NoticeWords, Notifier};
use owncord_client::types::{CallEvent, IncomingCall, SessionId};
use owncord_ui::{Key, Text, Toast, ToastKind, UserText};
use owncord_viewmodel::ViewModels;

use crate::alerts::view::ModelView;

/// The notices of calls that ring, one per session.
#[derive(Debug, Default)]
pub(super) struct CallNotices {
    shown: HashMap<SessionId, NoticeTag>,
    /// Calls whose event came before the state that shows them.
    early: HashMap<SessionId, IncomingCall>,
}

impl CallNotices {
    /// Takes the notices down of calls that no longer ring, however they
    /// ended.
    pub(super) fn withdraw_ended(
        &mut self,
        notifier: &dyn Notifier,
        models: &ViewModels,
        cx: &App,
    ) {
        let calls = models.calls.read(cx);
        self.shown.retain(|session, tag| {
            let rings = calls.rings_in(*session, tag.channel);
            if !rings {
                notifier.withdraw(tag);
            }
            rings
        });
    }

    /// The early calls that ring by now, to tell of them. Forgets those
    /// that would be over.
    pub(super) fn arrived(
        &mut self,
        models: &ViewModels,
        now: Instant,
        cx: &App,
    ) -> Vec<(SessionId, IncomingCall)> {
        let calls = models.calls.read(cx);
        let rings =
            |session: &SessionId, call: &mut IncomingCall| calls.rings_in(*session, call.channel);
        self.early.retain(|_, call| call.until > now);
        self.early.extract_if(rings).collect()
    }

    /// Tells the user of `event`, as far as the call's card does not.
    pub(super) fn on_event(
        &mut self,
        event: &CallEvent,
        view: &ModelView<'_>,
        words: &NoticeWords,
        notifier: &dyn Notifier,
    ) -> Told {
        let away = !view.window_focused();
        let popup = away && !view.dnd() && view.prefs().desktop_notifications;
        let session = view.session();
        // A newer call takes the place of an early one, and an end ends it.
        let (CallEvent::Ringing(c) | CallEvent::Missed(c) | CallEvent::Replaced(c)) = event;
        let ringing = matches!(event, CallEvent::Ringing(_));
        (self.early).retain(|s, e| *s != session || !ringing && e.channel != c.channel);
        match event {
            CallEvent::Ringing(call) => {
                // Over already, or the state that shows it still comes.
                if !view.rings(call.channel) {
                    self.early.insert(session, call.clone());
                    return Told::default();
                }
                if popup {
                    let notice = notice(call, false, view, words);
                    self.shown.insert(session, notice.tag.clone());
                    notifier.show(notice);
                }
                // Also under Do Not Disturb: it is all the user would see.
                Told {
                    flash: away && view.prefs().flash_taskbar,
                    toast: None,
                }
            }
            CallEvent::Missed(call) => {
                if popup {
                    notifier.show(notice(call, true, view, words));
                }
                Told {
                    flash: false,
                    toast: Some(on_server(missed(call, view), view)),
                }
            }
            // The newer call's notice is the one to act on.
            CallEvent::Replaced(call) => Told {
                flash: false,
                toast: Some(on_server(
                    match view.group_name(call.channel) {
                        Some(name) => {
                            Text::new(Key::CallMissedGroup).arg("name", UserText::new(name).0)
                        }
                        None => missed(call, view),
                    },
                    view,
                )),
            },
        }
    }
}

/// What is left to do for a call event.
#[derive(Debug, Default)]
pub(super) struct Told {
    /// Ask for attention.
    pub flash: bool,
    /// Say this.
    pub toast: Option<Text>,
}

impl Told {
    pub(super) fn deliver(self, cx: &mut App) {
        if self.flash {
            crate::window::main::flash(cx);
        }
        if let Some(text) = self.toast {
            Toast::new(ToastKind::Info, text).show(cx);
        }
    }
}

/// The caller as everything else names them; the handle for somebody the
/// member list does not know.
fn caller(call: &IncomingCall, view: &ModelView<'_>) -> String {
    (view.user_name(call.from)).unwrap_or_else(|| call.username.to_string())
}

fn missed(call: &IncomingCall, view: &ModelView<'_>) -> Text {
    Text::new(Key::NoticeMissedCall).arg("name", UserText::new(caller(call, view)).0)
}

/// `text` with the server's name, once the user is signed in to more than one.
fn on_server(text: Text, view: &ModelView<'_>) -> Text {
    match view.server_label() {
        Some(server) => Text::new(Key::CallOnServer)
            .arg("text", text.resolve())
            .arg("server", UserText::new(server).0),
        None => text,
    }
}

fn notice(
    call: &IncomingCall,
    missed: bool,
    view: &ModelView<'_>,
    words: &NoticeWords,
) -> owncord_client::platform::Notice {
    let target = NoticeTarget {
        session: view.session(),
        server: view.server_key(),
        channel: call.channel,
        message: None,
    };
    words.call(
        &caller(call, view),
        missed,
        view.server_label().as_deref(),
        view.streamer_mode(),
        target,
    )
}
