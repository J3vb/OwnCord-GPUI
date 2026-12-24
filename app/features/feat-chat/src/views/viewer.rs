//! The image viewer (UI-22, D-212): a message's picture over the whole app
//! window on a dark backdrop. The top bar names the author, the file, its
//! size and dimensions, and holds zoom, fit, copy, save, open original and
//! close; arrows and a thumbnail strip step through the message's pictures
//! (its picture attachments, then the image links the user let load).
//! Wheel or +/- zoom, a click zooms to 300% there and back, a drag pans, the
//! arrow keys step. Escape and a click beside the picture close it and the
//! focus goes back where it was. A right click has the picture's menu. A picture marked as a spoiler is not
//! among the others: once revealed it opens on its own.
//!
//! The picture is the message-size decode at first, then a decode for the
//! window through the same image store. A message that goes away, or the
//! end of its session, closes the viewer; an edit that drops the picture on
//! show steps to one that is left.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Bounds, ClipboardItem, Context, Div, ElementId, Entity, FocusHandle,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement as _, Pixels, Point, Render,
    RenderImage, ScrollDelta, ScrollEvent, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Subscription, WeakEntity, Window, canvas, div, img, px,
};
use owncord_client::downloads::shown_file_name;
use owncord_client::images::{ImageKey, ImageSource, ImageState};
use owncord_client::types::{Attachment, Byline, MessageKey, MessageRow, SessionId};
use owncord_client::uploads::is_spoiler_name;
use owncord_services::{Spot, avatar_picture, file_picture, member_picture};
use owncord_ui::Avatar;
use owncord_ui::AvatarPicture;
use owncord_ui::kit::{IconName, MenuItem, context_menu, icon, menu_focused};
use owncord_ui::{Button, ButtonKind, Key, OverlayHost, Text, Theme, ToastKind, UserText};
use owncord_viewmodel::embeds::{Embed, embeds as plan};
use owncord_viewmodel::files::size_text;
use owncord_viewmodel::image_view::{ZoomPan, step};
use owncord_viewmodel::{MessageWindow, ViewModels, media_layout};

use super::gif;
use super::messages::author_names;
use super::picture_menu;
use super::pictures;
use super::shell::ServerShell;
use owncord_services::downloads::{Download, Downloads, failure_text};
use owncord_services::youtube::VideoKey;
use owncord_services::{ExternalContent, Pictures};
use owncord_ui::dialog::present;

/// Whether the platform's clipboard takes images from GPUI: on Linux its
/// X11 and Wayland clipboards write text only (G-455).
pub(super) const IMAGE_CLIPBOARD: bool = !cfg!(any(target_os = "linux", target_os = "freebsd"));
/// The top bar's height.
const TOP: f32 = 64.;
/// Room at each side for the arrows, with more than one picture.
const SIDE: f32 = 72.;
/// Room at the bottom for the thumbnail strip, with more than one picture.
const BOTTOM: f32 = 88.;
/// The margin round the picture otherwise.
const EDGE: f32 = 24.;
/// The window-size decode's box is rounded up to this many physical
/// pixels, so resizing the window starts a new decode only now and then.
const QUANTUM: f32 = 512.;
/// A press that moved further than this is a drag, not a click.
const CLICK_SLOP: f32 = 4.;
/// Pixels of a touchpad's scroll that count as one wheel notch.
const PIXELS_PER_NOTCH: f32 = 40.;

/// A picture the viewer can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// A picture attachment, by its id.
    Attachment(Arc<str>),
    /// An image link from another site the user let load, by its URL.
    External(Arc<str>),
}

/// Opens the viewer on a picture of one message row.
#[derive(Clone)]
pub(crate) struct Opener {
    shell: WeakEntity<ServerShell>,
    models: Entity<ViewModels>,
    source: Entity<MessageWindow>,
    session: SessionId,
    key: MessageKey,
}

impl Opener {
    /// The opener of message `key` of `source`, in `session`.
    pub(crate) fn new(
        shell: WeakEntity<ServerShell>,
        models: Entity<ViewModels>,
        source: Entity<MessageWindow>,
        session: SessionId,
        key: MessageKey,
    ) -> Self {
        Self {
            shell,
            models,
            source,
            session,
            key,
        }
    }

    /// Names the message among all on show.
    pub(super) fn owner(&self) -> String {
        format!("{:?}-{:?}", self.source.entity_id(), self.key)
    }

    /// The video `url`, the message's embed `place`.
    pub(super) fn video(&self, place: usize, url: Arc<str>) -> VideoKey {
        VideoKey {
            session: self.session,
            list: self.source.entity_id(),
            message: self.key,
            place,
            url,
        }
    }

