//! People's and groups' pictures: which still an avatar draws, and playing
//! one that moves while the pointer is on its row. The rules follow OwnCord
//! `Client/src/features/profiles/avatarSource.ts`.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AsyncApp, EntityId, Global, RenderImage, Task};
use owncord_client::images::{AvatarSize, Fit, ImageFailure, ImageKey, ImageSource, ImageState};
use owncord_client::types::{SessionId, UserId};
use owncord_ui::{AvatarImages, AvatarPicture};
use owncord_viewmodel::ViewModels;

use crate::Pictures;
use crate::beat::Pace;

/// The list a picture is drawn in and the row's own id there. The one the
/// pointer is on plays, so two rows never share a spot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Spot(pub &'static str, pub i64);

/// The picture `avatar` names (a file of the server, or an `https` address)
/// for the row at `spot`; `None` for a name that is neither.
pub fn avatar_picture(session: SessionId, avatar: &str, spot: Spot) -> Option<AvatarPicture> {
    face(session, avatar, spot).map(AvatarPicture::new)
}

/// [`avatar_picture`] that plays all the time it is on screen, for a card.
pub fn moving_picture(session: SessionId, avatar: &str, spot: Spot) -> Option<AvatarPicture> {
    face(session, avatar, spot).map(|f| AvatarPicture::new(Face { always: true, ..f }))
}

/// The banner `banner` names, for an `owncord_ui::Banner`; a moving one
/// plays all the time it is on screen.
pub fn banner_picture(session: SessionId, banner: &str, spot: Spot) -> Option<AvatarPicture> {
    moving_picture(session, banner, spot)
}

/// The stored picture with the file id `id` (a webhook's).
pub fn file_picture(session: SessionId, id: &str, spot: Spot) -> Option<AvatarPicture> {
    let from = From::Server(Arc::from(id));
    Some(AvatarPicture::new(Face::new(session, from, spot)))
}

/// The picture of the member `user` of `session`.
pub fn member_picture(
    models: &ViewModels,
    session: SessionId,
    user: UserId,
    spot: Spot,
    cx: &App,
) -> Option<AvatarPicture> {
    avatar_picture(session, &models.avatar_of(session, user, cx)?, spot)
}

fn face(session: SessionId, avatar: &str, spot: Spot) -> Option<Face> {
    let from = if let Some(id) = avatar.strip_prefix("/api/v1/files/") {
        From::Server(Arc::from(id))
    } else if avatar.starts_with("https://") {
        From::Site(Arc::from(avatar))
    } else {
        return None;
    };
    Some(Face::new(session, from, spot))
}

enum From {
    /// A file of the server, by id.
    Server(Arc<str>),
    /// An address on another site: shown only where the user lets the
    /// server's content from other sites load.
    Site(Arc<str>),
}

struct Face {
    session: SessionId,
    from: From,
    spot: Spot,
    always: bool,
    /// The size it was last drawn with, in physical pixels.
    size: Cell<(u32, u32)>,
}

impl Face {
    fn new(session: SessionId, from: From, spot: Spot) -> Self {
        Self {
            session,
            from,
            spot,
            always: false,
            size: Cell::new((0, 0)),
        }
    }

    /// The still to draw, and the file that plays, when it may be loaded.
    fn keys(&self, (width, height): (u32, u32), cx: &App) -> Option<(ImageKey, ImageKey)> {
        let key = |source, times: u32| ImageKey {
            session: self.session,
            source,
            fit: Fit {
                width: width.saturating_mul(times),
                height: height.saturating_mul(times),
            },
        };
        match &self.from {
            From::Server(id) => {
                // The server's stills are square.
                let still = if width == height {
                    AvatarSize::for_side(width)
                } else {
                    AvatarSize::Original
                };
                Some((
                    key(ImageSource::avatar(id, still)?, 1),
                    key(ImageSource::avatar(id, AvatarSize::Original)?, 1),
                ))
            }
            From::Site(url) => {
                if !Pictures::external_allowed(self.session, url, cx) {
                    return None;
                }
                // It comes whole and is cut by the circle, so a wide one
                // needs more than the circle's own size.
                let key = key(ImageSource::external(url)?, 2);
                Some((key.clone(), key))
            }
        }
    }
}

impl AvatarImages for Face {
    fn image(
        &self,
        size: (u32, u32),
        active: bool,
        view: EntityId,
        cx: &mut App,
    ) -> Option<Arc<RenderImage>> {
        self.size.set(size);
        let (still, moving) = self.keys(size, cx)?;
        // One that is not drawn for a moment ends by itself.
        if active && !cx.reduce_motion() {
            if let Some(frame) = Moving::frame(self.spot, &moving, view, cx) {
                return Some(frame);
            }
            if self.always && Pictures::moves(&still, cx) {
                Moving::start(self.spot, moving.clone(), cx);
                // Notes that `view` waits for the first frame.
                let _ = Moving::frame(self.spot, &moving, view, cx);
            }
        }
        match Pictures::get(Some(still), cx) {
            ImageState::Ready(image) => Some(image),
            // It may still come: after a reconnect in the second case.
            ImageState::Loading | ImageState::Failed(ImageFailure::Unavailable) => {
                cx.default_global::<Waiting>().0.insert(view);
                None
            }
            ImageState::Failed(_) => None,
        }
    }

