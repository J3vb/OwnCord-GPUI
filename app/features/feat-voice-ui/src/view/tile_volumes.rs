//! The volumes in the menu of a tile or a person (UI-180): how loud somebody
//! speaks and how loud their shared screen sounds, on this device only.

use std::rc::Rc;

use gpui::{App, WeakEntity};
use owncord_client::types::{SessionId, SharedSound, SoundSource, UserId};
use owncord_services::{Person, person_menu};
use owncord_ui::kit::IconName;
use owncord_ui::{Key, MenuItem, Text};

use super::plate::shown_name;
use crate::CallActions;
use crate::view::call_view::CallView;

/// The loudest a person speaks and a screen sounds, in percent.
const VOICE_MAX: u16 = 200;
const STREAM_MAX: u16 = 100;

impl CallView {
    /// The volume and the mute of the voice of `user`, and with `stream` of
    /// the screen they share; none for the user themselves.
    pub(super) fn volume_entries(
        &self,
        me: &WeakEntity<Self>,
        user: UserId,
        stream: bool,
        cx: &App,
    ) -> Vec<MenuItem> {
        let grid = self.grid(cx);
        let person = grid.person(user).filter(|p| !p.me);
        let (Some((session, _)), Some(person)) = (grid.place(), person) else {
            return Vec::new();
        };
        let name = shown_name(Some(person));
        let mut items = self.voice_entries((session, user), &name, cx);
        if stream {
            items.extend(self.stream_entries(me, user, cx));
        }
        items
    }

    fn voice_entries(
        &self,
        (session, user): (SessionId, UserId),
        name: &str,
        cx: &App,
    ) -> Vec<MenuItem> {
        let voice = self.actions.peer_sound(session, user, cx);
        let silent = voice.silent();
        let (level, mute) = (Rc::clone(&self.actions), Rc::clone(&self.actions));
        let of = |key| Text::new(key).arg("name", name.to_owned());
        vec![
            MenuItem::volume(
                of(Key::TileVoiceOf),
                (voice.volume.percent(), VOICE_MAX),
                move |percent, _, cx| {
                    marked(&level, session, user, cx, |cx| {
                        level.set_peer_volume(session, user, percent, cx);
                    });
                },
            )
            .icon(IconName::Mic),
            MenuItem::new(of(Key::TileMuteForMe), move |_, cx| {
                marked(&mute, session, user, cx, |cx| {
                    mute.set_peer_muted(session, user, !silent, cx);
                });
            })
            .icon(IconName::MicOff)
            .checked(silent),
        ]
    }

    fn stream_entries(&self, me: &WeakEntity<Self>, user: UserId, cx: &App) -> [MenuItem; 2] {
        let of = SoundSource {
            user,
            sound: SharedSound::Stream,
        };
        let now = self.music.read(cx).volume(of, cx);
        let (level, mute) = (me.clone(), me.clone());
        let (label, glyph) = if now == 0 {
            (Key::TileUnmuteStream, IconName::Volume2)
        } else {
            (Key::TileMuteStream, IconName::VolumeX)
        };
        [
            MenuItem::volume(
                Text::new(Key::VolumeStream),
                (now, STREAM_MAX),
                move |percent, _, cx| {
                    let music = level.read_with(cx, |v, _| v.music.clone());
                    if let Ok(music) = music {
                        music.update(cx, |m, cx| m.set_volume(of, percent, cx));
                    }
                },
            )
            .icon(IconName::Volume2),
            MenuItem::new(Text::new(label), move |_, cx| {
                let music = mute.read_with(cx, |v, _| v.music.clone());
                if let Ok(music) = music {
                    music.update(cx, |m, cx| m.set_muted(of, now != 0, cx));
                }
            })
            .icon(glyph),
        ]
    }

    /// The menu of somebody without video: their volume between the heading
    /// and what every list has for a person.
    pub(super) fn person_entries(
        &self,
        me: &WeakEntity<Self>,
        person: Person,
        cx: &App,
    ) -> Vec<MenuItem> {
        let mut items = person_menu(person, cx);
        let mut volumes = self.volume_entries(me, person.user, false, cx);
        if volumes.is_empty() {
            return items;
        }
        let after = usize::from(!items.is_empty());
        if after < items.len() {
            volumes.push(MenuItem::separator());
        }
        items.splice(after..after, volumes);
        items
    }
}

/// Runs `change`. The channel list marks who is silent, so every window is
/// drawn again when that changed.
fn marked(
    actions: &Rc<dyn CallActions>,
    session: SessionId,
    user: UserId,
    cx: &mut App,
    change: impl FnOnce(&mut App),
) {
    let silent = |cx: &App| actions.peer_sound(session, user, cx).silent();
    let before = silent(cx);
    change(cx);
    if silent(cx) != before {
        cx.refresh_windows();
    }
}
