//! A server with two forums, and the app's side of the forum view.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use feat_forums::{ForumActions, ForumSettingsView, ForumView};
use gpui::{
    AnyView, App, AppContext as _, Bounds, Context, Entity, IntoElement, Modifiers,
    ParentElement as _, Pixels, Render, Size, Styled as _, Task, TestAppContext, VisualTestContext,
    Window, div,
};
use owncord_client::SettingsStore;
use owncord_client::forums::{ForumSettings, ForumSettingsError};
use owncord_client::types::{
    AttemptId, ChannelId, ChannelKind, ChannelRow, ConnectionState, DeltaGroup, DeltaKind,
    ForumBoard, ForumTag, NewPost, PostOutcome, Rev, SessionId, TagId, ThreadPage, ThreadQuery,
    ThreadRow, UserId,
};
use owncord_client::uploads::PostFiles;
use owncord_ui::OverlayHost;
use owncord_viewmodel::{ViewModels, fixtures};
use serde_json::{Value, json};
use tokio::sync::mpsc;

pub use fixtures::GENERAL;

/// The forum with posts.
pub const IDEAS: i64 = 2;
/// The empty one.
pub const HELP: i64 = 3;

pub fn session() -> SessionId {
    SessionId::new(3).unwrap()
}

fn ch(n: i64) -> ChannelId {
    ChannelId::new(n).unwrap()
}

pub fn connected() -> ConnectionState {
    ConnectionState::Connected {
        attempt: AttemptId(2),
        restart_at: None,
    }
}

/// A post whose last message came at 09:`minute`.
pub fn post(id: i64, title: &str, minute: u32, tags: &[i64]) -> Value {
    json!({
        "id": id, "parent_id": IDEAS, "name": title, "starter_message_id": null,
        "owner_id": id % 5 + 1, "archived": false, "locked": false,
        "auto_archive_minutes": 1440, "message_count": 3,
        "created_at": format!("2026-12-2{}T08:00:00Z", id % 3),
        "last_message_at": format!("2026-12-23T09:{minute:02}:00Z"),
        "post": { "tag_ids": tags, "first_message": {
            "id": id * 10, "author_id": id % 5 + 1, "has_attachments": false,
            "preview": "Who is in? Bring your own **chair**.", "deleted": false
        } }
    })
}

/// Three open posts and an archived one.
pub fn posts() -> Vec<Value> {
    let mut old = post(60, "Older", 1, &[1]);
    old["archived"] = true.into();
    vec![
        post(70, "LAN party in March", 50, &[1, 2]),
        post(71, "Second voice server", 40, &[3]),
        post(72, "Screenshot rules", 30, &[]),
        old,
    ]
}

/// The forum's channel with the tags `tags`.
pub fn ideas(tags: &[i64]) -> ForumBoard {
    let names = ["Games", "Event", "Server", "Rules", "Film"];
    let tag = |n: &i64| ForumTag {
        id: TagId::new(*n).unwrap(),
        name: names[usize::try_from(*n - 1).unwrap()].into(),
        emoji: Some("\u{1f3ae}".into()),
    };
    ForumBoard {
        tags: tags.iter().map(tag).collect(),
        require_tag: false,
        auto_archive_minutes: 1440,
    }
}

fn channels(board: &ForumBoard, may_post: bool, may_attach: bool) -> DeltaKind {
    let forum = |c: &Arc<ChannelRow>| {
        let mut c = (**c).clone();
        if c.id == ch(IDEAS) || c.id == ch(HELP) {
            c.kind = ChannelKind::Forum;
            c.forum = Some(Arc::new(board.clone()));
            c.can_send = Some(may_post);
            c.can_attach = Some(may_attach);
        }
        if c.id == ch(IDEAS) {
            c.topic = Some("One idea per post".into());
        }
        Arc::new(c)
    };
    DeltaKind::ChannelTreeChanged {
        channels: fixtures::channels().iter().map(forum).collect(),
    }
}

struct Fake {
    store: Arc<SettingsStore>,
    asked: Rc<RefCell<Vec<ThreadQuery>>>,
    answers: Rc<RefCell<VecDeque<Option<Vec<Value>>>>>,
    delay: Rc<Cell<Duration>>,
    more: Rc<Cell<usize>>,
    posts: Rc<Posts>,
}

/// What New Post did.
#[derive(Default)]
struct Posts {
    offline: Rc<Cell<bool>>,
    files: RefCell<Option<PostFiles>>,
    sent: RefCell<Vec<(NewPost, mpsc::Sender<PostOutcome>)>>,
    again: RefCell<Vec<bool>>,
    ended: RefCell<Vec<(bool, usize)>>,
    settings: RefCell<Vec<ForumSettings>>,
    refusal: Cell<Option<ForumSettingsError>>,
}

