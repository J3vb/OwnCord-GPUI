//! Audio clips in messages (UI-19, D-156): one clip plays at a time. A
//! click on play fetches and decodes the file on the tokio runtime, then
//! plays it on the default output; playing another clip stops the first
//! and cancels a load still running. The card redraws its time and seek
//! bar while the clip plays. A clip paused or ended for [`IDLE_CLOSE`]
//! closes its output (play opens it again), and a session that ends stops
//! its clip and forgets it.
//!
//! A clip ends with the last list that shows its conversation, and with its
//! message: nothing would be left to stop it with ([`Clips::follow_rows`]).

mod voice;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Global, Subscription, Task};
use owncord_bridge::Tokio;
use owncord_client::clips::{
    self, AudioOut, AudioStream, ClipFetch, LoadJob, Playhead, Sound, Speed,
};
use owncord_client::types::{Attachment, ChannelId, MessageId, SessionId};
use owncord_ui::MessageList;

pub use voice::VoiceView;
use voice::{Mark, tune};

/// How often a playing clip's card redraws.
const TICK: Duration = Duration::from_millis(250);

/// How long a paused or ended clip keeps its output open.
pub const IDLE_CLOSE: Duration = Duration::from_secs(5);

type ClipKey = (SessionId, Arc<str>);

/// The message a clip is played in, and the conversation of the list that
/// shows it.
pub type ClipPlace = (ChannelId, MessageId);

/// A clip as its card shows it.
#[derive(Clone)]
pub enum ClipView {
    /// Not loaded.
    Idle,
    /// Fetching and decoding.
    Loading,
    /// The last try failed (fetch, format or device).
    Failed,
    /// Loaded: playing or paused.
    Active {
        /// Position, play state and mute.
        head: Arc<Playhead>,
        /// The clip's length.
        length: Duration,
    },
}

enum Now {
    /// Dropping the job cancels the load.
    Loading { _job: LoadJob },
    Active {
        clip: Sound,
        /// The clip at its speed: what the output plays.
        sound: Sound,
        speed: Speed,
        /// The clip is being made for another speed.
        tuning: bool,
        head: Arc<Playhead>,
        /// The open output; `None` once closed after [`IDLE_CLOSE`].
        stream: Option<Box<dyn AudioStream>>,
    },
}

struct Current {
    key: ClipKey,
    /// `None` when it plays outside a list of messages.
    place: Option<ClipPlace>,
    generation: u64,
    now: Now,
}

/// The clip that plays and the clips that failed.
#[derive(Default)]
pub struct ClipPlayer {
    current: Option<Current>,
    failed: HashSet<ClipKey>,
    marks: HashMap<ClipKey, Mark>,
    /// The conversations on screen, and how many lists show each.
    shown: HashMap<(SessionId, ChannelId), usize>,
    generation: u64,
    muted: bool,
    /// How loud they play while they are not muted, above 0 to 1.
    volume: f32,
    ticker: Option<Task<()>>,
}

impl ClipPlayer {
    fn view(&self, key: &ClipKey) -> ClipView {
        match &self.current {
            Some(c) if c.key == *key => match &c.now {
                Now::Loading { .. } => ClipView::Loading,
                Now::Active { head, clip, .. } => ClipView::Active {
                    head: Arc::clone(head),
                    length: clip.duration(),
                },
            },
            _ if self.failed.contains(key) => ClipView::Failed,
            _ => ClipView::Idle,
        }
    }

    /// Whether a clip's output is open (for tests and diagnostics).
    pub fn output_open(&self) -> bool {
        matches!(
            &self.current,
            Some(Current {
                now: Now::Active {
                    stream: Some(_),
                    ..
                },
                ..
            })
        )
    }

    /// Stops the current clip: silenced first, then its output closes or
    /// its load is cancelled as it drops.
    fn stop(&mut self) {
        if let Some(Current {
            key,
            now: Now::Active { head, .. },
            ..
        }) = &self.current
        {
            head.pause();
            if let Some(mark) = self.marks.get_mut(key) {
                mark.at = place(head);
            }
        }
        self.current = None;
        self.ticker = None;
    }

    fn is_current(&self, generation: u64) -> bool {
        (self.current.as_ref()).is_some_and(|c| c.generation == generation)
    }

    /// A list that showed `channel` is gone: the last one stops its clip.
    fn leave(&mut self, at: (SessionId, ChannelId), cx: &mut Context<Self>) {
        let left = self.shown.get(&at).map_or(0, |n| n.saturating_sub(1));
        if left > 0 {
            self.shown.insert(at, left);
            return;
        }
        self.shown.remove(&at);
        if self.current.as_ref().and_then(Current::shown_at) == Some(at) {
            self.stop();
            cx.notify();
        }
    }