    /// Opens the viewer on `target`; nothing happens while one is open or
    /// when the picture is no longer in the message.
    pub(crate) fn open(&self, target: &Target, window: &mut Window, cx: &mut App) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let (host, open) = {
            let s = shell.read(cx);
            let open = s.viewer.as_ref().and_then(WeakEntity::upgrade).is_some();
            (s.overlay.clone(), open)
        };
        if open {
            return;
        }
        let Some(row) = find_row(&self.source, self.session, self.key, cx) else {
            return;
        };
        let scale = window.scale_factor();
        let list = items(&row, &self.models, self.session, scale, target, cx);
        let Some(at) = list.iter().position(|i| i.target == *target) else {
            return;
        };
        let author = (
            author_name(&shell, &row, cx),
            author_picture(&self.models, self.session, &row, cx),
        );
        let viewer = cx.new(|cx| ImageViewer::new(self, &host, author, list, at, window, cx));
        present(&host, &viewer, window, cx);
        window.focus(&viewer.read(cx).focus.clone(), cx);
        shell.update(cx, |s, _| s.viewer = Some(viewer.downgrade()));
    }

    /// The right-click menu of `target`, on a display of `scale`; empty when
    /// the picture is no longer in the message.
    pub(crate) fn menu(&self, target: &Target, scale: f32, cx: &App) -> Vec<MenuItem> {
        find_row(&self.source, self.session, self.key, cx)
            .and_then(|row| {
                items(&row, &self.models, self.session, scale, target, cx)
                    .into_iter()
                    .find(|i| i.target == *target)
            })
            .map(|item| picture_menu::items(self.session, &item))
            .unwrap_or_default()
    }

    /// Saves the file behind `target`.
    pub(super) fn save(&self, target: &Target, scale: f32, cx: &mut App) {
        let item = find_row(&self.source, self.session, self.key, cx).and_then(|row| {
            items(&row, &self.models, self.session, scale, target, cx)
                .into_iter()
                .find(|i| i.target == *target)
        });
        if let Some(item) = item {
            item.save(self.session, cx);
        }
    }
}

/// The row `key` of `source` while it holds `session`'s rows.
fn find_row(
    source: &Entity<MessageWindow>,
    session: SessionId,
    key: MessageKey,
    cx: &App,
) -> Option<Arc<MessageRow>> {
    let w = source.read(cx);
    if w.session() != Some(session) {
        return None;
    }
    w.rows()
        .iter()
        .find(|r| r.row.key == key)
        .map(|r| Arc::clone(&r.row))
}

/// The name of `row`'s author.
fn author_name(shell: &Entity<ServerShell>, row: &MessageRow, cx: &App) -> SharedString {
    author_names(row, &shell.read(cx).names.borrow()).0.into()
}

/// The picture of `row`'s author.
fn author_picture(
    models: &Entity<ViewModels>,
    session: SessionId,
    row: &MessageRow,
    cx: &App,
) -> Option<AvatarPicture> {
    let spot = Spot("viewer", 0);
    match &row.byline {
        Byline::Webhook { avatar_id } => file_picture(session, avatar_id.as_ref()?, spot),
        Byline::Imported { .. } => None,
        Byline::Member => {
            let m = models.read(cx);
            match m.members_of(session, cx)?.member(row.author) {
                Some(_) => member_picture(m, session, row.author, spot, cx),
                None => avatar_picture(session, row.author_avatar.as_ref()?, spot),
            }
        }
    }
}

/// One picture of the viewer.
#[derive(Debug, Clone)]
pub(super) struct Item {
    pub(super) target: Target,
    pub(super) attachment: Option<Attachment>,
    /// The box the message row decodes it for, in physical pixels.
    pub(super) small: (u32, u32),
    /// The row decodes it from the server's preview.
    pub(super) preview: bool,
}

impl Item {
    /// The picture decoded for its box in the message.
    pub(super) fn small_state(&self, session: SessionId, cx: &App) -> ImageState<Arc<RenderImage>> {
        match &self.target {
            Target::Attachment(id) => {
                Pictures::attachment(session, id, self.preview, self.small, cx)
            }
            Target::External(_) => self.state(session, self.small, cx),
        }
    }

    /// Whether only the server's preview shows it.
    fn converted(&self) -> bool {
        (self.attachment.as_ref()).is_some_and(media_layout::is_converted)
    }

    /// The whole picture decoded for a box of `w` x `h` physical pixels.
    pub(super) fn state(
        &self,
        session: SessionId,
        (w, h): (u32, u32),
        cx: &App,
    ) -> ImageState<Arc<RenderImage>> {
        match &self.target {
            Target::Attachment(id) => {
                Pictures::attachment(session, id, self.converted(), (w, h), cx)
            }
            Target::External(url) => Pictures::external(session, url, w, h, cx),
        }
    }

    fn source(&self) -> Option<ImageSource> {
        match &self.target {
            Target::Attachment(id) => ImageSource::attachment(id, self.converted()),
            Target::External(url) => ImageSource::external(url),
        }
    }

    /// Its window-size decode, when that is there; starts nothing.
    fn cached(&self, session: SessionId, size: (u32, u32), cx: &App) -> Option<Arc<RenderImage>> {
        Pictures::cached(session, self.source(), size, cx)
    }

    /// The key of its window-size decode, when that is there and an
    /// animation.
    fn animation(&self, session: SessionId, size: (u32, u32), cx: &App) -> Option<ImageKey> {
        Pictures::animation(session, self.source(), size, cx)
    }

    /// Tries both decodes again, the row's and the one for `large`.
    fn retry(&self, session: SessionId, large: (u32, u32), cx: &App) {
        match &self.target {
            Target::Attachment(id) => {
                Pictures::retry(session, id, self.preview, self.small, cx);
                Pictures::retry(session, id, self.converted(), large, cx);
            }
            Target::External(url) => {
                for (w, h) in [self.small, large] {
                    Pictures::retry_external(session, url, w, h, cx);
                }
            }
        }
    }

