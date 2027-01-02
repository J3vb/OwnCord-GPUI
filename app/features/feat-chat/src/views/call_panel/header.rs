//! The buttons of a direct message's header that call: Call, and in the main
//! pane Start a video call. Each calls, or joins a call that runs.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Entity, IntoElement as _, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, Window, px,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::kit::{IconName, MenuItem, icon};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::{DmCallView, ViewModels};

use super::button::{Look, Size, call_face};
use crate::ChatActions;

/// A direct message of a server.
type Place = (SessionId, ChannelId);

/// Which button of a header this is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::views) enum HeaderCall {
    Main,
    Video,
    Popup,
}

impl HeaderCall {
    fn button(self) -> (&'static str, IconName, f32) {
        match self {
            Self::Main => ("main-call", IconName::Phone, 18.),
            Self::Video => ("main-video-call", IconName::Camera, 18.),
            Self::Popup => ("dm-popup-call", IconName::Phone, 16.),
        }
    }

    /// What it says and how it looks while the DM's call is `view`, and
    /// whether a press starts a call. A call the user is in is green; the
    /// video button only rests.
    fn face(self, view: &DmCallView) -> (Key, Look, bool) {
        let (label, look, start) = match view {
            DmCallView::None => (Key::CallStart, Look::Bare, true),
            DmCallView::Live { .. } => (Key::CallJoin, Look::Bare, false),
            DmCallView::Incoming(_) => (Key::CallAcceptLong, Look::Bare, false),
            _ => (Key::CallRunning, Look::Running, false),
        };
        match self {
            Self::Video => {
                let look = if look == Look::Running {
                    Look::Off
                } else {
                    look
                };
                (Key::CallStartVideo, look, start)
            }
            Self::Main if start => (Key::CallStartInDm, look, start),
            _ => (label, look, start),
        }
    }
}

/// What a button says and how it looks now.
struct Ready {
    label: Text,
    look: Look,
    /// A press starts a call.
    start: bool,
}

fn ready(which: HeaderCall, m: &ViewModels, (session, dm): Place, cx: &App) -> Ready {
    let (label, look, start) = which.face(&m.dm_call(session, dm, cx));
    let may = super::super::call_card::may_join(m, session, dm, cx);
    let label = Text::new(label);
    let label = match super::super::dm_waiting::waits_for(m, session, dm, cx).filter(|_| start) {
        Some(name) => Text::new(Key::DmWaitingCall)
            .arg("action", label.resolve())
            .arg("name", name),
        None => label,
    };
    let look = if may || look == Look::Running {
        look
    } else {
        Look::Off
    };
    Ready { label, look, start }
}

/// What a press does.
fn pressed(
    which: HeaderCall,
    start: bool,
    models: &Entity<ViewModels>,
    chat: &Rc<dyn ChatActions>,
    (session, dm): Place,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let (models, chat) = (models.clone(), Rc::clone(chat));
    move |_, cx| {
        if !super::super::call_card::may_join(models.read(cx), session, dm, cx) {
            return;
        }
        match (which == HeaderCall::Video, start) {
            (true, true) => chat.start_video_call(session, dm, cx),
            (true, false) => chat.answer_call_with_video(session, dm, cx),
            (false, true) => chat.start_call(session, dm, cx),
            (false, false) => chat.answer_call(session, dm, cx),
        }
    }
}

/// The video button as a row of a menu, while a press of it does something.
pub(in crate::views) fn video_call_item(
    models: &Entity<ViewModels>,
    chat: &Rc<dyn ChatActions>,
    dm: Place,
    cx: &App,
) -> Option<MenuItem> {
    let which = HeaderCall::Video;
    let now = ready(which, models.read(cx), dm, cx);
    let press = pressed(which, now.start, models, chat, dm);
    (now.look == Look::Bare).then(|| MenuItem::new(now.label, press).icon(which.button().1))
}

pub(in crate::views) fn call_header_button(
    which: HeaderCall,
    models: &Entity<ViewModels>,
    chat: &Rc<dyn ChatActions>,
    (session, dm): (SessionId, ChannelId),
    cx: &App,
) -> AnyElement {
    let Ready { label, look, start } = ready(which, models.read(cx), (session, dm), cx);
    let (id, glyph, size) = which.button();
    let press = pressed(which, start, models, chat, (session, dm));
    let muted = Theme::of(cx).colors.text_muted;
    call_face(id, label.resolve(), look, Size::Header, cx)
        .child(icon(glyph).size(px(size)))
        .when(look == Look::Bare, |d| {
            d.text_color(muted)
                .on_click(move |_, window, cx| press(window, cx))
        })
        .into_any_element()
}
