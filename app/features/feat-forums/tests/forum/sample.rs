//! A server with two forums, and the app's side of the forum view.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use feat_forums::ForumActions;
use gpui::{
    AnyView, App, AppContext as _, Bounds, Context, Entity, IntoElement, Modifiers,
    ParentElement as _, Pixels, Render, Size, Styled as _, Task, TestAppContext, VisualTestContext,
    Window, div,
};
use owncord_client::SettingsStore;
use owncord_client::types::{
    AttemptId, ChannelId, ChannelKind, ChannelRow, ConnectionState, DeltaGroup, DeltaKind,
    ForumBoard, ForumTag, Rev, SessionId, TagId, ThreadPage, ThreadQuery, ThreadRow,
};
use owncord_ui::OverlayHost;
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};
use serde_json::{Value, json};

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

fn channels(board: &ForumBoard) -> DeltaKind {
    let forum = |c: &Arc<ChannelRow>| {
        let mut c = (**c).clone();
        if c.id == ch(IDEAS) || c.id == ch(HELP) {
            c.kind = ChannelKind::Forum;
            c.forum = Some(Arc::new(board.clone()));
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
}

impl ForumActions for Fake {
    fn store(&self) -> Arc<SettingsStore> {
        Arc::clone(&self.store)
    }

    fn load_posts(
        &self,
        _: SessionId,
        _: ChannelId,
        query: ThreadQuery,
        cx: &mut App,
    ) -> Task<Option<ThreadPage>> {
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
        let page = page.map(|p| {
            serde_json::from_value(json!({
                "threads": p, "has_more": false, "next_before": ""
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
    pub vcx: VisualTestContext,
    board: ForumBoard,
    asked: Rc<RefCell<Vec<ThreadQuery>>>,
    rev: u64,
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
            let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
            fixtures::load(&m, session(), 5, cx);
            m
        });
        let store = Arc::new(SettingsStore::new());
        let (asked, answers) = (Rc::default(), Rc::default());
        let delay = Rc::new(Cell::new(Duration::ZERO));
        let fake = Fake {
            store: Arc::clone(&store),
            asked: Rc::clone(&asked),
            answers: Rc::clone(&answers),
            delay: Rc::clone(&delay),
        };
        let build = cx.update(|cx| feat_forums::init(&models, Rc::new(fake), cx));
        let (_, _, vcx) = owncord_ui::testing::open_window(cx, window, move |w, cx| {
            let overlay = cx.new(OverlayHost::new);
            let view = build(&overlay, w, cx);
            cx.new(|_| Host(view, overlay))
        });
        let mut f = Self {
            board: ideas(&[1, 2, 3, 4, 5]),
            models,
            store,
            answers,
            delay,
            vcx,
            asked,
            rev: 1,
        };
        f.set_forum(f.board.clone());
        f.set_posts(&posts());
        f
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

    fn apply(&mut self, kind: DeltaKind) {
        self.rev += 1;
        let group = DeltaGroup::new(session(), Rev(self.rev), vec![kind]);
        let models = self.models.clone();
        self.vcx.update(|_, cx| {
            models.update(cx, |m, cx| m.apply_group(group, cx));
        });
        self.settle();
    }

    pub fn set_forum(&mut self, board: ForumBoard) {
        self.apply(channels(&board));
        self.board = board;
    }

    /// The threads the session knows.
    pub fn set_posts(&mut self, posts: &[Value]) {
        let threads = (posts.iter())
            .map(|p| serde_json::from_value(p.clone()).unwrap())
            .map(|t| Arc::new(ThreadRow::from_wire(&t, None)))
            .collect();
        self.apply(DeltaKind::ThreadsChanged { threads });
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
