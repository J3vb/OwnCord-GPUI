//! How loud clips play: one mute and one volume for all of them, until the
//! app quits.

use gpui::{App, Context};
use owncord_client::clips::Playhead;

use super::{ClipKey, ClipPlayer, Clips, Current, Now};

impl ClipPlayer {
    /// Plays `head` as loud as the user set clips. A voice message plays at
    /// full volume: its card has no control to turn the sound back on.
    pub(super) fn sound(&self, key: &ClipKey, head: &Playhead) {
        if !self.marks.contains_key(key) {
            head.set_muted(self.muted);
            head.set_volume(self.volume);
        }
    }

    /// The user changed how loud clips play.
    fn sound_changed(&self, cx: &mut Context<Self>) {
        if let Some(Current {
            key,
            now: Now::Active { head, .. },
            ..
        }) = &self.current
        {
            self.sound(key, head);
        }
        cx.notify();
    }
}

impl Clips {
    /// Whether new and playing clips are muted.
    pub fn muted(cx: &App) -> bool {
        cx.try_global::<Self>()
            .is_some_and(|c| c.player.read(cx).muted)
    }

    /// Turns clip sound off or on, for the playing clip and the next ones.
    pub fn toggle_mute(cx: &mut App) {
        let Some(player) = Self::player(cx) else {
            return;
        };
        player.update(cx, |p, cx| {
            p.muted = !p.muted;
            p.sound_changed(cx);
        });
    }

    /// How loud clips play, 0 to 1; 0 while they are muted.
    pub fn volume(cx: &App) -> f32 {
        cx.try_global::<Self>().map_or(1., |c| {
            let p = c.player.read(cx);
            if p.muted { 0. } else { p.volume }
        })
    }

    /// Plays clips at `volume`, 0 to 1, the playing one and the next ones,
    /// until the app quits. Zero mutes, and the sound comes back as loud as
    /// it was; anything else ends a mute.
    pub fn set_volume(volume: f32, cx: &mut App) {
        let Some(player) = Self::player(cx) else {
            return;
        };
        player.update(cx, |p, cx| {
            p.muted = volume <= 0.;
            if !p.muted {
                p.volume = volume.min(1.);
            }
            p.sound_changed(cx);
        });
    }
}
