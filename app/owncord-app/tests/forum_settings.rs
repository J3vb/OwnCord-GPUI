//! The settings of a forum in Edit Channel (UI-94, UI-110), in the whole
//! window: the chat's dialog around the forum feature's part.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use feat_forums::ForumActions;
use gpui::{
    App, AppContext as _, Modifiers, MouseButton, Task, TestAppContext, VisualTestContext, px, size,
};
use owncord_app::shell::AppShell;
use owncord_client::SettingsStore;
use owncord_client::forums::{ForumSettings, ForumSettingsError};
use owncord_client::types::{
    ChannelId, ChannelKind, DeltaGroup, DeltaKind, ForumBoard, NewPost, PostOutcome, Rev,
    SessionId, ThreadPage, ThreadQuery,
};
use owncord_client::uploads::PostFiles;
use owncord_ui::DestinationRegistry;
use owncord_viewmodel::{TimeZone, ViewModels, fixtures};
use tokio::sync::mpsc;

/// The channel that is a forum.
const IDEAS: i64 = 2;

fn sid() -> SessionId {
    SessionId::new(1).unwrap()
}

fn ideas() -> ChannelId {
    ChannelId::new(IDEAS).unwrap()
}

/// Takes every save, and keeps the names of the tags it had.
#[derive(Default)]
struct Forums {
    store: Arc<SettingsStore>,
    saved: Rc<RefCell<Vec<Vec<String>>>>,
}

impl ForumActions for Forums {
    fn store(&self) -> Arc<SettingsStore> {
        Arc::clone(&self.store)
    }
    fn load_posts(
        &self,
        session: SessionId,
        _: ChannelId,
        _: ThreadQuery,
        _: &mut App,
    ) -> Task<Option<ThreadPage>> {
        fixtures::here(session);
        Task::ready(None)
    }
    fn create_post(&self, session: SessionId, _: NewPost) -> Option<mpsc::Receiver<PostOutcome>> {
        fixtures::here(session);
        None
    }
    fn post_files(&self, session: SessionId, _: ChannelId, _: bool) -> PostFiles {
        fixtures::here(session);
        PostFiles::Ready(Vec::new())
    }
    fn end_post(&self, session: SessionId, _: ChannelId, _: bool, _: &[String]) {
        fixtures::here(session);
    }
    fn save_settings(
        &self,
        session: SessionId,
        forum: ChannelId,
        settings: ForumSettings,
        _: &mut App,
    ) -> Task<Result<(), ForumSettingsError>> {
        assert_eq!((session, forum), (sid(), ideas()));
        let names = settings.tags.into_iter().map(|t| t.name).collect();
        self.saved.borrow_mut().push(names);
        Task::ready(Ok(()))
    }
}

fn shown(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.run_until_parked();
    vcx.debug_bounds(name).is_some()
}

fn click(vcx: &mut VisualTestContext, name: &'static str) {
    let at = vcx
        .debug_bounds(name)
        .unwrap_or_else(|| panic!("{name} shows"));
    vcx.simulate_click(at.center(), Modifiers::none());
    vcx.run_until_parked();
}

/// Opens the settings from the forum's own menu, on the forum's part.
fn open_part(vcx: &mut VisualTestContext) {
    let at = vcx.debug_bounds("channel-2").unwrap().center();
    vcx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    vcx.run_until_parked();
    // Edit Channel, above Delete Channel at the end.
    vcx.simulate_keystrokes("up up enter");
    vcx.run_until_parked();
    click(vcx, "edit-part-forum");
    assert!(shown(vcx, "forum-settings"));
}

/// The part saves on its own, and the dialog asks once before it drops what
/// was not saved, also when the field with the focus is gone.
#[gpui::test]
fn edit_channel_holds_the_settings_of_a_forum(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    let forums = Forums::default();
    let saved = Rc::clone(&forums.saved);
    let models = cx.update(|cx| {
        let m = cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {})));
        fixtures::load(&m, sid(), 12, cx);
        fixtures::manage_channels(&m, sid(), cx);
        let mut channels = fixtures::channels().to_vec();
        let forum = channels.iter_mut().find(|c| c.id == ideas()).unwrap();
        let forum = Arc::make_mut(forum);
        forum.kind = ChannelKind::Forum;
        forum.forum = Some(Arc::new(ForumBoard {
            tags: [].into(),
            require_tag: false,
            auto_archive_minutes: 1440,
        }));
        let channels = channels.into();
        let tree = vec![DeltaKind::ChannelTreeChanged { channels }];
        m.update(cx, |m, cx| {
            m.apply_group(DeltaGroup::new(sid(), Rev(91), tree), cx);
        });
        m
    });
    let mut registry = DestinationRegistry::new();
    cx.update(|cx| {
        let parts = owncord_app::forums::parts(&models, Rc::new(forums), cx);
        let chat = Rc::new(common::Chat::default());
        feat_chat::register_with_content(&mut registry, models.clone(), chat, None, parts, cx);
    });
    let registry = Rc::new(registry);
    let (_, _, mut vcx) =
        owncord_ui::testing::open_window(cx, size(px(1280.), px(720.)), move |w, cx| {
            cx.new(|cx| AppShell::new(models, registry, w, cx))
        });
    let vcx = &mut vcx;
    vcx.run_until_parked();

    open_part(vcx);
    click(vcx, "forum-tag-add");
    vcx.simulate_input("Bug");
    vcx.simulate_keystrokes("escape");
    assert!(shown(vcx, "edit-channel-error"), "not saved yet");
    click(vcx, "forum-settings-save");
    assert_eq!(saved.take(), [["Bug"]]);
    vcx.simulate_keystrokes("escape");
    assert!(!shown(vcx, "edit-channel"), "saved");

    open_part(vcx);
    click(vcx, "forum-tag-add");
    click(vcx, "forum-tag-add");
    // The field with the focus goes with its tag.
    click(vcx, "forum-tag-remove-1");
    vcx.simulate_keystrokes("escape");
    assert!(shown(vcx, "edit-channel-error"));
    vcx.simulate_keystrokes("escape");
    assert!(!shown(vcx, "edit-channel"), "dropped");
    assert!(saved.take().is_empty());
}