    fn hovered(&self, on: bool, cx: &mut App) {
        let Some((still, moving)) = self.keys(self.size.get(), cx) else {
            return;
        };
        if !on {
            if !self.always {
                Moving::stop(self.spot, &moving, cx);
            }
        } else if !cx.reduce_motion() && Pictures::moves(&still, cx) {
            Moving::start(self.spot, moving, cx);
        }
    }

    fn place(&self) -> String {
        format!("{}-{}", self.spot.0, self.spot.1)
    }
}

/// The views that drew a letter for a picture that was not there yet. Any
/// view may draw an avatar, so none has to listen for the pictures itself.
#[derive(Default)]
struct Waiting(HashSet<EntityId>);

impl Global for Waiting {}

/// A picture finished loading: draws the views that wait for one again.
pub(crate) fn redraw_waiting(cx: &mut App) {
    for view in std::mem::take(&mut cx.default_global::<Waiting>().0) {
        cx.notify(view);
    }
}

/// How often, and how many times, a frame that was not drawn is looked at
/// again before its picture counts as off screen.
const LOOK_EVERY: Duration = Duration::from_millis(50);
const LOOKS: u32 = 10;

/// The pictures that play now.
#[derive(Default)]
pub(crate) struct Moving(HashMap<(Spot, ImageKey), Motion>);

impl Global for Moving {}

struct Motion {
    /// The frame on show; the still shows until the first one is there.
    frame: Option<Arc<RenderImage>>,
    /// The views that drew the frame.
    seen: RefCell<HashSet<EntityId>>,
    _task: Task<()>,
}

impl Moving {
    /// How many pictures play in the spots of `list`.
    pub(crate) fn count(list: &str, cx: &App) -> usize {
        let all = cx.try_global::<Self>();
        all.map_or(0, |m| m.0.keys().filter(|(s, _)| s.0 == list).count())
    }

    /// The frame on show, drawn by `view`.
    pub(crate) fn frame(
        spot: Spot,
        key: &ImageKey,
        view: EntityId,
        cx: &App,
    ) -> Option<Arc<RenderImage>> {
        let motion = cx.try_global::<Self>()?.0.get(&(spot, key.clone()))?;
        motion.seen.borrow_mut().insert(view);
        motion.frame.clone()
    }

    /// Plays the picture `key` until nobody draws it any more.
    pub(crate) fn start(spot: Spot, key: ImageKey, cx: &mut App) {
        let at = (spot, key);
        if cx.default_global::<Self>().0.contains_key(&at) {
            return;
        }
        let task = cx.spawn({
            let at = at.clone();
            async move |cx| {
                play(&at, cx).await;
                cx.update(|cx| Self::stop(at.0, &at.1, cx));
            }
        });
        let motion = Motion {
            frame: None,
            seen: RefCell::default(),
            _task: task,
        };
        cx.default_global::<Self>().0.insert(at, motion);
    }

    fn stop(spot: Spot, key: &ImageKey, cx: &mut App) {
        let Some(gone) = cx.default_global::<Self>().0.remove(&(spot, key.clone())) else {
            return;
        };
        if let Some(frame) = gone.frame {
            cx.drop_image(frame, None);
        }
        for view in gone.seen.take() {
            cx.notify(view);
        }
    }

    /// Shows `frame`; `false` when the picture stopped meanwhile.
    fn show(at: &(Spot, ImageKey), frame: Arc<RenderImage>, cx: &mut App) -> bool {
        let Some(motion) = cx.default_global::<Self>().0.get_mut(at) else {
            return false;
        };
        let views = motion.seen.take();
        if let Some(old) = motion.frame.replace(frame) {
            cx.drop_image(old, None);
        }
        for view in views {
            cx.notify(view);
        }
        true
    }
}

/// Plays the picture at `at` on the common beats until nobody draws it any
/// more.
async fn play(at: &(Spot, ImageKey), cx: &mut AsyncApp) {
    let Some(mut animation) = cx.update(|cx| Pictures::play(&at.1, cx)) else {
        return;
    };
    let clock = cx.background_executor().clone();
    let mut pace = cx.update(Pace::start);
    while let Some((picture, shown)) = animation.next().await {
        let Some(stays) = pace.next(shown, clock.now()) else {
            continue;
        };
        if !cx.update(|cx| Moving::show(at, picture.image, cx)) {
            return;
        }
        clock.timer(stays).await;
        let mut looks = 0;
        while !cx.update(|cx| {
            cx.default_global::<Moving>()
                .0
                .get(at)
                .is_some_and(|m| !m.seen.borrow().is_empty())
        }) {
            if looks == LOOKS {
                return;
            }
            looks += 1;
            clock.timer(LOOK_EVERY).await;
        }
    }
}