    /// What its download goes by.
    fn id(&self) -> &str {
        match &self.target {
            Target::Attachment(id) | Target::External(id) => id,
        }
    }

    /// Asks where to save the picture's own file, and saves it.
    pub(super) fn save(&self, session: SessionId, cx: &mut App) {
        match (&self.attachment, &self.target) {
            (Some(a), _) => Downloads::save(session, a, cx),
            (None, Target::External(url)) => {
                Downloads::save_external(session, url, url_name(url), cx);
            }
            (None, Target::Attachment(_)) => {}
        }
    }

    fn name(&self) -> String {
        match (&self.attachment, &self.target) {
            (Some(a), _) => shown_file_name(&a.filename),
            (None, Target::External(url)) => url_name(url).to_owned(),
            (None, Target::Attachment(id)) => id.to_string(),
        }
    }
}

/// The pictures of `row` the viewer steps through: its picture attachments,
/// then the image links the user let load, each with the box its row
/// decodes it for. Pictures marked as spoilers are left out; `opened`, when
/// it is one, is alone.
fn items(
    row: &MessageRow,
    models: &Entity<ViewModels>,
    session: SessionId,
    scale: f32,
    opened: &Target,
    cx: &App,
) -> Vec<Item> {
    let pictures: Vec<&Attachment> = row
        .attachments
        .iter()
        .filter(|a| media_layout::is_picture(a))
        .collect();
    let sizes: Vec<Option<(u32, u32)>> = pictures.iter().map(|a| a.width.zip(a.height)).collect();
    let previews = models.read(cx).picture_previews(session);
    let mut out: Vec<Item> = pictures
        .into_iter()
        .zip(super::pictures::decode_boxes(&sizes, scale))
        .map(|(a, small)| Item {
            target: Target::Attachment(Arc::from(a.id.as_str())),
            attachment: Some(a.clone()),
            small,
            preview: media_layout::takes_preview(a, previews, small),
        })
        .collect();
    let spoiler = |i: &Item| (i.attachment.as_ref()).is_some_and(|a| is_spoiler_name(&a.filename));
    if out.iter().any(|i| i.target == *opened && spoiler(i)) {
        out.retain(|i| i.target == *opened);
        return out;
    }
    out.retain(|i| !spoiler(i));
    let m = models.read(cx);
    let Some(server) = m
        .servers
        .read(cx)
        .entry(session)
        .map(|e| Arc::clone(&e.key))
    else {
        return out;
    };
    let small = super::external::decode_box(scale);
    let kinds = owncord_services::external::shown_embeds(cx);
    for embed in plan(
        &row.rich,
        &row.link_cards.cards,
        m.link_cards(session),
        kinds,
    ) {
        if let Embed::ExternalImage { url, .. } = embed
            && !ExternalContent::concealed(&server, &url, cx)
        {
            out.push(Item {
                target: Target::External(url),
                attachment: None,
                small,
                preview: false,
            });
        }
    }
    out
}

/// The file name of an image link: its last path part, else its host.
fn url_name(url: &str) -> &str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let rest = path.split_once("://").map_or(path, |(_, r)| r);
    rest.rsplit('/').find(|s| !s.is_empty()).unwrap_or(rest)
}

/// Where the viewer goes when the message's pictures change from `old` to
/// `new` while it shows `old[at]`: the same picture, else the one now in its
/// place (or the last); `None` when none is left.
fn follow(old: &[Target], at: usize, new: &[Target]) -> Option<usize> {
    let last = new.len().checked_sub(1)?;
    old.get(at)
        .and_then(|t| new.iter().position(|n| n == t))
        .or(Some(at.min(last)))
}

/// The box the window-size decode asks for: the window in physical pixels,
/// rounded up to [`QUANTUM`], within the store's largest side.
fn large_box((w, h): (f32, f32), scale: f32) -> (u32, u32) {
    let q = |v: f32| ((v * scale / QUANTUM).ceil().max(1.0) * QUANTUM).min(16_384.0) as u32;
    (q(w), q(h))
}

/// What Copy does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum CopyAction {
    /// The picture on show, as a PNG.
    Image,
    /// The image link's URL.
    Link(Arc<str>),
}

/// Copy for `target`: the image where the clipboard takes images, else the
/// link of an image from another site, as the current client's image menu
/// offers; nothing for an attachment then.
pub(super) fn copy_action(images: bool, target: &Target) -> Option<CopyAction> {
    match (images, target) {
        (true, _) => Some(CopyAction::Image),
        (false, Target::External(url)) => Some(CopyAction::Link(Arc::clone(url))),
        (false, Target::Attachment(_)) => None,
    }
}

fn as_f32(v: i32) -> f32 {
    v.max(0) as f32
}

/// A window-size decode the viewer keeps.
struct Held {
    target: Target,
    image: Arc<RenderImage>,
    /// Its key, when it is an animation.
    playable: Option<ImageKey>,
}

