//! What an import brings beside the servers.
#![expect(clippy::disallowed_methods, reason = "a test sets up its own folder")]

use feat_connect::ImportRowState;
use owncord_client::import::{Found, ImportTarget};
use std::path::PathBuf;

use owncord_client::PersistRoot;
use owncord_client::layout::TabPlace;
use owncord_client::types::{ChannelId, SavedDraft};
use owncord_viewmodel::Layout;

use super::*;

/// A folder of our own under the OS temp directory, removed on drop.
struct Ours(PathBuf);

impl Ours {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("oc-imported-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Ours {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The text the other app left unsent comes with the first sign-in, behind
/// nothing the account wrote here, and does not come again.
#[gpui::test]
fn the_first_sign_in_brings_the_unsent_text(cx: &mut TestAppContext) {
    let steps = FakeSteps::new(
        vec![Password::SignedIn, Password::SignedIn],
        vec![Connect::Ok, Connect::Next],
    );
    let mut s = setup(cx, steps);
    let ours = Ours::new("drafts");
    let paths = AppPaths::from_root(&ours.0);
    paths.ensure_dirs().unwrap();
    let waiting = br#"{"version":1,"answered_at":1,"drafts_wait":["chat.example:443"]}"#;
    std::fs::write(paths.import_state_file(), waiting).unwrap();
    let runtime = RuntimeSlot::build().unwrap();
    let persistence = {
        let _enter = runtime.handle().unwrap().enter();
        Persistence::open(&PersistRoot::At(ours.0.clone()))
    };
    s.backend.import = Import::to(ImportTarget::new(&persistence));
    let draft = |text: &str| SavedDraft {
        text: text.into(),
        ..SavedDraft::default()
    };
    let channel = ChannelId::new(5).unwrap();
    let account = |user| ("chat.example:443".to_owned(), UserId::new(user).unwrap());
    let found = Found {
        drafts: [
            (account(7), vec![(channel, draft("see you"))]),
            (account(8), vec![(channel, draft("not mine"))]),
        ]
        .into(),
        ..Found::default()
    };
    *s.backend.import.found.lock().unwrap() = Some(found);
    let b = s.backend.clone();
    let mut drafts = || match run(cx, |cx| b.sign_in(request(), cx)) {
        Ok(BackendStep::Connected(info)) => info.drafts,
        other => panic!("not connected: {other:?}"),
    };
    assert_eq!(drafts(), [(channel, draft("see you"))]);
    assert!(drafts().is_empty(), "once");
}

/// An import arranges the tabs of the servers it adds.
#[gpui::test]
fn an_import_arranges_the_tabs(cx: &mut TestAppContext) {
    let mut s = setup(cx, FakeSteps::new(vec![], vec![]));
    let target = ImportTarget::new(&Persistence::in_memory());
    s.backend.import = Import::to(target.clone());
    let layout = cx.update(|cx| cx.new(|_| Layout::default()));
    let b = s.backend.clone().arranging(&layout);
    let there = ProfileStore::new(None);
    for host in ["a.example", "b.example"] {
        there.add(host, host).unwrap();
    }
    let server = |k: &str| TabPlace::Server(k.into());
    let mut found = Found {
        servers: there.list(),
        ..Found::default()
    };
    found.layout.tabs = vec![server("b.example"), server("a.example")];
    let done = cx.update(|cx| (b.import).take_over(&target, found, &b.profiles, &b.client, cx));
    assert_eq!(done.count(ImportRowState::Imported), 2);
    assert_eq!(done.settings, 1, "the card says that something came along");
    let tabs = cx.update(|cx| layout.read(cx).tabs().to_vec());
    assert_eq!(tabs, [server("b.example"), server("a.example")]);
}
