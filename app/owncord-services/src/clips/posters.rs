//! What videos in messages show before they play: their first picture and
//! their length. Both come from the first part of the file, asked for when
//! the card is drawn, a few at a time.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Global, RenderImage, Task};
use owncord_bridge::spawn_tokio;
use owncord_client::types::SessionId;
use owncord_client::videos::{PartFetch, Poster, VideoError, load_poster};

use super::ClipKey;

/// The size the pictures are made for, in pixels: the largest card on a
/// screen with two pixels a point.
pub(super) const FIT: (u32, u32) = (800, 600);

/// How many are loaded at once.
const AT_ONCE: usize = 2;

/// How many wait at most. Of more, the card is drawn again before they load.
const MOST_WAITING: usize = 16;

/// How many are kept.
const MOST_KEPT: usize = 24;

/// Of how many the size is known once they were loaded.
const MOST_SIZES: usize = 500;

/// How long after one did not arrive it is asked for again.
const AGAIN: Duration = Duration::from_secs(30);

/// A video before it plays.
#[derive(Debug, Clone)]
pub enum PosterView {
    /// Its first picture is on the way.
    Loading,
    /// It plays here.
    Ready(Arc<Still>),
    /// The file did not arrive.
    Failed,
    /// This client cannot play it.
    Unplayable,
}

/// What shows of a video before it plays.
#[derive(Debug)]
pub struct Still {
    /// The first picture.
    pub image: Arc<RenderImage>,
    /// How long it plays, when the file says so.
    pub length: Option<Duration>,
}

enum Look {
    Waiting,
    Loading(#[expect(dead_code, reason = "held for its drop")] Task<()>),
    Ready(Arc<Still>),
    Failed(std::time::Instant),
    Unplayable,
}

/// The posters of the videos drawn lately.
pub struct Posters {
    fetch: Arc<dyn PartFetch>,
    looks: HashMap<ClipKey, (Look, u64)>,
    /// The sizes of those that were loaded: their cards keep their height
    /// once the picture is let go of.
    sizes: HashMap<ClipKey, (u32, u32)>,
    /// Those that wait for their turn, the one drawn last at the end.
    waiting: Vec<ClipKey>,
    /// Counts what is asked, to know which was not for the longest time.
    asked: u64,
    /// What `asked` was when the cards were last told to draw, and the time
    /// before that: one asked for since then is on screen.
    told: (u64, u64),
}

struct ThePosters(Entity<Posters>);

impl Global for ThePosters {}

/// Lets videos play in their messages; without it they open in the system's
/// player.
pub fn init_videos(fetch: Arc<dyn PartFetch>, cx: &mut App) {
    let posters = cx.new(|_| Posters {
        fetch,
        looks: HashMap::new(),
        sizes: HashMap::new(),
        waiting: Vec::new(),
        asked: 0,
        told: (0, 0),
    });
    cx.set_global(ThePosters(posters));
}

impl Posters {
    /// The posters to observe, if videos play here.
    pub fn entity(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<ThePosters>().map(|p| p.0.clone())
    }

    pub(super) fn fetcher(cx: &App) -> Option<Arc<dyn PartFetch>> {
        Self::entity(cx).map(|p| Arc::clone(&p.read(cx).fetch))
    }

    /// Video `id` of `session` before it plays; its card is drawn now.
    pub fn view(session: SessionId, id: &str, cx: &mut App) -> PosterView {
        let Some(posters) = Self::entity(cx) else {
            return PosterView::Unplayable;
        };
        let key = (session, Arc::from(id));
        posters.update(cx, |p, cx| p.ask(key, cx))
    }

    /// The size of the pictures of video `id` of `session`, once it is known.
    pub fn size(session: SessionId, id: &str, cx: &App) -> Option<(u32, u32)> {
        let posters = Self::entity(cx)?;
        let sizes = &posters.read(cx).sizes;
        sizes.get(&(session, Arc::from(id))).copied()
    }