/// The image viewer over the shell's overlay layer.
pub(crate) struct ImageViewer {
    host: WeakEntity<OverlayHost>,
    shell: WeakEntity<ServerShell>,
    models: Entity<ViewModels>,
    source: Entity<MessageWindow>,
    session: SessionId,
    key: MessageKey,
    author: SharedString,
    picture: Option<AvatarPicture>,
    items: Vec<Item>,
    at: usize,
    /// The picture the viewer was opened on.
    opened: Target,
    view: ZoomPan,
    /// The pointer at the last step of a drag in progress.
    drag: Option<Point<Pixels>>,
    /// Where the press under way began, while it may still be a click.
    press: Option<Point<Pixels>>,
    /// The window-size decode's box at the last frame.
    large: (u32, u32),
    /// The window-size decodes of the picture on show and its neighbours.
    /// The store's budget does not fit three in a large window, so the
    /// viewer keeps them itself.
    held: Vec<Held>,
    /// The box and consent round `held` belongs to.
    held_for: ((u32, u32), u64),
    /// The step the neighbours were last loaded for.
    asked: Option<usize>,
    /// A menu was open when the button of the mouse went down.
    over_menu: bool,
    /// The stage's bounds at the last frame, for the wheel's pointer.
    stage: Rc<Cell<Bounds<Pixels>>>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl ImageViewer {
    fn new(
        opener: &Opener,
        host: &Entity<OverlayHost>,
        (author, picture): (SharedString, Option<AvatarPicture>),
        items: Vec<Item>,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subs = vec![
            cx.observe_in(&opener.source, window, |this, _, window, cx| {
                this.refresh(window, cx);
            }),
        ];
        if let Some(tick) = Pictures::tick(cx) {
            subs.push(cx.observe(&tick, |_, _, cx| cx.notify()));
        }
        if let Some(jobs) = Downloads::jobs(cx) {
            subs.push(cx.observe(&jobs, |_, _, cx| cx.notify()));
        }
        Self {
            host: host.downgrade(),
            shell: opener.shell.clone(),
            models: opener.models.clone(),
            source: opener.source.clone(),
            session: opener.session,
            key: opener.key,
            author,
            picture,
            opened: items[at].target.clone(),
            items,
            at,
            view: ZoomPan::new(),
            drag: None,
            press: None,
            large: (1, 1),
            held: Vec::new(),
            held_for: ((1, 1), 0),
            asked: None,
            over_menu: false,
            stage: Rc::default(),
            focus: cx.focus_handle(),
            _subscriptions: subs,
        }
    }

    /// Follows the message: closes when it or its session is gone, steps
    /// to a picture that is left when the one on show went.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = find_row(&self.source, self.session, self.key, cx);
        let list = row
            .as_ref()
            .map(|r| {
                let scale = window.scale_factor();
                items(r, &self.models, self.session, scale, &self.opened, cx)
            })
            .unwrap_or_default();
        let old: Vec<Target> = self.items.iter().map(|i| i.target.clone()).collect();
        let new: Vec<Target> = list.iter().map(|i| i.target.clone()).collect();
        let Some(at) = follow(&old, self.at, &new) else {
            self.close(window, cx);
            return;
        };
        if old.get(self.at) != new.get(at) {
            self.view.fit();
            self.drag = None;
        }
        if let Some(r) = row {
            if let Some(shell) = self.shell.upgrade() {
                self.author = author_name(&shell, &r, cx);
            }
            self.picture = author_picture(&self.models, self.session, &r, cx);
        }
        self.items = list;
        self.at = at;
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = cx.entity_id();
        if let Some(host) = self.host.upgrade() {
            host.update(cx, |h, cx| h.close(id, window, cx));
        }
    }

