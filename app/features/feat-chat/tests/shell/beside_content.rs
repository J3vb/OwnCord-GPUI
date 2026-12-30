//! What a message offers where the main pane has no chat open: in a post
//! beside its forum, and in the DM popup over one.

use feat_chat::ContentParts;
use gpui::AnyView;
use owncord_client::types::{ChannelKind, DeltaKind, MessageRow, Rev};
use owncord_viewmodel::MainContent;

use super::content::Posts;
use super::*;

const IDEAS: i64 = 2;
const POST: i64 = 50;
const DM: i64 = 40;

/// The shell on a forum, whose view is a plain box.
fn on_a_forum(
    cx: &mut TestAppContext,
) -> (
    Entity<ServerShell>,
    Rc<Sent>,
    VisualTestContext,
    Entity<ViewModels>,
) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(900.)));
    let channels = fixtures::channels()
        .iter()
        .map(|c| {
            let mut c = (**c).clone();
            if c.id == ch(IDEAS) {
                c.kind = ChannelKind::Forum;
            }
            Arc::new(c)
        })
        .collect();
    let tree = DeltaKind::ChannelTreeChanged { channels };
    apply(&models, &mut vcx, 2, tree);
    vcx.update(|w, cx| {
        let parts = ContentParts::default().with(
            MainContent::Forum,
            Rc::new(|_, _, cx| AnyView::from(cx.new(|_| Posts))),
        );
        shell.update(cx, |s, cx| {
            s.set_content(parts, w, cx);
            s.select_channel(ch(IDEAS), cx);
        });
    });
    vcx.run_until_parked();
    assert_eq!(open_channel(&shell, &mut vcx), None, "no chat is open");
    (shell, sent, vcx, models)
}

/// Opens the forum's post or the DM's popup with two messages: somebody
/// else's, then the viewer's own.
fn show(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    channel: i64,
) -> [Arc<MessageRow>; 2] {
    if channel == POST {
        let mut post = map_vote(true);
        post.parent = ch(IDEAS);
        thread_delta(models, vcx, 3, vec![post]);
    } else {
        vcx.update(|_, cx| {
            let dm = fixtures::dm(DM, "heron", 5, "hi");
            fixtures::set_dms(models, session(), vec![dm], cx);
        });
    }
    vcx.update(|_, cx| {
        let navigator = models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            if channel == POST {
                assert!(n.open_thread(ch(POST)));
            } else {
                n.open_dm_popup(ch(DM));
            }
            cx.notify();
        });
    });
    vcx.run_until_parked();
    let me = vcx
        .read_entity(models, |m, cx| m.servers.read(cx).user(session()))
        .unwrap();
    let rows = fixtures::messages(channel, 2);
    let written = |n: usize, author| {
        let mut row = (*rows[n]).clone();
        row.author = author;
        Arc::new(row)
    };
    let other = owncord_client::types::UserId::new(5).unwrap();
    assert_ne!(me, other);
    let rows = [written(0, other), written(1, me)];
    apply(
        models,
        vcx,
        4,
        DeltaKind::WindowSnapshot {
            window: WindowKey(ch(channel)),
            rev: Rev(4),
            rows: rows.to_vec().into(),
            stale: false,
        },
    );
    rows
}

fn forward_and_report(cx: &mut TestAppContext, channel: i64) {
    let (shell, sent, mut vcx, models) = on_a_forum(cx);
    let [theirs, _] = show(&models, &mut vcx, channel);
    let weak = shell.downgrade();
    let menu = vcx.read_entity(&shell, |s, cx| s.message_menu(&weak, &theirs, cx));
    pick(&mut vcx, &menu, "Report Message");
    let (id, on) = (theirs.server_id().unwrap().get(), session().get());
    assert_eq!(
        *sent.server_calls.borrow(),
        [format!("report {id} on {on}")]
    );
    pick(&mut vcx, &menu, "Forward");
    assert!(vcx.debug_bounds("forward").is_some());
    click(&mut vcx, "forward-target-1");
    click(&mut vcx, "forward-confirm");
    assert_eq!(sent.forwards.borrow().len(), 1);
}

#[gpui::test]
fn a_forum_posts_message_can_be_forwarded_and_reported(cx: &mut TestAppContext) {
    forward_and_report(cx, POST);
}

#[gpui::test]
fn a_message_in_the_popup_over_a_forum_can_be_forwarded_and_reported(cx: &mut TestAppContext) {
    forward_and_report(cx, DM);
}

/// A half-typed edit in a post comes back when its message is edited again.
#[gpui::test]
fn a_changed_edit_in_a_forum_post_comes_back(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = on_a_forum(cx);
    let [_, own] = show(&models, &mut vcx, POST);
    let edit = |vcx: &mut VisualTestContext| {
        vcx.update(|window, cx| shell.update(cx, |s, cx| s.start_edit(&own, window, cx)));
        vcx.run_until_parked();
        vcx.read_entity(&shell, |s, cx| {
            s.edit_field().map(|f| f.value(cx).to_string())
        })
    };
    let to = |vcx: &mut VisualTestContext, open: bool| {
        let navigator = vcx.read_entity(&models, |m, _| m.navigator.clone());
        vcx.update(|_, cx| {
            navigator.update(cx, |n, cx| {
                if open {
                    n.open_thread(ch(POST));
                } else {
                    n.close_thread();
                }
                cx.notify();
            });
        });
        vcx.run_until_parked();
    };
    assert_eq!(edit(&mut vcx).as_deref(), Some(&*own.content));
    vcx.simulate_input(" draft");
    to(&mut vcx, false);
    to(&mut vcx, true);
    assert_eq!(edit(&mut vcx), Some(format!("{} draft", own.content)));
}
