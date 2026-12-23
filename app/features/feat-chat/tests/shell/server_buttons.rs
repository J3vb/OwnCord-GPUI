//! The buttons under the server's name (UI-150), and what the server menu
//! offers by right.

use owncord_client::types::{DeltaGroup, DeltaKind, MemberRow, Rev, RoleId, RoleRow};
use owncord_viewmodel::Right;

use super::*;

/// The signed-in user holds one role, with `rights`.
pub(super) fn hold(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    rights: &[Right],
) {
    let role = RoleId::new(7).unwrap();
    let mut row = RoleRow::new(role, "Helper", 7);
    row.permissions = rights.iter().fold(0, |all, r| all | r.bits());
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            let me = m.servers.read(cx).user(session()).unwrap();
            let mut member = MemberRow::new(me, "owl");
            member.role_ids = [role].into();
            let rows = vec![
                DeltaKind::RolesChanged {
                    roles: [std::sync::Arc::new(row)].into(),
                },
                DeltaKind::MemberChanged {
                    row: std::sync::Arc::new(member),
                },
            ];
            m.apply_group(DeltaGroup::new(session(), Rev(rev), rows), cx);
        });
    });
    vcx.run_until_parked();
}

/// The Audit Log button and Server Settings show only with the right to
/// read the audit log, and go when it is taken away while signed in.
#[gpui::test]
fn the_admin_panel_is_offered_by_right(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let row = |vcx: &mut VisualTestContext| vcx.debug_bounds("server-buttons");
    let header = |vcx: &mut VisualTestContext| {
        vcx.update(|_, cx| owncord_ui::Theme::of(cx).layout.header_height)
            + bounds(vcx, "sidebar").top()
    };
    let tree = |vcx: &mut VisualTestContext| bounds(vcx, "category-cat:1").top();
    let plain = tree(&mut vcx);
    assert!(row(&mut vcx).is_none(), "nobody without a right sees a row");
    assert!(plain >= header(&mut vcx));

    hold(&models, &mut vcx, 70, &[Right::MANAGE_MESSAGES]);
    assert!(row(&mut vcx).is_none(), "another right shows nothing");

    hold(&models, &mut vcx, 71, &[Right::VIEW_AUDIT_LOG]);
    assert!(row(&mut vcx).unwrap().bottom() <= tree(&mut vcx));
    assert!(tree(&mut vcx) > plain, "the row stands over the channels");
    click(&mut vcx, "server-buttons");
    assert_eq!(
        vcx.opened_url().as_deref(),
        Some("https://chat.example:8443/admin#audit")
    );
    // Notification settings, Hide Muted Channels, then Server Settings.
    click(&mut vcx, "server-menu");
    vcx.simulate_keystrokes("up enter");
    vcx.run_until_parked();
    assert_eq!(
        vcx.opened_url().as_deref(),
        Some("https://chat.example:8443/admin")
    );

    hold(&models, &mut vcx, 72, &[]);
    assert!(row(&mut vcx).is_none());
    assert_eq!(tree(&mut vcx), plain);
}

/// Hide Muted Channels leaves out a quiet muted channel, also for Alt+Down;
/// a mention brings it back, and the open one stays.
#[gpui::test]
fn muted_channels_can_be_left_out(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    models.update(&mut vcx, |m, cx| {
        let key = m.server_key(session(), cx).cloned().unwrap();
        m.notify_levels
            .clone()
            .update(cx, |l, cx| l.mute(&key, ch(2), None, cx));
    });
    vcx.run_until_parked();
    bounds(&mut vcx, "channel-2");
    // The last row of a user without rights.
    click(&mut vcx, "server-menu");
    vcx.simulate_keystrokes("up enter");
    vcx.run_until_parked();
    assert!(models.read_with(&vcx, |m, cx| m.layout.read(cx).hide_muted()));
    assert!(vcx.debug_bounds("channel-2").is_none());
    let from = open_channel(&shell, &mut vcx).unwrap();
    assert_ne!(from, ch(2));
    loop {
        vcx.simulate_keystrokes("alt-down");
        vcx.run_until_parked();
        let at = open_channel(&shell, &mut vcx).unwrap();
        assert_ne!(at, ch(2), "the step passes it over");
        if at == from {
            break;
        }
    }

    vcx.update(|_, cx| fixtures::set_unread(&models, session(), 2, 3, 0, cx));
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("channel-2").is_none(), "plain unread");
    vcx.update(|_, cx| fixtures::set_unread(&models, session(), 2, 4, 1, cx));
    vcx.run_until_parked();
    click(&mut vcx, "channel-2");
    vcx.update(|_, cx| fixtures::set_unread(&models, session(), 2, 0, 0, cx));
    vcx.run_until_parked();
    bounds(&mut vcx, "channel-2");
    // Off again: everything shows.
    vcx.update(|_, cx| fixtures::set_unread(&models, session(), 2, 0, 0, cx));
    click(&mut vcx, "channel-1");
    assert!(vcx.debug_bounds("channel-2").is_none());
    click(&mut vcx, "server-menu");
    vcx.simulate_keystrokes("up enter");
    vcx.run_until_parked();
    bounds(&mut vcx, "channel-2");
}
