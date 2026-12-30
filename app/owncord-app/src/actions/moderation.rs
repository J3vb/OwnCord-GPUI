//! What moderation asks of the client: the Moderation Center (UI-116), the
//! bar with the user's own warnings
//! and the join alarm (UI-119), and reporting.

use std::rc::Rc;
use std::sync::Arc;

use feat_chat::BuildContent;
use feat_moderation::{
    ActRights, BannedList, CenterPage, MemberActions, ModerationActions, NoticeActions, Notices,
    PurgeDialog, Purged, ReportDialog, StandingActions,
};
use gpui::{App, AppContext as _, Entity, WeakEntity, Window};
use owncord_client::member_actions::MemberApi;
use owncord_client::moderation::ModerationApi;
use owncord_client::standing::StandingApi;
use owncord_client::types::{MessageRow, RoleId, SessionId};
use owncord_client::{AdminSection, ClientHandle, admin_panel_url};
use owncord_services::Person;
use owncord_ui::chrome::under_top_bar;
use owncord_ui::{MenuItem, OverlayHost};
use owncord_viewmodel::{Right, Rights, ViewModels};

/// The client behind the moderation screens.
pub struct ClientModeration {
    client: ClientHandle,
    models: WeakEntity<ViewModels>,
}

impl ClientModeration {
    /// Over `client`, with what `models` know of the user's rights.
    pub fn over(client: &ClientHandle, models: WeakEntity<ViewModels>) -> Rc<Self> {
        let client = client.clone();
        Rc::new(Self { client, models })
    }

    fn rights_on(&self, session: SessionId, cx: &App) -> Rights {
        let models = self.models.upgrade();
        models.map_or(Rights::default(), |m| m.read(cx).rights(session, cx))
    }
}

impl StandingActions for ClientModeration {
    fn standing(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn StandingApi>> {
        Some(Arc::new(self.client.moderation(session)?))
    }
}

impl MemberActions for ClientModeration {
    fn members(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn MemberApi>> {
        Some(Arc::new(self.client.moderation(session)?))
    }
}

impl NoticeActions for ClientModeration {
    fn may_lock_down(&self, session: SessionId, cx: &App) -> bool {
        self.rights_on(session, cx).has(Right::MANAGE_SERVER)
    }

    fn review_members(&self, session: SessionId, cx: &mut App) {
        let Some(models) = self.models.upgrade() else {
            return;
        };
        let key = models.read(cx).server_key(session, cx).cloned();
        if let Some(url) = key.and_then(|key| admin_panel_url(&key, Some(AdminSection::Members))) {
            cx.open_url(&url);
        }
    }
}

impl ModerationActions for ClientModeration {
    fn api(&self, session: SessionId, _: &mut App) -> Option<Arc<dyn ModerationApi>> {
        Some(Arc::new(self.client.moderation(session)?))
    }

    fn rights(&self, session: SessionId, cx: &App) -> ActRights {
        let rights = self.rights_on(session, cx);
        ActRights {
            remove: rights.has(Right::MANAGE_MESSAGES),
            kick: rights.has(Right::KICK_MEMBERS),
            ban: rights.has(Right::BAN_MEMBERS),
        }
    }
}

/// The Moderation Center, for the main pane of a shell.
pub(crate) fn center(client: &ClientHandle, models: &Entity<ViewModels>) -> BuildContent {
    let actions = ClientModeration::over(client, models.downgrade());
    let models = models.clone();
    Rc::new(move |overlay, window, cx| {
        let (models, actions, overlay) = (models.clone(), Rc::clone(&actions), overlay.clone());
        cx.new(|cx| CenterPage::new(models, actions, overlay, window, cx))
            .into()
    })
}

/// The banned members, for under a shell's member list.
pub(crate) fn banned(client: &ClientHandle, models: &Entity<ViewModels>) -> BuildContent {
    let actions = ClientModeration::over(client, models.downgrade());
    let models = models.clone();
    Rc::new(move |_, _, cx| {
        let (models, actions) = (models.clone(), Rc::clone(&actions));
        cx.new(|cx| BannedList::new(models, actions, cx)).into()
    })
}

/// Puts the bar with the warnings the user has not acknowledged yet, and the
/// join alarm, under the top bar.
pub(crate) fn start_notices(client: &ClientHandle, models: &Entity<ViewModels>, cx: &mut App) {
    let actions = ClientModeration::over(client, models.downgrade());
    let notices = Notices::start(models.clone(), actions, cx);
    under_top_bar(notices, cx);
}

/// Opens the window on `overlay` that reports `row` or one of its files.
pub(crate) fn report_message(
    client: &ClientHandle,
    models: WeakEntity<ViewModels>,
    overlay: &Entity<OverlayHost>,
    session: SessionId,
    row: &MessageRow,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(message) = row.server_id() else {
        return;
    };
    let actions = ClientModeration::over(client, models);
    let files = row.attachments.iter();
    let files = files.map(|a| (a.id.to_string(), a.filename.to_string()));
    ReportDialog::message(
        overlay,
        actions,
        session,
        message,
        files.collect(),
        window,
        cx,
    );
}

/// Opens the window on `overlay` that deletes a channel's newest messages.
pub(crate) fn purge(
    client: &ClientHandle,
    models: WeakEntity<ViewModels>,
    overlay: &Entity<OverlayHost>,
    of: Purged,
    window: &mut Window,
    cx: &mut App,
) {
    let actions = ClientModeration::over(client, models);
    PurgeDialog::open(overlay, actions, of, window, cx);
}

/// What the user may do about `person`; the windows open on `overlay`.
pub(crate) fn member_items(
    client: &ClientHandle,
    models: &WeakEntity<ViewModels>,
    overlay: &Entity<OverlayHost>,
    person: Person,
    cx: &App,
) -> Vec<MenuItem> {
    let Some(m) = models.upgrade() else {
        return Vec::new();
    };
    let actions: Rc<dyn MemberActions> = ClientModeration::over(client, models.clone());
    let who = (person.session, person.user);
    feat_moderation::member_items(m.read(cx), &actions, overlay, who, cx)
}

/// Opens the window on `overlay` that reports `person`.
pub(crate) fn report_member(
    client: &ClientHandle,
    models: &WeakEntity<ViewModels>,
    overlay: &Entity<OverlayHost>,
    person: Person,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(m) = models.upgrade() else {
        return;
    };
    let actions: Rc<dyn MemberActions> = ClientModeration::over(client, models.clone());
    let who = (person.session, person.user);
    feat_moderation::report_member(&m, &actions, overlay, who, window, cx);
}

/// The roles the user may give `person` or take from them.
pub(crate) fn role_items(
    client: &ClientHandle,
    models: &WeakEntity<ViewModels>,
    person: Person,
    cx: &App,
) -> Vec<(RoleId, bool, MenuItem)> {
    let Some(m) = models.upgrade() else {
        return Vec::new();
    };
    let actions: Rc<dyn MemberActions> = ClientModeration::over(client, models.clone());
    feat_moderation::role_items(m.read(cx), &actions, (person.session, person.user), cx)
}