impl ForumActions for Fake {
    fn store(&self) -> Arc<SettingsStore> {
        Arc::clone(&self.store)
    }

    fn load_posts(
        &self,
        session: SessionId,
        _: ChannelId,
        query: ThreadQuery,
        cx: &mut App,
    ) -> Task<Option<ThreadPage>> {
        fixtures::here(session);
        let archived = query.archived;
        self.asked.borrow_mut().push(query);
        // Without an answer of its own: the sample's, whole.
        let all = || {
            Some(
                posts()
                    .into_iter()
                    .filter(|p| p["archived"] == archived)
                    .collect(),
            )
        };
        let page = self.answers.borrow_mut().pop_front().unwrap_or_else(all);
        let more = self.more.get();
        self.more.set(more.saturating_sub(1));
        let page = page.map(|p| {
            serde_json::from_value(json!({
                "threads": p, "has_more": more > 0,
                "next_before": if more > 0 { "c" } else { "" }
            }))
            .unwrap()
        });
        let delay = self.delay.get();
        if delay.is_zero() {
            return Task::ready(page);
        }
        let wait = cx.background_executor().timer(delay);
        cx.background_executor().spawn(async move {
            wait.await;
            page
        })
    }

    fn create_post(
        &self,
        session: SessionId,
        post: NewPost,
    ) -> Option<mpsc::Receiver<PostOutcome>> {
        fixtures::here(session);
        if self.posts.offline.get() {
            return None;
        }
        let (answer, rx) = mpsc::channel(4);
        self.posts.sent.borrow_mut().push((post, answer));
        Some(rx)
    }

    fn post_files(&self, session: SessionId, _: ChannelId, again: bool) -> PostFiles {
        fixtures::here(session);
        self.posts.again.borrow_mut().push(again);
        let files = self.posts.files.borrow().clone();
        files.unwrap_or(PostFiles::Ready(Vec::new()))
    }

    fn end_post(&self, session: SessionId, _: ChannelId, keep: bool, skipped: &[String]) {
        fixtures::here(session);
        self.posts.ended.borrow_mut().push((keep, skipped.len()));
    }

    fn save_settings(
        &self,
        session: SessionId,
        _: ChannelId,
        settings: ForumSettings,
        _: &mut App,
    ) -> Task<Result<(), ForumSettingsError>> {
        fixtures::here(session);
        self.posts.settings.borrow_mut().push(settings);
        Task::ready(self.posts.refusal.take().map_or(Ok(()), Err))
    }
}

/// As the server shell: the content, with the dialogs over it.
struct Host(AnyView, Entity<OverlayHost>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .relative()
            .child(self.0.clone())
            .child(self.1.clone())
    }
}

pub struct Forum {
    pub models: Entity<ViewModels>,
    pub store: Arc<SettingsStore>,
    pub answers: Rc<RefCell<VecDeque<Option<Vec<Value>>>>>,
    pub delay: Rc<Cell<Duration>>,
    /// So many pages say that another one follows.
    pub more: Rc<Cell<usize>>,
    pub vcx: VisualTestContext,
    /// Nothing can be sent.
    pub offline: Rc<Cell<bool>>,
    view: Entity<ForumView>,
    host: Entity<Host>,
    actions: Rc<dyn ForumActions>,
    posts: Rc<Posts>,
    board: ForumBoard,
    may_post: bool,
    may_attach: bool,
    asked: Rc<RefCell<Vec<ThreadQuery>>>,
    rev: u64,
}

fn open_window(
    cx: &mut TestAppContext,
    size: Size<Pixels>,
    models: &Entity<ViewModels>,
    actions: &Rc<dyn ForumActions>,
) -> (Entity<Host>, Entity<ForumView>, VisualTestContext) {
    let build = cx.update(|cx| feat_forums::init(models, Rc::clone(actions), cx));
    let (host, _, vcx) = owncord_ui::testing::open_window(cx, size, move |w, cx| {
        let overlay = cx.new(OverlayHost::new);
        let view = build(&overlay, w, cx);
        cx.new(|_| Host(view, overlay))
    });
    let view = vcx.read_entity(&host, |h, _| h.0.clone().downcast::<ForumView>().unwrap());
    (host, view, vcx)
}

impl Forum {
    /// The view, with the ideas forum on screen.
    pub fn open(cx: &mut TestAppContext, window: Size<Pixels>) -> Self {
        let mut f = Self::closed(cx, window);
        f.show();
        f
    }

