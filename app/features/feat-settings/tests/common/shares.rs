//! The Advanced page on a connected server that shows games and songs, or not.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use owncord_client::types::{
    AttemptId, ConnectionState, DeltaGroup, DeltaKind, Rev, ServerPolicies,
};
use owncord_viewmodel::ViewModels;

use super::{Fake, open, session};

/// The settings, connected to a server that shows them or not.
pub fn open_connected(
    shows: bool,
    cx: &mut TestAppContext,
) -> (Rc<Fake>, VisualTestContext, Entity<ViewModels>) {
    let (_, fake, mut vcx, models) = open(cx);
    vcx.simulate_resize(size(px(1280.), px(1800.)));
    server_shows(&models, shows, &mut vcx);
    vcx.update(|_, cx| {
        models.read(cx).servers.clone().update(cx, |s, _| {
            let state = ConnectionState::Connected {
                attempt: AttemptId(1),
                restart_at: None,
            };
            s.set_state(session(), &state);
        });
    });
    (fake, vcx, models)
}

/// The admin turns the switch for games and songs on or off.
pub fn server_shows(models: &Entity<ViewModels>, shows: bool, vcx: &mut VisualTestContext) {
    let mut policies = ServerPolicies::default();
    policies.game_activity = Some(shows);
    policies.songs_supported = Some(true);
    let kind = DeltaKind::PoliciesChanged {
        policies: Arc::new(policies),
    };
    models.update(vcx, |m, cx| {
        let rev = Rev(if shows { 9 } else { 10 });
        m.apply_group(DeltaGroup::new(session(), rev, vec![kind]), cx);
    });
    vcx.run_until_parked();
}

/// Whether `name` is on the page.
pub fn drawn(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.run_until_parked();
    vcx.debug_bounds(name).is_some()
}