    fn go(&mut self, to: usize, cx: &mut Context<Self>) {
        if to < self.items.len() && to != self.at {
            self.at = to;
            self.view.fit();
            self.drag = None;
            cx.notify();
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(to) = step(self.at, by, self.items.len()) {
            self.go(to, cx);
        }
    }

    /// Drops what is held for another box or consent, or out of reach.
    fn let_go(&mut self, cx: &App) {
        let now = (self.large, Pictures::consent_round(cx));
        if std::mem::replace(&mut self.held_for, now) != now {
            self.held.clear();
            self.asked = None;
        }
        let len = self.items.len();
        let near = [Some(self.at), step(self.at, 1, len), step(self.at, -1, len)];
        let items = &self.items;
        self.held.retain(|h| {
            let mut near = near.iter().flatten().filter_map(|&i| items.get(i));
            near.any(|i| i.target == h.target)
        });
    }

    fn held(&self, target: &Target) -> Option<&Held> {
        self.held.iter().find(|h| h.target == *target)
    }

    /// The window-size decode of `item`, held once it is there. Without
    /// `load`, one that is not decoded is left alone.
    fn large_state(&mut self, item: &Item, load: bool, cx: &App) -> ImageState<Arc<RenderImage>> {
        if let Some(h) = self.held(&item.target) {
            return ImageState::Ready(Arc::clone(&h.image));
        }
        let state = if load {
            item.state(self.session, self.large, cx)
        } else {
            item.cached(self.session, self.large, cx)
                .map_or(ImageState::Loading, ImageState::Ready)
        };
        if let ImageState::Ready(image) = &state {
            self.held.push(Held {
                target: item.target.clone(),
                image: Arc::clone(image),
                playable: item.animation(self.session, self.large, cx),
            });
        }
        state
    }

    fn zoom(&mut self, f: impl FnOnce(&mut ZoomPan), cx: &mut Context<Self>) {
        f(&mut self.view);
        cx.notify();
    }

    /// The picture on show: the window-size decode, else the row's.
    fn shown(&self, cx: &App) -> Option<Arc<RenderImage>> {
        let item = self.items.get(self.at)?;
        if let Some(h) = self.held(&item.target) {
            return Some(Arc::clone(&h.image));
        }
        match (
            item.state(self.session, self.large, cx),
            item.small_state(self.session, cx),
        ) {
            (ImageState::Ready(i), _) | (_, ImageState::Ready(i)) => Some(i),
            _ => None,
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(self.at) else {
            return;
        };
        match copy_action(IMAGE_CLIPBOARD, &item.target) {
            Some(CopyAction::Link(url)) => {
                cx.write_to_clipboard(ClipboardItem::new_string(url.to_string()));
                picture_menu::say(ToastKind::Success, Key::PictureLinkCopied, cx);
            }
            Some(CopyAction::Image) => picture_menu::copy(self.session, item, cx),
            None => {}
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = &ev.keystroke.modifiers;
        if m.control || m.platform || m.alt || m.function {
            return;
        }
        match ev.keystroke.key.as_str() {
            "left" => self.step(-1, cx),
            "right" => self.step(1, cx),
            "+" | "=" => self.zoom(ZoomPan::zoom_in, cx),
            "-" => self.zoom(ZoomPan::zoom_out, cx),
            "0" => self.zoom(ZoomPan::fit, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// `at` from the stage's centre.
    fn off_centre(&self, at: Point<Pixels>) -> (f32, f32) {
        let d = at - self.stage.get().center();
        (f32::from(d.x), f32::from(d.y))
    }

    fn on_wheel(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let notches = match ev.delta {
            ScrollDelta::Lines(p) => p.y,
            ScrollDelta::Pixels(p) => f32::from(p.y) / PIXELS_PER_NOTCH,
        };
        if notches == 0.0 || !notches.is_finite() {
            return;
        }
        let at = self.off_centre(ev.position);
        self.zoom(|v| v.wheel(notches, at), cx);
        cx.stop_propagation();
    }

    fn on_press(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        // The click that closes a menu does nothing else.
        self.press = (!self.over_menu).then_some(ev.position);
        if self.view.can_pan() {
            self.drag = Some(ev.position);
        }
    }

    fn on_move(&mut self, ev: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(from) = self.press {
            let d = ev.position - from;
            if f32::from(d.x).hypot(f32::from(d.y)) > CLICK_SLOP {
                self.press = None;
            }
        }
        let Some(last) = self.drag else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.drag = None;
            return;
        }
        let d = ev.position - last;
        self.drag = Some(ev.position);
        self.zoom(|v| v.pan_by(f32::from(d.x), f32::from(d.y)), cx);
    }

    /// The end of a click: on the picture it zooms, beside it it closes the
    /// viewer.
    fn on_release(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.drag = None;
        if self.press.take().is_none() {
            return;
        }
        let at = self.off_centre(ev.position);
        if !self.view.covers(at) {
            self.close(window, cx);
        } else if self.shown(cx).is_some() {
            self.zoom(|v| v.click(at), cx);
        }
    }

    /// The picture's place on the stage: the picture, a loading box, or
    /// "Image unavailable" with Retry image when neither decode came.
    fn picture(
        &self,
        item: &Item,
        shown: Option<Arc<RenderImage>>,
        stage: (f32, f32),
        failed: Option<Option<Key>>,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = Theme::of(cx).colors;
        if let Some(image) = shown {
            let (w, h) = self.view.shown();
            let (x, y) = self.view.offset();
            return div()
                .debug_selector(|| "image-viewer-picture".into())
                .absolute()
                .left(px(stage.0 / 2. + x - w / 2.))
                .top(px(stage.1 / 2. + y - h / 2.))
                .w(px(w))
                .h(px(h))
                .child(img(image).size_full().object_fit(ObjectFit::Fill));
        }
        let place = div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .gap(px(8.))
            .items_center()
            .justify_center()
            .text_color(c.text_muted);
        let Some(never) = failed else {
            return place.child(icon(IconName::Image).size(px(32.)));
        };
        let (item, session, large) = (item.clone(), self.session, self.large);
        if let Some(why) = never {
            return place
                .child(icon(IconName::ImageOff).size(px(28.)))
                .child(Text::new(why).resolve())
                .child(
                    not_beside(div())
                        .debug_selector(|| "image-viewer-save".into())
                        .child(
                            Button::new(
                                "image-viewer-save",
                                ButtonKind::Secondary,
                                Text::new(Key::PictureSave),
                            )
                            .on_click(move |_, cx| item.save(session, cx)),
                        ),
                );
        }
        place
            .child(icon(IconName::ImageOff).size(px(28.)))
            .child(Text::new(Key::ImageUnavailable).resolve())
            .child(
                not_beside(div())
                    .debug_selector(|| "image-viewer-retry".into())
                    .child(
                        Button::new(
                            "image-viewer-retry",
                            ButtonKind::Secondary,
                            Text::new(Key::RetryImage),
                        )
                        .on_click(move |_, cx| {
                            item.retry(session, large, cx);
                        }),
                    ),
            )
    }
}

/// Keeps a press on `el` from being one beside the picture.
fn not_beside(el: Div) -> Div {
    el.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// An icon button of the top bar or the arrows, `id` also its selector.
fn tool(
    id: &'static str,
    name: IconName,
    label: Text,
    enabled: bool,
    me: &WeakEntity<ImageViewer>,
    f: impl Fn(&mut ImageViewer, &mut Window, &mut Context<ImageViewer>) + 'static,
) -> Div {
    let me = me.clone();
    div().debug_selector(move || id.into()).child(
        Button::icon(id, name, label)
            .disabled(!enabled)
            .on_click(move |window, cx| {
                drop(me.update(cx, |v, cx| f(v, window, cx)));
            }),
    )
}

impl Render for ImageViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let vp = window.viewport_size();
        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
        self.large = large_box((vw, vh), window.scale_factor());
        let root = div()
            .id("image-viewer")
            .debug_selector(|| "image-viewer".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_move(cx.listener(Self::on_move))
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                this.over_menu = menu_focused(window, cx);
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_press))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_release))
            .relative()
            .w(vp.width)
            .h(vp.height)
            .overflow_hidden()
            .bg(c.bg_overlay)
            .text_color(c.text_normal);
        let Some(item) = self.items.get(self.at).cloned() else {
            return root;
        };
        let many = self.items.len() > 1;
        let (side, bottom) = if many { (SIDE, BOTTOM) } else { (EDGE, EDGE) };
        let stage = ((vw - 2. * side).max(1.), (vh - TOP - bottom).max(1.));
        self.let_go(cx);
        let large = self.large_state(&item, true, cx);
        let small = match large {
            ImageState::Ready(_) => None,
            _ => Some(item.small_state(self.session, cx)),
        };
        let shown = match (&large, &small) {
            (ImageState::Ready(i), _) | (_, Some(ImageState::Ready(i))) => Some(Arc::clone(i)),
            _ => None,
        };
        let large_ready = match &large {
            ImageState::Ready(i) => Some(i.size(0)),
            _ => None,
        };
        let known = item
            .attachment
            .as_ref()
            .and_then(|a| a.width.zip(a.height))
            .filter(|&(w, h)| w > 0 && h > 0);
        // A decode that did not reach its box is the picture at its own size.
        let decoded_whole = large_ready
            .and_then(|s| {
                Some((
                    u32::try_from(s.width.0).ok()?,
                    u32::try_from(s.height.0).ok()?,
                ))
            })
            .filter(|&(w, h)| w < self.large.0 && h < self.large.1);
        let dims = known.or(decoded_whole);
        let natural = dims.map(|(w, h)| (w as f32, h as f32)).or_else(|| {
            shown.as_ref().map(|i| {
                let s = i.size(0);
                (as_f32(s.width.0), as_f32(s.height.0))
            })
        });
        if let Some(n) = natural {
            self.view.set_frame(n, stage);
        }
        // `Some` when neither came: why it never shows, or `None` in it when
        // a retry may help.
        let failed_both = match (&large, &small) {
            (ImageState::Failed(f), Some(ImageState::Failed(_))) => Some(pictures::never_shows(*f)),
            _ => None,
        };
        let full_failed = shown.is_some() && matches!(large, ImageState::Failed(_));
        let retry_helps =
            !matches!(large, ImageState::Failed(f) if pictures::never_shows(f).is_some());
        let me = cx.entity().downgrade();

        // The neighbours load ahead, once per step, when the one on show is
        // there: asked again on every draw, pictures that do not all fit
        // the store would push each other out without end.
        if many && large_ready.is_some() {
            let load = self.asked.replace(self.at) != Some(self.at);
            for by in [1, -1] {
                let next = step(self.at, by, self.items.len()).and_then(|i| self.items.get(i));
                if let Some(next) = next.cloned() {
                    let _ = self.large_state(&next, load, cx);
                }
            }
        }

        let painted = Rc::clone(&self.stage);
        let playable = self.held(&item.target).and_then(|h| h.playable.clone());
        let gif = gif::player(playable, "viewer", gif::Place::Viewer, window, cx);
        let frame = gif.as_ref().and_then(|g| g.read(cx).frame());
        let picture = self
            .picture(&item, frame.or(shown.clone()), stage, failed_both, cx)
            .children(gif.iter().flat_map(|g| gif::overlay(g, "viewer-gif", cx)));
        let stage_el = div()
            .id("image-viewer-stage")
            .absolute()
            .left(px(side))
            .top(px(TOP))
            .w(px(stage.0))
            .h(px(stage.1))
            .on_scroll(cx.listener(Self::on_wheel))
            .child(
                canvas(move |b, _, _| painted.set(b), |_, (), _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(picture);
        let on_menu = item.clone();
        let session = self.session;
        let stage_el = context_menu(stage_el, move |_| picture_menu::items(session, &on_menu));

        let mut meta = vec![item.name()];
        let attachment = item.attachment.clone();
        if let Some(a) = &attachment {
            meta.push(size_text(a.size));
        }
        if let Some((w, h)) = dims {
            meta.push(
                Text::new(Key::ViewerDimensions)
                    .arg("width", w.to_string())
                    .arg("height", h.to_string())
                    .resolve()
                    .to_string(),
            );
        }
        let download = Downloads::state(self.session, item.id(), cx);
        let saving = matches!(download, Some(Download::Running { .. }));
        let save_failed = match &download {
            Some(Download::Failed(why)) => Some(failure_text(*why)),
            _ => None,
        };
        let copy = copy_action(IMAGE_CLIPBOARD, &item.target).map(|action| {
            let label = match action {
                CopyAction::Image => Key::ViewerCopy,
                CopyAction::Link(_) => Key::ViewerCopyLink,
            };
            let enabled = action != CopyAction::Image || shown.is_some();
            tool(
                "image-viewer-copy",
                IconName::Copy,
                Text::new(label),
                enabled,
                &me,
                |v, _, cx| v.copy(cx),
            )
        });
        let on_save = item.clone();
        let save = div().debug_selector(|| "image-viewer-save".into()).child(
            Button::icon(
                "image-viewer-save",
                IconName::Download,
                Text::new(Key::ViewerSave),
            )
            .loading(saving)
            .on_click(move |_, cx| on_save.save(session, cx)),
        );
        let open = match &item.target {
            Target::External(url) => {
                let url = Arc::clone(url);
                Some(
                    div().debug_selector(|| "image-viewer-open".into()).child(
                        Button::icon(
                            "image-viewer-open",
                            IconName::ExternalLink,
                            Text::new(Key::ViewerOpen),
                        )
                        .on_click(move |_, cx| cx.open_url(&url)),
                    ),
                )
            }
            Target::Attachment(_) => None,
        };
        let author = UserText::new(self.author.to_string()).0;
        // What a narrow window has no room for is cut off before Close.
        let tools = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .child(Avatar::new(author.clone(), px(32.)).picture(self.picture.clone()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ml(t.space.s1)
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.header_primary)
                            .child(author),
                    )
                    .child(
                        div()
                            .debug_selector(|| "image-viewer-meta".into())
                            .truncate()
                            .text_size(t.text.xs)
                            .text_color(c.text_muted)
                            .child(UserText::new(meta.join(" \u{b7} ")).0),
                    ),
            )
            .when_some(save_failed, |d, why| {
                d.child(
                    div()
                        .debug_selector(|| "image-viewer-save-failed".into())
                        .min_w_0()
                        .truncate()
                        .text_size(t.text.xs)
                        .text_color(c.text_danger)
                        .child(why.resolve()),
                )
            })
            .when(full_failed, |d| {
                let (item, large) = (item.clone(), self.large);
                d.child(
                    div()
                        .debug_selector(|| "image-viewer-full-failed".into())
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(t.space.s2)
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(Text::new(Key::ViewerFullFailed).resolve()),
                        )
                        .when(retry_helps, |d| {
                            d.child(
                                div().debug_selector(|| "image-viewer-retry".into()).child(
                                    Button::new(
                                        "image-viewer-retry",
                                        ButtonKind::Secondary,
                                        Text::new(Key::RetryImage),
                                    )
                                    .small()
                                    .on_click(move |_, cx| item.retry(session, large, cx)),
                                ),
                            )
                        }),
                )
            })
            .child(tool(
                "image-viewer-zoom-out",
                IconName::ZoomOut,
                Text::new(Key::ViewerZoomOut),
                self.view.can_zoom_out(),
                &me,
                |v, _, cx| v.zoom(ZoomPan::zoom_out, cx),
            ))
            .child(
                div()
                    .debug_selector(|| "image-viewer-zoom".into())
                    .min_w(px(48.))
                    .flex()
                    .justify_center()
                    .text_size(t.text.sm)
                    .child(
                        Text::new(Key::ViewerZoom)
                            .arg("percent", self.view.percent().to_string())
                            .resolve(),
                    ),
            )
            .child(tool(
                "image-viewer-zoom-in",
                IconName::ZoomIn,
                Text::new(Key::ViewerZoomIn),
                self.view.can_zoom_in(),
                &me,
                |v, _, cx| v.zoom(ZoomPan::zoom_in, cx),
            ))
            .child(tool(
                "image-viewer-fit",
                IconName::Maximize,
                Text::new(Key::ViewerFit),
                true,
                &me,
                |v, _, cx| v.zoom(ZoomPan::fit, cx),
            ))
            .child(div().mx(t.space.s1).w(px(1.)).h(px(24.)).bg(c.border))
            .children(copy)
            .child(save)
            .children(open);
        let top = not_beside(div())
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(TOP))
            .px(t.space.s4)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .bg(c.bg_tertiary)
            .child(tools)
            .child(tool(
                "image-viewer-close",
                IconName::X,
                Text::new(Key::Close),
                true,
                &me,
                |v, window, cx| v.close(window, cx),
            ));

        let arrows = many.then(|| {
            let arrow = |id: &'static str, name, label, by: isize| {
                div()
                    .absolute()
                    .top(px(TOP))
                    .bottom(px(bottom))
                    .flex()
                    .items_center()
                    .child(
                        not_beside(div())
                            .rounded_full()
                            .bg(c.bg_tertiary)
                            .child(tool(
                                id,
                                name,
                                Text::new(label),
                                true,
                                &me,
                                move |v, _, cx| {
                                    v.step(by, cx);
                                },
                            )),
                    )
            };
            [
                arrow(
                    "image-viewer-prev",
                    IconName::ChevronLeft,
                    Key::ViewerPrevious,
                    -1,
                )
                .left(px(16.)),
                arrow(
                    "image-viewer-next",
                    IconName::ChevronRight,
                    Key::ViewerNext,
                    1,
                )
                .right(px(16.)),
            ]
        });