    /// The view while a text channel is on screen.
    pub fn closed(cx: &mut TestAppContext, window: Size<Pixels>) -> Self {
        owncord_ui::testing::init(cx);
        let models = cx.update(|cx| {
            let m = fixtures::models(cx);
            fixtures::load(&m, session(), 5, cx);
            m
        });
        let store = Arc::new(SettingsStore::new());
        let (asked, answers) = (Rc::default(), Rc::default());
        let delay = Rc::new(Cell::new(Duration::ZERO));
        let more = Rc::new(Cell::new(0));
        let did = Rc::new(Posts::default());
        let fake = Fake {
            store: Arc::clone(&store),
            asked: Rc::clone(&asked),
            answers: Rc::clone(&answers),
            delay: Rc::clone(&delay),
            more: Rc::clone(&more),
            posts: Rc::clone(&did),
        };
        let fake: Rc<dyn ForumActions> = Rc::new(fake);
        let (host, view, vcx) = open_window(cx, window, &models, &fake);
        let mut f = Self {
            offline: Rc::clone(&did.offline),
            view,
            host,
            actions: fake,
            posts: did,
            board: ideas(&[1, 2, 3, 4, 5]),
            may_post: true,
            may_attach: true,
            models,
            store,
            answers,
            delay,
            more,
            vcx,
            asked,
            rev: 1,
        };
        f.set_forum(f.board.clone());
        f.set_posts(&posts());
        f
    }

    /// The window goes to the tray and opens again, with the same models.
    pub fn through_the_tray(&mut self, meanwhile: impl FnOnce(&mut Self)) {
        let size = self.vcx.update(|w, _| w.viewport_size());
        let (models, actions) = (self.models.clone(), Rc::clone(&self.actions));
        let (host, view, vcx) = open_window(&mut self.vcx.cx, size, &models, &actions);
        (self.host, self.view) = (host, view);
        let mut old = std::mem::replace(&mut self.vcx, vcx);
        old.update(|w, _| w.remove_window());
        self.settle();
        meanwhile(self);
        self.settle();
    }

    pub fn show(&mut self) {
        self.go(IDEAS);
    }

