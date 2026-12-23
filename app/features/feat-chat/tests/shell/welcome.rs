//! The bar with the server's welcome message (D-489).

use super::*;

fn say(models: &Entity<ViewModels>, vcx: &mut VisualTestContext, rev: u64, text: &str) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev, ServerPolicies};
    let mut policies = ServerPolicies::default();
    policies.welcome = Some(text.into());
    let delta = DeltaKind::PoliciesChanged {
        policies: Arc::new(policies),
    };
    let group = DeltaGroup::new(session(), Rev(rev), vec![delta]);
    vcx.update(|_, cx| models.update(cx, |m, cx| m.apply_group(group, cx)));
    vcx.run_until_parked();
}

/// The bar stands until it is closed; the same text stays away after a
/// reconnect, another one shows again.
#[gpui::test]
fn a_welcome_message_shows_until_it_is_closed(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(vcx.debug_bounds("welcome-bar").is_none());
    say(&models, &mut vcx, 900, "Game night on Friday");
    let (bar, pane) = (
        bounds(&mut vcx, "welcome-bar"),
        bounds(&mut vcx, "main-pane"),
    );
    assert!(bar.left() > pane.left() && bar.right() < pane.right());

    click(&mut vcx, "welcome-close");
    assert!(vcx.debug_bounds("welcome-bar").is_none());
    say(&models, &mut vcx, 901, "Game night on Friday");
    assert!(vcx.debug_bounds("welcome-bar").is_none());
    let long = "A long line about the rules here.\n".repeat(14);
    say(&models, &mut vcx, 902, &long);
    let bar = bounds(&mut vcx, "welcome-bar");
    assert!(bar.size.height < px(180.), "a long text scrolls: {bar:?}");
}
