//! Watching keys by looking at the keyboard's state (Windows, X11).
//!
//! One thread, asleep until it is asked something while nothing is watched and
//! waking every [`TICK`] otherwise. What a reading means is decided by
//! [`Edges`], which knows no OS.

use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::{oneshot, watch};

use super::{
    ALT, Backend, CTRL, Held, KeyCode, KeyEvent, KeysStatus, SHIFT, SUPER, Sink, Watched, say_held,
};

/// How often the keyboard is looked at.
const TICK: Duration = Duration::from_millis(20);

/// Reads the state of keys.
pub(super) trait Keyboard {
    /// Which of `keys` are down now; `None` when the keyboard can no
    /// longer be read.
    fn down(&mut self, keys: &[KeyCode]) -> Option<Vec<KeyCode>>;
}

struct Capture {
    reply: oneshot::Sender<KeyCode>,
    /// Keys that have been down since the capture began: they count once
    /// pressed again. `None` until the first reading.
    held: Option<Vec<KeyCode>>,
}

/// Turns readings into events.
#[derive(Default)]
struct Edges {
    watched: Watched,
    capture: Option<Capture>,
    talking: bool,
    mute: bool,
    deafen: bool,
    /// The keys changed since the last reading: a shortcut that is down
    /// already was not pressed for them.
    fresh: bool,
}

const MODIFIERS: [KeyCode; 4] = [KeyCode(CTRL), KeyCode(SHIFT), KeyCode(ALT), KeyCode(SUPER)];

impl Edges {
    fn watch(&mut self, keys: Watched) {
        self.fresh |= keys != self.watched;
        self.watched = keys;
        // A shortcut that is not watched is not read again either.
        self.mute &= keys.mute.is_some();
        self.deafen &= keys.deafen.is_some();
    }

    fn held(&self) -> Held {
        Held {
            push_to_talk: self.talking,
            mute: self.mute,
            deafen: self.deafen,
        }
    }

    fn idle(&self) -> bool {
        self.watched == Watched::default() && self.capture.is_none() && !self.talking
    }

    /// The keys the next reading has to cover.
    fn keys(&self) -> Vec<KeyCode> {
        let w = self.watched;
        let mut keys: Vec<KeyCode> = [w.push_to_talk, w.mute, w.deafen]
            .into_iter()
            .flatten()
            .collect();
        if w.mute.is_some() || w.deafen.is_some() {
            keys.extend(MODIFIERS);
        }
        if self.capture.is_some() {
            keys.extend(KeyCode::all_push_to_talk());
        }
        keys.sort_unstable();
        keys.dedup();
        keys
    }

    fn talk(&mut self, down: bool, out: &mut Vec<KeyEvent>) {
        if std::mem::replace(&mut self.talking, down) != down {
            out.push(KeyEvent::PushToTalk(down));
        }
    }

    fn read(&mut self, down: &[KeyCode]) -> Vec<KeyEvent> {
        let mut out = Vec::new();
        let is = |k: Option<KeyCode>| k.is_some_and(|k| down.contains(&k));
        self.capture(down);
        // While a key is being picked, a press is that and nothing else.
        let picking = self.capture.is_some();
        self.talk(is(self.watched.push_to_talk) && !picking, &mut out);
        // Exactly Ctrl+Shift: with Alt or Super too it is another app's.
        let [ctrl, shift, alt, sup] = MODIFIERS.map(|m| down.contains(&m));
        let combo = ctrl && shift && !alt && !sup;
        let fresh = std::mem::take(&mut self.fresh);
        let mute = combo && is(self.watched.mute);
        if mute && !std::mem::replace(&mut self.mute, mute) && !fresh {
            out.push(KeyEvent::Mute);
        }
        let deafen = combo && is(self.watched.deafen);
        if deafen && !std::mem::replace(&mut self.deafen, deafen) && !fresh {
            out.push(KeyEvent::Deafen);
        }
        (self.mute, self.deafen) = (mute, deafen);
        out
    }