    /// The current clip is now `clip`, played as `sound` at `speed`: from its
    /// mark when it just loaded, else from where it was.
    fn put(
        &mut self,
        clip: Sound,
        (sound, speed): (Sound, Speed),
        out: &dyn AudioOut,
        cx: &mut Context<Self>,
    ) {
        let head = Arc::new(sound.playhead());
        if let Some(current) = &self.current {
            self.sound(&current.key, &head);
        }
        let Some(current) = &mut self.current else {
            return;
        };
        let (at, play) = match &current.now {
            Now::Active { head, .. } => (place(head), head.is_playing()),
            Now::Loading { .. } => (self.marks.get(&current.key).map_or(0., |m| m.at), true),
        };
        if at > 0. {
            head.seek_to(at);
        }
        current.now = Now::Active {
            clip,
            sound,
            speed,
            tuning: false,
            head,
            stream: None,
        };
        if play {
            self.open(out, cx);
        }
        cx.notify();
    }

    /// Opens the output for the active clip and plays it.
    fn open(&mut self, out: &dyn AudioOut, cx: &mut Context<Self>) {
        let Some(Current {
            now:
                Now::Active {
                    sound,
                    head,
                    stream,
                    ..
                },
            ..
        }) = &mut self.current
        else {
            return;
        };
        head.play();
        if stream.is_none() {
            *stream = Some(out.start(sound.fill(Arc::clone(head))));
        }
        self.tick(cx);
    }