        let strip = many.then(|| self.strip(&me, cx));

        root.child(stage_el)
            .child(top)
            .children(arrows.into_iter().flatten())
            .children(strip)
    }
}

impl ImageViewer {
    /// The thumbnail strip and "3 of 5".
    fn strip(&self, me: &WeakEntity<Self>, cx: &mut Context<Self>) -> Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let mut thumbs = div().flex().items_center().gap(t.space.s2);
        for (i, item) in self.items.iter().enumerate() {
            let state = item.small_state(self.session, cx);
            let me = me.clone();
            let mut thumb = div()
                .id(ElementId::NamedInteger(
                    "image-viewer-thumb".into(),
                    i as u64,
                ))
                .debug_selector(move || format!("image-viewer-thumb-{i}"))
                .w(px(48.))
                .h(px(40.))
                .rounded(t.radius.sm)
                .overflow_hidden()
                .border_2()
                .border_color(if i == self.at {
                    c.accent
                } else {
                    gpui::transparent_black()
                })
                .bg(c.bg_secondary)
                .cursor_pointer()
                .on_click(move |_, _, cx| drop(me.update(cx, |v, cx| v.go(i, cx))));
            thumb = match state {
                ImageState::Ready(image) => {
                    thumb.child(img(image).size_full().object_fit(ObjectFit::Cover))
                }
                ImageState::Loading => thumb,
                ImageState::Failed(_) => thumb.flex().items_center().justify_center().child(
                    icon(IconName::ImageOff)
                        .size(px(16.))
                        .text_color(c.text_muted),
                ),
            };
            thumbs = thumbs.child(thumb);
        }
        not_beside(div())
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(BOTTOM))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s3)
                    .p(t.space.s2)
                    .rounded(t.radius.md)
                    .bg(c.bg_tertiary)
                    .child(thumbs)
                    .child(
                        div()
                            .debug_selector(|| "image-viewer-position".into())
                            .px(t.space.s2)
                            .text_size(t.text.sm)
                            .child(
                                Text::new(Key::ViewerPosition)
                                    .arg("index", (self.at + 1).to_string())
                                    .arg("total", self.items.len().to_string())
                                    .resolve(),
                            ),
                    ),
            )
    }

    /// Where the viewer is: (picture shown, pictures) (tests).
    pub(crate) fn position(&self) -> (usize, usize) {
        (self.at, self.items.len())
    }

    /// The zoom in percent (tests).
    pub(crate) fn percent(&self) -> u32 {
        self.view.percent()
    }
}