    fn capture(&mut self, down: &[KeyCode]) {
        let Some(c) = self.capture.as_mut() else {
            return;
        };
        if c.reply.is_closed() {
            self.capture = None;
            return;
        }
        let pickable = |k: &&KeyCode| KeyCode::push_to_talk(k.vk()).is_some();
        let Some(held) = c.held.as_mut() else {
            c.held = Some(down.iter().filter(pickable).copied().collect());
            return;
        };
        held.retain(|k| down.contains(k));
        let fresh = down
            .iter()
            .filter(pickable)
            .find(|k| !held.contains(k))
            .copied();
        if let Some(key) = fresh
            && let Some(c) = self.capture.take()
        {
            let _ = c.reply.send(key);
        }
    }

    /// The keyboard cannot be read any more: a key that is down goes up.
    fn lost(&mut self) -> Vec<KeyEvent> {
        let mut out = Vec::new();
        self.capture = None;
        self.talk(false, &mut out);
        (self.mute, self.deafen) = (false, false);
        out
    }
}

/// What the thread was asked since it last looked; the newest ask counts.
#[derive(Default)]
struct Asked {
    watch: Option<Watched>,
    capture: Option<oneshot::Sender<KeyCode>>,
}

/// The polling thread; it ends when this is dropped.
pub(super) struct Poller {
    asked: Arc<Mutex<Asked>>,
    /// Holds one wake-up: a full queue means that the thread has yet to
    /// look at `asked`.
    wake: SyncSender<()>,
}

fn lock(asked: &Mutex<Asked>) -> MutexGuard<'_, Asked> {
    asked.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Poller {
    /// Starts the thread, which opens the keyboard with `open` and says in
    /// `status` whether it could. `None` when no thread could be started.
    pub(super) fn start<K: Keyboard>(
        open: impl FnOnce() -> Option<K> + Send + 'static,
        sink: Sink,
        status: watch::Sender<KeysStatus>,
        held: watch::Sender<Held>,
    ) -> Option<Self> {
        let (wake, rx) = sync_channel(1);
        let asked = Arc::new(Mutex::new(Asked::default()));
        let asks = Arc::clone(&asked);
        std::thread::Builder::new()
            .name("global-keys".into())
            .spawn(move || {
                let _gone = OnPanic {
                    sink: Arc::clone(&sink),
                    status: status.clone(),
                    held: held.clone(),
                };
                let Some(mut keyboard) = open() else {
                    tracing::info!("global keys: the keyboard cannot be read here");
                    return;
                };
                let set = |backend| {
                    status.send_replace(KeysStatus {
                        backend,
                        ..KeysStatus::default()
                    });
                };
                set(Backend::Polling);
                if !run(&mut keyboard, &asks, &rx, &sink, &held) {
                    tracing::warn!("global keys: the keyboard can no longer be read");
                    set(Backend::None);
                }
            })
            .ok()?;
        Some(Self { asked, wake })
    }

    pub(super) fn watch(&self, keys: Watched) {
        lock(&self.asked).watch = Some(keys);
        let _ = self.wake.try_send(());
    }

    pub(super) fn capture(&self) -> oneshot::Receiver<KeyCode> {
        let (reply, rx) = oneshot::channel();
        lock(&self.asked).capture = Some(reply);
        let _ = self.wake.try_send(());
        rx
    }
}

/// Says that the keys are gone when the thread panics: a microphone that
/// waits for a release, or for a press, would wait for good.
struct OnPanic {
    sink: Sink,
    status: watch::Sender<KeysStatus>,
    held: watch::Sender<Held>,
}

impl Drop for OnPanic {
    fn drop(&mut self) {
        if std::thread::panicking() {
            (self.sink)(KeyEvent::PushToTalk(false));
            say_held(&self.held, Held::default());
            self.status.send_replace(KeysStatus::default());
        }
    }
}