    fn ask(&mut self, key: ClipKey, cx: &mut Context<Self>) -> PosterView {
        self.asked += 1;
        let now = cx.background_executor().now();
        if let Some((look, asked)) = self.looks.get_mut(&key) {
            *asked = self.asked;
            match look {
                Look::Waiting | Look::Loading(_) => return PosterView::Loading,
                Look::Ready(still) => return PosterView::Ready(Arc::clone(still)),
                Look::Unplayable => return PosterView::Unplayable,
                Look::Failed(at) if now.duration_since(*at) < AGAIN => return PosterView::Failed,
                Look::Failed(_) => {}
            }
        }
        self.looks.insert(key.clone(), (Look::Waiting, self.asked));
        self.waiting.push(key);
        if self.waiting.len() > MOST_WAITING {
            let first = self.waiting.remove(0);
            self.looks.remove(&first);
        }
        self.load_next(cx);
        PosterView::Loading
    }

    fn load_next(&mut self, cx: &mut Context<Self>) {
        let loading = |looks: &HashMap<ClipKey, (Look, u64)>| {
            let looks = looks.values();
            looks.filter(|(l, _)| matches!(l, Look::Loading(_))).count()
        };
        while loading(&self.looks) < AT_ONCE
            && let Some(key) = self.waiting.pop()
        {
            let fetch = Arc::clone(&self.fetch);
            let work = spawn_tokio(cx, load_poster(fetch, key.0, key.1.to_string(), FIT));
            let of = key.clone();
            let task = cx.spawn(async move |this, cx| {
                let loaded = work.await.unwrap_or(Err(VideoError::Stopped));
                this.update(cx, |p, cx| p.loaded(&of, loaded, cx)).ok();
            });
            if let Some((look, _)) = self.looks.get_mut(&key) {
                *look = Look::Loading(task);
            }
        }
    }

    fn loaded(
        &mut self,
        key: &ClipKey,
        loaded: Result<Poster, VideoError>,
        cx: &mut Context<Self>,
    ) {
        if let Ok(poster) = &loaded {
            if self.sizes.len() >= MOST_SIZES {
                self.sizes.clear();
            }
            self.sizes.insert(key.clone(), poster.size);
        }
        let look = match loaded {
            Ok(poster) => match poster.picture.into_frame() {
                Some(frame) => Look::Ready(Arc::new(Still {
                    image: Arc::new(RenderImage::new(vec![frame])),
                    length: poster.length,
                })),
                None => Look::Unplayable,
            },
            Err(VideoError::Fetch | VideoError::Stopped) => {
                Look::Failed(cx.background_executor().now())
            }
            Err(VideoError::Unsupported | VideoError::Corrupt) => Look::Unplayable,
        };
        if let Some((old, _)) = self.looks.get_mut(key) {
            *old = look;
        }
        if self.asked > self.told.0 {
            self.told = (self.asked, self.told.0);
        }
        self.trim(cx);
        self.load_next(cx);
        cx.notify();
    }

    /// Lets go of the pictures that were not drawn for the longest time, and
    /// of none on screen: its card would ask for it again at once.
    fn trim(&mut self, cx: &mut Context<Self>) {
        let ready = |(key, (look, asked)): (&ClipKey, &(Look, u64))| {
            matches!(look, Look::Ready(_)).then(|| (*asked, key.clone()))
        };
        let mut kept: Vec<_> = self.looks.iter().filter_map(ready).collect();
        kept.sort_unstable();
        let over = kept.len().saturating_sub(MOST_KEPT);
        for (asked, key) in kept.into_iter().take(over) {
            if asked <= self.told.1 {
                self.forget(&key, cx);
            }
        }
    }

    fn forget(&mut self, key: &ClipKey, cx: &mut App) {
        if let Some((Look::Ready(still), _)) = self.looks.remove(key) {
            cx.drop_image(Arc::clone(&still.image), None);
        }
    }

    /// The video `key` turned out to be one this client cannot play.
    pub(super) fn cannot_play(key: &ClipKey, cx: &mut App) {
        if let Some(posters) = Self::entity(cx) {
            posters.update(cx, |p, cx| {
                p.forget(key, cx);
                p.looks.insert(key.clone(), (Look::Unplayable, p.asked));
                cx.notify();
            });
        }
    }

    pub(super) fn end_session(session: SessionId, cx: &mut App) {
        if let Some(posters) = Self::entity(cx) {
            posters.update(cx, |p, cx| {
                p.waiting.retain(|k| k.0 != session);
                p.sizes.retain(|k, _| k.0 != session);
                let of = |k: &&ClipKey| k.0 == session;
                let gone: Vec<_> = p.looks.keys().filter(of).cloned().collect();
                for key in gone {
                    p.forget(&key, cx);
                }
                p.load_next(cx);
            });
        }
    }
}