    pub fn go(&mut self, channel: i64) {
        let models = self.models.clone();
        self.vcx.update(|_, cx| {
            let navigator = models.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                n.open_channel(session(), ch(channel));
                cx.notify();
            });
        });
        self.settle();
    }

    /// Signs in to a second server and shows it.
    pub fn show_other_server(&mut self) {
        let other = SessionId::new(4).unwrap();
        let models = self.models.clone();
        self.vcx.update(|_, cx| {
            let m = models.read(cx);
            let (servers, navigator) = (m.servers.clone(), m.navigator.clone());
            servers.update(cx, |s, _| s.signed_in("other.example", "Other", other));
            navigator.update(cx, |n, cx| {
                n.open_server(other);
                cx.notify();
            });
        });
        self.settle();
    }

    /// The forum's session ends for good.
    pub fn end_session(&mut self) {
        self.apply(DeltaKind::SessionEnded);
    }

    /// Times the view looked the members' names up.
    pub fn names_made(&mut self) -> u32 {
        self.vcx.read_entity(&self.view, |v, _| v.names_made())
    }

    pub fn apply(&mut self, kind: DeltaKind) {
        self.rev += 1;
        let group = DeltaGroup::new(session(), Rev(self.rev), vec![kind]);
        let models = self.models.clone();
        self.vcx.update(|_, cx| {
            models.update(cx, |m, cx| m.apply_group(group, cx));
        });
        self.settle();
    }

    pub fn set_forum(&mut self, board: ForumBoard) {
        self.apply(channels(&board, self.may_post, self.may_attach));
        self.board = board;
    }

    pub fn may_post(&mut self, may_post: bool) {
        self.may_post = may_post;
        self.set_forum(self.board.clone());
    }

    pub fn may_attach(&mut self, may_attach: bool) {
        self.may_attach = may_attach;
        self.set_forum(self.board.clone());
    }

    /// Shows the settings of the ideas forum in place of its posts.
    pub fn open_settings(&mut self) -> Entity<ForumSettingsView> {
        let (models, actions) = (self.models.clone(), Rc::clone(&self.actions));
        let host = self.host.clone();
        let view = self.vcx.update(|window, cx| {
            let at = (session(), ch(IDEAS));
            let view = ForumSettingsView::open(&models, actions, at, window, cx).unwrap();
            host.update(cx, |h, cx| {
                h.0 = view.clone().into();
                cx.notify();
            });
            view
        });
        self.settle();
        view
    }

    /// The settings sent since the last look.
    pub fn saved(&mut self) -> Vec<ForumSettings> {
        self.posts.settings.take()
    }

    /// The next save is refused.
    pub fn refuse(&mut self, why: ForumSettingsError) {
        self.posts.refusal.set(Some(why));
    }

    /// What the files of the post are said to be.
    pub fn files(&mut self, files: PostFiles) {
        self.posts.files.replace(Some(files));
    }

    pub fn sent(&self) -> Vec<NewPost> {
        self.posts
            .sent
            .borrow()
            .iter()
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// Answers request `n`.
    pub fn answer_to(&mut self, n: usize, outcome: PostOutcome) {
        self.posts.sent.borrow()[n].1.try_send(outcome).unwrap();
        self.settle();
    }

    /// Answers the last request.
    pub fn answer(&mut self, outcome: PostOutcome) {
        let last = self.posts.sent.borrow().len() - 1;
        self.answer_to(last, outcome);
    }

    /// Whether each look at the files was for a post without an answer.
    pub fn asked_again(&mut self) -> Vec<bool> {
        self.posts.again.take()
    }

    /// The drafts ended: whether their files stay, and how many go anyway.
    pub fn ended(&mut self) -> Vec<(bool, usize)> {
        self.posts.ended.take()
    }

    /// Why the post did not go; empty without a reason.
    pub fn error(&mut self) -> String {
        self.settle();
        self.vcx.read_entity(&self.view, |v, cx| {
            let dialog = v.new_post().expect("the window is open");
            let text = dialog.read(cx).error().map(|t| t.resolve().to_string());
            text.unwrap_or_default()
        })
    }

    /// Presses the scrim in the window's corner.
    pub fn click_beside(&mut self) {
        let corner = gpui::point(gpui::px(5.), gpui::px(5.));
        self.vcx.simulate_click(corner, Modifiers::none());
        self.settle();
    }

    /// The threads the session knows.
    pub fn set_posts(&mut self, posts: &[Value]) {
        let threads = (posts.iter())
            .map(|p| serde_json::from_value(p.clone()).unwrap())
            .map(|t| Arc::new(ThreadRow::from_wire(&t, None)))
            .collect();
        self.apply(DeltaKind::ThreadsChanged { threads });
    }

    /// Blocks these people, and nobody else.
    pub fn block(&mut self, users: &[i64]) {
        let users = users.iter().map(|u| UserId::new(*u).unwrap()).collect();
        let models = self.models.clone();
        self.vcx
            .update(|_, cx| fixtures::set_blocks(&models, session(), users, cx));
        self.settle();
    }

    pub fn connection(&mut self, state: &ConnectionState) {
        let models = self.models.clone();
        self.vcx.update(|_, cx| {
            let servers = models.read(cx).servers.clone();
            servers.update(cx, |s, cx| {
                s.set_state(session(), state);
                cx.notify();
            });
        });
        self.settle();
    }

    /// Draws until nothing changes.
    pub fn settle(&mut self) {
        for _ in 0..3 {
            self.vcx.run_until_parked();
            self.vcx.update(|w, _| w.refresh());
        }
        self.vcx.run_until_parked();
    }

    /// The reads since the last look.
    pub fn take_asked(&mut self) -> Vec<ThreadQuery> {
        self.asked.take()
    }

    fn find(&mut self, name: &str) -> Option<Bounds<Pixels>> {
        self.vcx.debug_bounds(name.to_owned().leak())
    }

    pub fn seen(&mut self, name: &str) -> bool {
        self.find(name).is_some()
    }

    pub fn bounds(&mut self, name: &str) -> Bounds<Pixels> {
        self.find(name).unwrap_or_else(|| panic!("{name} shows"))
    }

    pub fn click(&mut self, name: &str) {
        let at = self.bounds(name).center();
        self.vcx.simulate_click(at, Modifiers::none());
        self.settle();
    }

    /// Presses `keys` one after the other. A click by key comes when the
    /// key goes up.
    pub fn press(&mut self, keys: &'static str) {
        for key in keys.split(' ') {
            self.vcx.simulate_keystrokes(key);
            let keystroke = gpui::Keystroke::parse(key).unwrap();
            self.vcx.simulate_event(gpui::KeyUpEvent { keystroke });
            self.settle();
        }
    }

    /// Picks the second entry of the order's menu.
    pub fn pick_newest(&mut self) {
        self.click("forum-sort");
        self.vcx.simulate_keystrokes("down down enter");
        self.settle();
    }

    pub fn open_post(&mut self) -> Option<i64> {
        self.vcx.read_entity(&self.models, |m, cx| {
            m.navigator.read(cx).thread_panel().map(ChannelId::get)
        })
    }

    pub fn close_post(&mut self) {
        let models = self.models.clone();
        self.vcx.update(|_, cx| {
            let navigator = models.read(cx).navigator.clone();
            navigator.update(cx, |n, cx| {
                n.close_thread();
                cx.notify();
            });
        });
        self.settle();
    }
}
