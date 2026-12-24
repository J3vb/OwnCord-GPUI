//! What is typed in a DM that was closed and is open again.

use std::sync::Arc;

use gpui::{TestAppContext, px, size};
use owncord_client::types::DeltaKind;
use owncord_viewmodel::fixtures;

use super::chats::apply;
use super::{DM, ch, open};

/// A DM that was closed and opened again (its channel id stays the same)
/// keeps what is typed in it, like any other.
#[gpui::test]
fn a_dm_opened_again_keeps_its_draft(cx: &mut TestAppContext) {
    let mut r = open(cx, size(px(1280.), px(720.)), 1);
    apply(
        &mut r,
        101,
        vec![
            DeltaKind::ChannelRemoved { channel: ch(DM) },
            DeltaKind::DmsChanged { dms: Arc::from([]) },
        ],
    );
    let back = fixtures::dm(DM, "ann0", 2, "are you there?");
    apply(
        &mut r,
        102,
        vec![DeltaKind::DmsChanged {
            dms: vec![back].into(),
        }],
    );
    if r.open_dm().is_none() {
        r.open_tab(0);
    }
    r.vcx.simulate_input("half a");
    r.click("dm-popup-minimise");
    assert_eq!(r.open_dm(), None, "the DM is folded");
    r.click("dm-tab-0");
    r.vcx.simulate_input(" word");
    r.vcx.simulate_keystrokes("enter");
    let sent = r.sent.0.borrow().last().map(|s| s.2.clone());
    assert_eq!(sent.as_deref(), Some("half a word"));
}