impl ServerShell {
    /// The open viewer's picture and count, `None` when it is closed
    /// (tests).
    pub fn viewer_position(&self, cx: &App) -> Option<(usize, usize)> {
        let v = self.viewer.as_ref()?.upgrade()?;
        Some(v.read(cx).position())
    }

    /// Whether the focus is in the open viewer (tests).
    pub fn viewer_focused(&self, window: &Window, cx: &App) -> Option<bool> {
        let v = self.viewer.as_ref()?.upgrade()?;
        Some(v.read(cx).focus.contains_focused(window, cx))
    }

    /// The open viewer's zoom in percent (tests).
    pub fn viewer_zoom(&self, cx: &App) -> Option<u32> {
        let v = self.viewer.as_ref()?.upgrade()?;
        Some(v.read(cx).percent())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(id: &str) -> Target {
        Target::Attachment(Arc::from(id))
    }

    #[test]
    fn an_image_links_name_is_its_last_path_part() {
        assert_eq!(url_name("https://i.example.net/a/cat.png?x=1#y"), "cat.png");
        assert_eq!(url_name("https://i.example.net/"), "i.example.net");
        assert_eq!(url_name("https://i.example.net"), "i.example.net");
    }

    #[test]
    fn a_change_keeps_the_picture_or_steps_to_one_left() {
        let old = [a("1"), a("2"), a("3")];
        assert_eq!(follow(&old, 1, &[a("2"), a("3")]), Some(0), "same picture");
        assert_eq!(follow(&old, 2, &[a("1"), a("2")]), Some(1), "the last one");
        assert_eq!(
            follow(&old, 1, &[a("1"), a("3")]),
            Some(1),
            "the one in its place"
        );
        assert_eq!(follow(&old, 0, &[]), None, "nothing left: close");
    }

    #[test]
    fn the_window_decode_box_is_rounded_up() {
        assert_eq!(large_box((1280., 720.), 1.0), (1536, 1024));
        assert_eq!(large_box((1280., 720.), 2.0), (2560, 1536));
        assert_eq!(
            large_box((1281., 720.), 1.0),
            (1536, 1024),
            "no new key per pixel"
        );
        assert_eq!(large_box((0., 0.), 1.0), (512, 512));
        assert_eq!(large_box((20_000., 9_000.), 1.0), (16_384, 9_216));
    }

    #[test]
    fn copy_falls_back_to_the_link_without_image_clipboard() {
        let url: Arc<str> = Arc::from("https://i.example.net/cat.png");
        let ext = Target::External(Arc::clone(&url));
        assert_eq!(copy_action(true, &a("1")), Some(CopyAction::Image));
        assert_eq!(copy_action(true, &ext), Some(CopyAction::Image));
        assert_eq!(copy_action(false, &ext), Some(CopyAction::Link(url)));
        assert_eq!(copy_action(false, &a("1")), None, "hidden, not dead");
    }
}
