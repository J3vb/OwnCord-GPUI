//! The buttons of a direct message's header that call: Call, and in the main
//! pane Start a video call. Each calls, or joins a call that runs.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Entity, IntoElement as _, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _, px,
};
use owncord_client::types::{ChannelId, SessionId};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::{DmCallView, ViewModels};

use super::button::{Look, Size, call_face};
use crate::ChatActions;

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

pub(in crate::views) fn call_header_button(
    which: HeaderCall,
    models: &Entity<ViewModels>,
    chat: &Rc<dyn ChatActions>,
    (session, dm): (SessionId, ChannelId),
    cx: &App,
) -> AnyElement {
    let m = models.read(cx);
    let (label, look, start) = which.face(&m.dm_call(session, dm, cx));
    let ready = super::super::call_card::may_join(m, session, dm, cx);
    let label = Text::new(label).resolve();
    let label = match super::super::dm_waiting::waits_for(m, session, dm, cx).filter(|_| start) {
        Some(name) => Text::new(Key::DmWaitingCall)
            .arg("action", label)
            .arg("name", name)
            .resolve(),
        None => label,
    };
    let look = if ready || look == Look::Running {
        look
    } else {
        Look::Off
    };
    let (id, glyph, size) = which.button();
    let (models, chat) = (models.clone(), Rc::clone(chat));
    let muted = Theme::of(cx).colors.text_muted;
    call_face(id, label, look, Size::Header, cx)
        .child(icon(glyph).size(px(size)))
        .when(look == Look::Bare, |d| {
            d.text_color(muted).on_click(move |_, _, cx| {
                if !super::super::call_card::may_join(models.read(cx), session, dm, cx) {
                    return;
                }
                match (which == HeaderCall::Video, start) {
                    (true, true) => chat.start_video_call(session, dm, cx),
                    (true, false) => chat.answer_call_with_video(session, dm, cx),
                    (false, true) => chat.start_call(session, dm, cx),
                    (false, false) => chat.answer_call(session, dm, cx),
                }
            })
        })
        .into_any_element()
}