/// Runs until the [`Poller`] is dropped (`true`) or the keyboard is lost
/// (`false`).
fn run(
    keyboard: &mut impl Keyboard,
    asked: &Mutex<Asked>,
    wake: &Receiver<()>,
    sink: &Sink,
    held: &watch::Sender<Held>,
) -> bool {
    let mut edges = Edges::default();
    loop {
        let woken = if edges.idle() {
            wake.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            wake.recv_timeout(TICK)
        };
        match woken {
            Ok(()) => {
                let Asked { watch, capture } = std::mem::take(&mut *lock(asked));
                if let Some(keys) = watch {
                    edges.watch(keys);
                    say_held(held, edges.held());
                }
                if let Some(reply) = capture {
                    edges.capture = Some(Capture { reply, held: None });
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => {
                edges.lost().into_iter().for_each(|e| sink(e));
                return true;
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        let Some(down) = keyboard.down(&edges.keys()) else {
            edges.lost().into_iter().for_each(|e| sink(e));
            say_held(held, edges.held());
            return false;
        };
        edges.read(&down).into_iter().for_each(|e| sink(e));
        say_held(held, edges.held());
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use super::*;

    const F9: KeyCode = KeyCode(0x78);
    const M: KeyCode = KeyCode(b'M');
    const D: KeyCode = KeyCode(b'D');
    const C: KeyCode = KeyCode(CTRL);
    const S: KeyCode = KeyCode(SHIFT);

    fn edges(ptt: Option<KeyCode>) -> Edges {
        Edges {
            watched: Watched {
                push_to_talk: ptt,
                mute: Some(M),
                deafen: Some(D),
            },
            ..Edges::default()
        }
    }

    #[test]
    fn a_held_key_is_one_press_and_one_release() {
        let mut e = edges(Some(F9));
        assert_eq!(e.read(&[F9]), [KeyEvent::PushToTalk(true)]);
        assert_eq!(e.read(&[F9]), []);
        assert_eq!(e.read(&[]), [KeyEvent::PushToTalk(false)]);
    }

    /// Edge case: push-to-talk is switched off, or gets another key, while
    /// its key is down. The key goes up, and the thread stays awake until
    /// it has said so.
    #[test]
    fn a_key_no_longer_watched_goes_up() {
        let mut e = Edges {
            watched: Watched {
                push_to_talk: Some(F9),
                ..Watched::default()
            },
            ..Edges::default()
        };
        e.read(&[F9]);
        e.watched = Watched::default();
        assert!(!e.idle());
        assert_eq!(e.read(&[]), [KeyEvent::PushToTalk(false)]);
        assert!(e.idle());
    }

    #[test]
    fn a_shortcut_fires_once_and_only_with_exactly_ctrl_and_shift() {
        let mut e = edges(None);
        assert_eq!(e.read(&[C, M]), []);
        assert_eq!(e.read(&[C, S, KeyCode(ALT), M]), []);
        assert_eq!(e.read(&[C, S, M]), [KeyEvent::Mute]);
        assert_eq!(e.read(&[C, S, M]), [], "held");
        assert_eq!(e.read(&[C, S]), []);
        assert_eq!(e.read(&[C, S, D]), [KeyEvent::Deafen]);
    }

    /// Edge case: the shortcut muted in our own window and is still down
    /// when a call starts and the keys are watched.
    #[test]
    fn a_shortcut_already_down_when_watching_starts_is_not_a_press() {
        let mut e = Edges::default();
        let keys = Watched {
            mute: Some(M),
            ..Watched::default()
        };
        e.watch(keys);
        assert_eq!(e.read(&[C, S, M]), []);
        e.watch(keys);
        assert_eq!(e.read(&[C, S]), []);
        assert_eq!(e.read(&[C, S, M]), [KeyEvent::Mute], "pressed again");
    }

    #[test]
    fn capture_takes_a_fresh_press_of_a_key_that_can_be_picked() {
        let mut e = edges(Some(F9));
        let (reply, mut rx) = oneshot::channel();
        e.capture = Some(Capture { reply, held: None });
        assert!(e.read(&[F9]).is_empty(), "no talking while picking");
        assert!(e.read(&[F9, M]).is_empty(), "held since the start");
        assert!(rx.try_recv().is_err());
        e.read(&[]);
        e.read(&[F9]);
        assert_eq!(rx.try_recv(), Ok(F9));
        assert!(e.capture.is_none());

        let (reply, rx) = oneshot::channel();
        e.capture = Some(Capture { reply, held: None });
        drop(rx);
        e.read(&[]);
        assert!(e.capture.is_none(), "given up");
    }

    struct Fake(Arc<Mutex<Option<Vec<KeyCode>>>>);

    impl Keyboard for Fake {
        fn down(&mut self, keys: &[KeyCode]) -> Option<Vec<KeyCode>> {
            let held = self.0.lock().unwrap().clone()?;
            Some(held.into_iter().filter(|k| keys.contains(k)).collect())
        }
    }

    /// Edge case: the display goes away while the key is down.
    #[tokio::test]
    async fn a_lost_keyboard_releases_the_key_and_says_so() {
        async fn soon<T>(f: impl Future<Output = T>) -> T {
            tokio::time::timeout(Duration::from_secs(10), f)
                .await
                .expect("in time")
        }
        let held = Arc::new(Mutex::new(Some(Vec::new())));
        let (seen_tx, mut seen) = tokio::sync::mpsc::channel(4);
        let (status_tx, mut status) = watch::channel(KeysStatus::default());
        let (light_tx, mut light) = watch::channel(Held::default());
        let h = Arc::clone(&held);
        let poller = Poller::start(
            move || Some(Fake(h)),
            Arc::new(move |e| seen_tx.try_send(e).unwrap()),
            status_tx,
            light_tx,
        )
        .unwrap();
        poller.watch(Watched {
            push_to_talk: Some(F9),
            ..Watched::default()
        });
        soon(status.wait_for(KeysStatus::push_to_talk_works))
            .await
            .unwrap();
        *held.lock().unwrap() = Some(vec![F9]);
        assert_eq!(soon(seen.recv()).await, Some(KeyEvent::PushToTalk(true)));
        soon(light.wait_for(|l| l.push_to_talk)).await.unwrap();
        *held.lock().unwrap() = None;
        assert_eq!(soon(seen.recv()).await, Some(KeyEvent::PushToTalk(false)));
        soon(status.wait_for(|s| s.backend == Backend::None))
            .await
            .unwrap();
        assert_eq!(*light.borrow(), Held::default());
    }

    /// Edge case: the thread panics while the key is down.
    #[tokio::test]
    async fn a_panic_releases_the_key_and_says_so() {
        struct Breaks(u8);
        impl Keyboard for Breaks {
            fn down(&mut self, keys: &[KeyCode]) -> Option<Vec<KeyCode>> {
                self.0 += 1;
                assert!(self.0 < 3, "a broken keyboard");
                Some(keys.to_vec())
            }
        }
        let (seen_tx, mut seen) = tokio::sync::mpsc::channel(4);
        let (status_tx, mut status) = watch::channel(KeysStatus::default());
        let poller = Poller::start(
            || Some(Breaks(0)),
            Arc::new(move |e| seen_tx.try_send(e).unwrap()),
            status_tx,
            watch::channel(Held::default()).0,
        )
        .unwrap();
        poller.watch(Watched {
            push_to_talk: Some(F9),
            ..Watched::default()
        });
        for down in [true, false] {
            let event = tokio::time::timeout(Duration::from_secs(10), seen.recv());
            assert_eq!(event.await.unwrap(), Some(KeyEvent::PushToTalk(down)));
        }
        let gone = status.wait_for(|s| s.backend == Backend::None);
        tokio::time::timeout(Duration::from_secs(10), gone)
            .await
            .unwrap()
            .unwrap();
    }

    /// The light shows a shortcut that is down, also one that was down
    /// before its key was picked and so does nothing.
    #[test]
    fn the_light_shows_what_is_down() {
        let mut e = edges(None);
        e.watch(Watched {
            mute: Some(M),
            ..Watched::default()
        });
        assert!(e.read(&[C, S, M]).is_empty(), "down before it was picked");
        assert!(e.held().mute);
        e.watch(Watched::default());
        assert_eq!(e.held(), Held::default());
    }
}
