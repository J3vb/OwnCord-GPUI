//! Somebody's new name on what they wrote under the old one.

use owncord_client::types::{
    ChatMessageKind, DeltaKind, GroupEvent, MemberRow, MessageRow, UserId,
};

use super::*;

/// The lines the server writes, the bar of a reply and the question before a
/// delete say who somebody is now; a person who left keeps the name the
/// message came with.
#[gpui::test]
fn a_new_name_is_used_for_what_was_sent_before(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let pin = |message, author| {
        let kind = ChatMessageKind::PinAdd;
        fixtures::group_row(
            fixtures::GENERAL,
            message,
            author,
            kind,
            GroupEvent::default(),
        )
    };
    let fox = UserId::new(2).unwrap();
    let row = Arc::new(MemberRow::new(fox, "fox").with_display_name(Some("Robin")));
    apply(&models, &mut vcx, 2, DeltaKind::MemberChanged { row });
    let said = |vcx: &mut VisualTestContext, row: &MessageRow| {
        vcx.read_entity(&shell, |s, cx| s.kind_row_text(row, cx))
            .unwrap()
    };
    let line = said(&mut vcx, &pin(500, 2));
    assert!(line.starts_with("Robin "), "{line}");
    let line = said(&mut vcx, &pin(501, 99));
    assert!(line.starts_with("user99 "), "{line}");

    let rows = fixtures::messages(fixtures::GENERAL, 12);
    let row = rows.iter().find(|r| r.author == fox).unwrap();
    assert_eq!(&*row.author_name, "fox");
    shell.update_in(&mut vcx, |s, w, cx| s.start_reply(row, w, cx));
    let reply = shell.read_with(&vcx, |s, cx| s.replying(cx)).unwrap();
    assert_eq!(reply.name, "Robin");
}