    /// Redraws while the clip plays; marks it failed when its device fails,
    /// and closes its output once it has been still for [`IDLE_CLOSE`].
    fn tick(&mut self, cx: &mut Context<Self>) {
        let timer = cx.background_executor().clone();
        self.ticker = Some(cx.spawn(async move |this, cx| {
            let mut still = Duration::ZERO;
            loop {
                timer.timer(TICK).await;
                let go_on = this.update(cx, |p, cx| {
                    let Some(Current {
                        now: Now::Active { head, stream, .. },
                        ..
                    }) = &mut p.current
                    else {
                        return false;
                    };
                    if stream.as_ref().is_some_and(|s| s.failed()) {
                        p.output_failed(cx);
                        return false;
                    }
                    if head.is_playing() {
                        still = Duration::ZERO;
                        cx.notify();
                        return true;
                    }
                    // Paused or ended: one redraw shows it, then nothing
                    // until the output closes.
                    if still.is_zero() {
                        cx.notify();
                    }
                    still += TICK;
                    if still < IDLE_CLOSE {
                        return true;
                    }
                    *stream = None;
                    cx.notify();
                    false
                });
                if !matches!(go_on, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// The device of the playing clip failed. Not [`Self::stop`]: that would
    /// drop the ticker, which calls this.
    fn output_failed(&mut self, cx: &mut Context<Self>) {
        let Some(Current {
            key,
            now: Now::Active { head, .. },
            ..
        }) = self.current.take()
        else {
            return;
        };
        head.pause();
        if let Some(mark) = self.marks.get_mut(&key) {
            mark.at = place(&head);
        }
        self.failed.insert(key);
        cx.notify();
    }

    /// Plays `head` as loud as the user set clips. A voice message plays at
    /// full volume: its card has no control to turn the sound back on.
    fn sound(&self, key: &ClipKey, head: &Playhead) {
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

    fn end_session(&mut self, session: SessionId) {
        if self.current.as_ref().is_some_and(|c| c.key.0 == session) {
            self.stop();
        }
        self.failed.retain(|k| k.0 != session);
        self.marks.retain(|k, _| k.0 != session);
    }
}

impl Current {
    fn shown_at(&self) -> Option<(SessionId, ChannelId)> {
        self.place.map(|(channel, _)| (self.key.0, channel))
    }
}

/// How far along `head` is; at the end the next play starts over.
fn place(head: &Playhead) -> f32 {
    let at = head.fraction();
    if at >= 1. && !head.is_playing() {
        0.
    } else {
        at
    }
}

/// The app's clip player.
#[derive(Clone)]
pub struct Clips {
    fetch: Arc<dyn ClipFetch>,
    out: Arc<dyn AudioOut>,
    player: Entity<ClipPlayer>,
}

impl Global for Clips {}

/// Starts the clip player; without it (or a tokio runtime) the play buttons
/// do nothing.
pub fn init_clips(fetch: Arc<dyn ClipFetch>, out: Arc<dyn AudioOut>, cx: &mut App) {
    let player = cx.new(|_| ClipPlayer {
        volume: 1.,
        ..ClipPlayer::default()
    });
    cx.set_global(Clips { fetch, out, player });
}

impl Clips {
    /// The player to observe, if clips play.
    pub fn player(cx: &App) -> Option<Entity<ClipPlayer>> {
        cx.try_global::<Self>().map(|c| c.player.clone())
    }

    /// Attachment `id` of `session` as its card shows it.
    pub fn state(session: SessionId, id: &str, cx: &App) -> ClipView {
        cx.try_global::<Self>().map_or(ClipView::Idle, |c| {
            c.player.read(cx).view(&(session, Arc::from(id)))
        })
    }

    /// Whether new and playing clips are muted.
    pub fn muted(cx: &App) -> bool {
        cx.try_global::<Self>()
            .is_some_and(|c| c.player.read(cx).muted)
    }

    /// What to call when a session ends: its clip stops and its failures
    /// are forgotten. Runs later on the UI thread, so it may be called
    /// while the app is borrowed.
    pub fn session_ender(cx: &App) -> impl Fn(SessionId) + use<> {
        let app = cx.to_async();
        move |session| {
            app.spawn(async move |cx| {
                cx.update(|cx| {
                    if let Some(player) = Self::player(cx) {
                        player.update(cx, |p, cx| {
                            p.end_session(session);
                            cx.notify();
                        });
                    }
                });
            })
            .detach();
        }
    }

    /// Redraws `list`, which shows `channel` of `session`, as its clips play.
    /// A clip of the conversation stops when the last list that shows it
    /// lets go of these, or when its message is deleted.
    pub fn follow_rows<T: 'static>(
        list: &Entity<MessageList>,
        (session, channel): (SessionId, ChannelId),
        cx: &mut Context<T>,
    ) -> Vec<Subscription> {
        let Some(player) = Self::player(cx) else {
            return Vec::new();
        };
        let at = (session, channel);
        player.update(cx, |p, _| *p.shown.entry(at).or_default() += 1);
        let window = list.read(cx).window().clone();
        let redraw = list.downgrade();
        let (rows, app, weak) = (player.clone(), cx.to_async(), player.downgrade());
        vec![
            cx.observe(&player, move |_, _, cx| {
                drop(redraw.update(cx, |_, cx| cx.notify()));
            }),
            cx.observe(&window, move |_, window, cx| {
                let current = rows.read(cx).current.as_ref();
                let gone = current.is_some_and(|c| {
                    c.shown_at() == Some(at)
                        && c.place.is_some_and(|(_, m)| window.read(cx).was_deleted(m))
                });
                if gone {
                    rows.update(cx, |p, cx| {
                        p.stop();
                        cx.notify();
                    });
                }
            }),
            // Later: a list for the same conversation may take its place now.
            Subscription::new(move || {
                app.spawn(async move |cx| weak.update(cx, |p, cx| p.leave(at, cx)))
                    .detach();
            }),
        ]
    }

    /// Play or pause: loads and plays `attachment` of the message at `place`
    /// (stopping any other clip), pauses it while it plays, plays it on while
    /// paused. Nothing while it loads.
    pub fn toggle(
        session: SessionId,
        attachment: &Attachment,
        place: Option<ClipPlace>,
        cx: &mut App,
    ) {
        let Some(c) = cx.try_global::<Self>().cloned() else {
            return;
        };
        let key: ClipKey = (session, Arc::from(attachment.id.as_str()));
        match c.player.read(cx).view(&key) {
            ClipView::Loading => {}
            ClipView::Active { head, .. } if head.is_playing() => {
                head.pause();
                c.player.update(cx, |_, cx| cx.notify());
            }
            ClipView::Active { .. } => {
                c.player.update(cx, |p, cx| {
                    p.open(c.out.as_ref(), cx);
                    cx.notify();
                });
            }
            ClipView::Idle | ClipView::Failed => {
                Self::load(&c, key, attachment, place, cx);
            }
        }
    }

    fn load(
        c: &Self,
        key: ClipKey,
        attachment: &Attachment,
        place: Option<ClipPlace>,
        cx: &mut App,
    ) {
        let Some(runtime) = cx.try_global::<Tokio>().and_then(|t| t.0.handle()) else {
            return;
        };
        let (job, task) = clips::start_load(
            &runtime,
            Arc::clone(&c.fetch),
            key.0,
            attachment.id.clone(),
            clips::extension(&attachment.filename),
        );
        let voice = clips::voice_clip(attachment).is_some();
        let generation = c.player.update(cx, |p, cx| {
            p.stop();
            if voice {
                p.marks.entry(key.clone()).or_default();
            }
            p.failed.remove(&key);
            p.generation = p.generation.wrapping_add(1);
            p.current = Some(Current {
                key: key.clone(),
                place,
                generation: p.generation,
                now: Now::Loading { _job: job },
            });
            cx.notify();
            p.generation
        });
        let out = Arc::clone(&c.out);
        let player = c.player.downgrade();
        cx.spawn(async move |cx| {
            if let Some(clip) = task.await.ok().and_then(Result::ok) {
                return tune(player, clip, generation, out, cx).await;
            }
            drop(player.update(cx, |p, cx| {
                // A newer click owns the player now.
                if p.is_current(generation) {
                    p.current = None;
                    p.failed.insert(key);
                    cx.notify();
                }
            }));
        })
        .detach();
    }

    /// Jumps the active clip `id` of `session` to `fraction` (0 to 1).
    pub fn seek(session: SessionId, id: &str, fraction: f32, cx: &mut App) {
        if let ClipView::Active { head, .. } = Self::state(session, id, cx) {
            head.seek_to(fraction);
            if let Some(player) = Self::player(cx) {
                player.update(cx, |_, cx| cx.notify());
            }
        }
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
