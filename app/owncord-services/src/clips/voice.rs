//! Voice messages (UI-102): they also play at 1.5x and 2x, and keep their
//! speed and their place while another clip plays.

use std::sync::Arc;

use gpui::{App, AsyncApp, WeakEntity};
use owncord_client::clips::{AudioOut, Sound, Speed, at_speed};
use owncord_client::types::SessionId;

use super::{ClipKey, ClipPlayer, ClipView, Clips, Current, Now, Played, place};

/// A voice message as its card shows it.
#[derive(Clone)]
pub struct VoiceView {
    /// Loaded or not.
    pub state: ClipView,
    /// How far along it is, 0 to 1.
    pub at: f32,
    /// How fast it plays.
    pub speed: Speed,
}

/// What is kept of a voice message the user touched.
#[derive(Clone, Copy, Default)]
pub(super) struct Mark {
    pub(super) at: f32,
    speed: Speed,
}

/// Makes the sound of `clip` at the speed its mark asks for, again when that
/// changes meanwhile, and puts it in place. Nothing once a newer click owns
/// the player.
pub(super) async fn tune(
    player: WeakEntity<ClipPlayer>,
    clip: Sound,
    generation: u64,
    out: Arc<dyn AudioOut>,
    cx: &mut AsyncApp,
) {
    let mut sound = clip.clone();
    let mut made = Speed::Normal;
    loop {
        let wanted = player.update(cx, |p, cx| {
            let marks = &p.marks;
            let current = p.current.as_mut().filter(|c| c.generation == generation)?;
            let wanted = marks.get(&current.key).map_or(Speed::Normal, |m| m.speed);
            match &mut current.now {
                // Back at the speed it plays at: it plays on.
                Now::Active {
                    what: Played::Clip { speed, tuning, .. },
                    ..
                } if *speed == wanted => *tuning = false,
                _ if wanted == made => {
                    let head = Arc::new(sound.playhead());
                    let what = Played::Clip {
                        clip: clip.clone(),
                        sound: sound.clone(),
                        speed: made,
                        tuning: false,
                    };
                    p.put(what, head, out.as_ref(), cx);
                }
                _ => return Some(wanted),
            }
            None
        });
        let Ok(Some(speed)) = wanted else {
            return;
        };
        let from = clip.clone();
        let work = cx
            .background_executor()
            .spawn(async move { at_speed(&from, speed) });
        sound = work.await.unwrap_or_else(|| clip.clone());
        made = speed;
    }
}

impl Clips {
    /// Voice message `id` of `session` as its card shows it.
    pub fn voice(session: SessionId, id: &str, cx: &App) -> VoiceView {
        let key: ClipKey = (session, Arc::from(id));
        let Some(clips) = cx.try_global::<Self>() else {
            return VoiceView {
                state: ClipView::Idle,
                at: 0.,
                speed: Speed::Normal,
            };
        };
        let player = clips.player.read(cx);
        let mark = player.marks.get(&key).copied().unwrap_or_default();
        let state = player.view(&key);
        VoiceView {
            at: match &state {
                ClipView::Active { head, .. } => place(head),
                _ => mark.at,
            },
            state,
            speed: mark.speed,
        }
    }

    /// Moves voice message `id` of `session` to `fraction` (0 to 1), loaded
    /// or not: it plays on from there.
    pub fn seek_voice(session: SessionId, id: &str, fraction: f32, cx: &mut App) {
        let Some(player) = Self::player(cx) else {
            return;
        };
        let at = fraction.clamp(0., 1.);
        player.update(cx, |p, cx| {
            p.marks.entry((session, Arc::from(id))).or_default().at = at;
            cx.notify();
        });
        Self::seek(session, id, at, cx);
    }

    /// The next speed for voice message `id` of `session`, also while it
    /// plays.
    pub fn next_speed(session: SessionId, id: &str, cx: &mut App) {
        let Some(c) = cx.try_global::<Self>().cloned() else {
            return;
        };
        let key: ClipKey = (session, Arc::from(id));
        let playing = c.player.update(cx, |p, cx| {
            cx.notify();
            let mark = p.marks.entry(key.clone()).or_default();
            mark.speed = mark.speed.next();
            match &mut p.current {
                Some(Current {
                    key: k,
                    generation,
                    now:
                        Now::Active {
                            what: Played::Clip { clip, tuning, .. },
                            ..
                        },
                    ..
                }) if *k == key && !*tuning => {
                    *tuning = true;
                    Some((clip.clone(), *generation))
                }
                // A load, or a change under way, looks at the mark when it
                // is done.
                _ => None,
            }
        });
        if let Some((clip, generation)) = playing {
            let player = c.player.downgrade();
            cx.spawn(async move |cx| tune(player, clip, generation, c.out, cx).await)
                .detach();
        }
    }
}
