//! The view models and the screens over them.

use std::rc::Rc;
use std::sync::Arc;

use feat_settings::SettingsActions;
use gpui::{App, AppContext as _, Entity};
use owncord_client::ClientHandle;
use owncord_ui::{DestinationRegistry, Key, Text};
use owncord_viewmodel::{MainContent, ViewModels};

use crate::actions::chat::ClientChat;
use crate::actions::connect::ClientConnect;
use crate::app::follow::ask_faces;

pub(super) fn build_models(client: &ClientHandle, cx: &mut App) -> Entity<ViewModels> {
    let ack = client.clone();
    let tz = crate::follow::time_format::system_zone();
    let pictures = owncord_services::Pictures::session_ender(cx);
    let clips = owncord_services::Clips::session_ender(cx);
    let recordings = owncord_services::recording_ender(cx);
    let models = cx.new(|cx| {
        ViewModels::new(
            cx,
            tz,
            Rc::new(move |s| {
                pictures(s);
                clips(s);
                recordings(s);
                ack.ack_session_ended(s);
            }),
        )
    });
    let empty_group = Text::new(Key::GroupEmptyName).resolve().to_string();
    (models.read(cx).direct.clone()).update(cx, |d, _| d.call_empty_groups(Arc::from(empty_group)));
    models
}

pub(super) fn destinations(
    models: &Entity<ViewModels>,
    client: &ClientHandle,
    connect: ClientConnect,
    settings: Rc<dyn SettingsActions>,
    cx: &mut App,
) -> DestinationRegistry {
    let mut registry = DestinationRegistry::new();
    let servers = models.read(cx).servers.clone();
    let connect = connect.naming(&servers);
    connect.retry_removals(cx);
    connect.show_kept_icons(cx);
    ask_faces(&connect, &servers, cx);
    feat_connect::register(&mut registry, models.clone(), Rc::new(connect.clone()), cx);
    let chat = ClientChat {
        client: client.clone(),
        connect: connect.clone(),
        models: models.downgrade(),
    };
    let content = crate::actions::forums::content(models, client, chat.clone(), cx)
        .with(
            MainContent::Moderation,
            crate::actions::moderation::center(client, models),
        )
        .under_members(crate::actions::moderation::banned(client, models));
    feat_chat::register_with_content(
        &mut registry,
        models.clone(),
        Rc::new(chat.clone()),
        Some(crate::actions::call::parts(models, client, chat, cx)),
        content,
        cx,
    );
    feat_settings::register(&mut registry, models.clone(), settings, cx);
    registry
}
