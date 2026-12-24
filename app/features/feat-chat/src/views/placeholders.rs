//! What the channel list and the member list show before the server sent them
//! (UI-07): grey rows shaped like the rows to come.

use gpui::{App, Div, InteractiveElement as _, ParentElement as _, Pixels, Styled as _, div, px};
use owncord_client::types::SessionId;
use owncord_ui::Theme;
use owncord_viewmodel::{ConnectionBadge, Lost, ServerEntry, ViewModels};

/// The server shown while its channels are still to come.
pub(super) fn channels_to_come(m: &ViewModels, cx: &App) -> Option<SessionId> {
    let session = m.navigator.read(cx).session()?;
    let entry = m.servers.read(cx).entry(session)?;
    let coming = matches!(
        entry.badge,
        ConnectionBadge::Connecting | ConnectionBadge::Connected | ConnectionBadge::Reconnecting
    );
    (coming && m.shown_tree().read(cx).session() != Some(session)).then_some(session)
}

/// Whether the members of the server shown can come any moment: it is
/// connected, or connects for the first time.
pub(super) fn members_to_come(m: &ViewModels, cx: &App) -> bool {
    let connects = |e: &ServerEntry| {
        matches!(
            e.badge,
            ConnectionBadge::Connecting | ConnectionBadge::Connected
        ) && !e.lost.is_some_and(Lost::is_offline)
    };
    let session = m.navigator.read(cx).session();
    session.is_some_and(|s| m.servers.read(cx).entry(s).is_some_and(connects))
}

fn bar(width: f32, height: Pixels, cx: &App) -> Div {
    div()
        .w(px(width))
        .h(height)
        .rounded_full()
        .bg(Theme::of(cx).colors.bg_active)
}

/// A category and its channels.
pub(super) fn channel_rows(cx: &App) -> Div {
    let t = Theme::of(cx);
    let row = |width| {
        div()
            .mx(t.space.s2)
            .my(px(1.))
            .px(t.space.s2)
            .h(px(32.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(bar(18., px(18.), cx).flex_none())
            .child(bar(width, px(10.), cx))
    };
    div()
        .debug_selector(|| "channel-skeleton".into())
        .child(
            div()
                .pt(t.space.s4)
                .pb(t.space.s1)
                .pl(t.space.s4)
                .child(bar(84., px(8.), cx)),
        )
        .children([104., 72., 128., 90., 116.].map(row))
}

/// A group and its members.
pub(super) fn member_rows(cx: &App) -> Div {
    let t = Theme::of(cx);
    let row = |width| {
        div()
            .mx(t.space.s2)
            .px(t.space.s2)
            .py(px(6.))
            .flex()
            .items_center()
            .gap(t.space.s3)
            .child(bar(32., px(32.), cx).flex_none())
            .child(bar(width, px(10.), cx))
    };
    div()
        .debug_selector(|| "member-skeleton".into())
        .child(
            div()
                .pb(t.space.s1)
                .pl(t.space.s4)
                .child(bar(70., px(8.), cx)),
        )
        .children([96., 74., 120., 88., 104., 80.].map(row))
}
