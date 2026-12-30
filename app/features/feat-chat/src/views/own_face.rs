//! The user's own picture in the user bar, with the green ring of the
//! channel list while they speak: it says that the microphone hears them.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/features/voice/UserBar.ts` and
//! `Client/src/styles/app/user-bar.css`.
//! A view of its own, so that a ring tells none of the columns that listen
//! to the shell to draw themselves again (G-781).

use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::CallStatus;
use owncord_services::{Spot, member_picture};
use owncord_ui::components::status_color;
use owncord_ui::{Avatar, AvatarPicture, Theme};
use owncord_viewmodel::ViewModels;

use super::shell::ServerShell;

/// Whether the media server hears this user, in whichever call they are.
fn heard(m: &ViewModels, cx: &App) -> bool {
    matches!(m.voice.read(cx).status(), CallStatus::Held { media, .. } if media.own_speaking)
}

/// The picture.
pub(crate) struct OwnFace {
    shell: WeakEntity<ServerShell>,
    ring: bool,
    _voice: Subscription,
}

impl OwnFace {
    pub(super) fn of(models: &Entity<ViewModels>, cx: &mut Context<ServerShell>) -> Entity<Self> {
        let shell = cx.entity().downgrade();
        cx.new(|cx| Self::new(shell, models, cx))
    }

    fn new(
        shell: WeakEntity<ServerShell>,
        models: &Entity<ViewModels>,
        cx: &mut Context<Self>,
    ) -> Self {
        let (voice, models) = (models.read(cx).voice.clone(), models.clone());
        let ring = heard(models.read(cx), cx);
        // The call changes with every report of who speaks and with every
        // measurement.
        let voice = cx.observe(&voice, move |this: &mut Self, _, cx| {
            let ring = heard(models.read(cx), cx);
            if ring != this.ring {
                this.ring = ring;
                cx.notify();
            }
        });
        Self {
            shell,
            ring,
            _voice: voice,
        }
    }
}

/// The picture of the user of the server on screen.
pub(super) fn own_picture(m: &ViewModels, cx: &App) -> Option<AvatarPicture> {
    let (session, user) = (m.servers.read(cx).active()).and_then(|e| e.session.zip(e.user))?;
    member_picture(m, session, user, Spot("user-bar", 0), cx)
}

/// Their name.
pub(super) fn own_name(m: &ViewModels, cx: &App) -> SharedString {
    (m.servers.read(cx).active())
        .and_then(|e| m.own_name(e, cx))
        .map(|n| SharedString::from(n.to_string()))
        .unwrap_or_default()
}

impl Render for OwnFace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = Theme::of(cx).colors;
        let face = self.shell.upgrade().map(|shell| {
            let shell = shell.read(cx);
            let m = shell.models.read(cx);
            let fill = status_color(shell.own_presence(cx).status, &c);
            let face = Avatar::new(own_name(m, cx), px(32.)).picture(own_picture(m, cx));
            (face, fill)
        });
        let ring = self.ring;
        div()
            .flex_none()
            .relative()
            .when(ring, |d| d.debug_selector(|| "own-speaking".into()))
            .children(face.map(|(face, fill)| {
                let face = if ring { face.ring(c.green) } else { face };
                // The status, with an edge that lets some of it through.
                let dot = div()
                    .absolute()
                    .left(px(22.))
                    .top(px(21.))
                    .size(px(12.))
                    .rounded_full()
                    .border_3()
                    .border_color(fill.blend(c.bg_tertiary.opacity(0.6)))
                    .bg(fill);
                div().child(face).child(dot)
            }))
    }
}
