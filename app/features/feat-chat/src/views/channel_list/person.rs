//! The row of somebody in a voice channel.

use gpui::{
    AnyElement, App, IntoElement as _, ParentElement as _, SharedString, Styled as _, WeakEntity,
    div, px,
};
use owncord_client::types::ChannelId;
use owncord_services::{Person, Spot, member_picture, opens_profile};
use owncord_ui::components::{ParticipantMark, VoiceParticipantRow};
use owncord_ui::kit::IconName;
use owncord_ui::{Key, Text, UserText};
use owncord_viewmodel::VoiceParticipant;

use super::{Plan, person_key};
use crate::views::identity::{not_decrypted_mark, shield_mark};
use crate::views::panels::silence_mark;
use crate::views::shell::ServerShell;
use crate::views::{voice_person, voice_rooms};

/// Somebody in voice channel `id`.
pub(super) fn person_row(
    shell: &ServerShell,
    plan: &Plan,
    ix: usize,
    id: ChannelId,
    p: &VoiceParticipant,
    me: &WeakEntity<ServerShell>,
    cx: &App,
) -> AnyElement {
    let session = plan.session;
    let name = if p.name.is_empty() {
        Text::new(Key::VoiceUnknownMember).resolve()
    } else {
        SharedString::from(p.name.to_string())
    };
    let mut row =
        VoiceParticipantRow::new(person_key(p.user), UserText::new(name.clone()), p.speaking)
            .video(p.camera, p.live)
            .own(plan.viewer == Some(p.user))
            .picture(session.and_then(|s| {
                let spot = Spot("participant", p.user.get());
                member_picture(shell.models.read(cx), s, p.user, spot, cx)
            }));
    if session.is_some() {
        let keys = &shell.channel_rows.keys;
        row = row.focus(keys.drawn_row(ix, person_key(p.user), cx));
    }
    if shell.click_shows(id, p, cx) {
        let (me, user) = (me.clone(), p.user);
        row = row.on_click(move |_, cx| {
            me.update(cx, |s, cx| s.click_participant(id, user, cx))
                .ok();
        });
    } else if let Some(session) = session {
        row = row.on_person(opens_profile(Person {
            session,
            user: p.user,
        }));
    }
    let own = plan.viewer == Some(p.user);
    row = voice_person::doing_and_music(row, (shell, ix), p, own, &name, cx);
    if let Some(silence) = p.silence {
        row = row.mark(silence_mark(silence));
    }
    if let Some(session) = session.filter(|_| !own) {
        if shell.chat.peer_sound(session, p.user, cx).heard().percent() == 0 {
            row = row.mark(ParticipantMark {
                icon: IconName::VolumeX,
                danger: false,
                tooltip: Some(Key::ParticipantMutedForYou),
            });
        }
        let (shell, user) = (me.clone(), p.user);
        row = row.on_menu(move |at, window, cx| {
            drop(shell.update(cx, |s, cx| {
                s.open_volume_menu(session, user, at, window, cx);
            }));
        });
    }
    if let (Some(session), Some(shield)) = (session, &p.shield) {
        let (size, shell) = (14., me);
        let key = shield
            .not_decrypted
            .then(|| not_decrypted_mark(p.user, size, cx));
        row = row.end(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .children(key)
                .child(shield_mark(shell, session, p.user, shield, size, cx))
                .into_any_element(),
        );
    }
    let row = row.into_any_element();
    voice_rooms::draggable(shell, session, id, p.user, name, row, cx)
}
