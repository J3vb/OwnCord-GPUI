//! The column of the member list: its width, which the user drags or changes
//! with the arrow keys (UI-177), and the headers that fold its groups. Both
//! are kept for the next start.
//!
//! The widths are ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/members/memberLayout.ts`.

use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_client::types::SessionId;
use owncord_ui::components::{CategoryHeader, section_label};
use owncord_ui::{Key, ListFocus, Theme, UserText};
use owncord_viewmodel::ViewModels;
use owncord_viewmodel::member_groups::{GroupKind, MemberGroup};

use super::cached::CachedColumn;
use super::column_edge::Side;
use super::member_rows::Stop;
use super::panels::group_label;
use super::shell::ServerShell;

/// The narrowest and the widest list.
const RANGE: (f32, f32) = (200., 360.);

const EDGE: Side = Side {
    id: "member-list-edge",
    label: Key::MembersResize,
    edge: |shell| Some(&mut shell.member_rows.edge),
    keep: |shell, width, cx| {
        let layout = shell.models.read(cx).layout.clone();
        layout.update(cx, |l, cx| {
            if l.set_member_width(width) {
                cx.notify();
            }
        });
    },
};

/// The width kept for the member list, else the default.
pub(super) fn kept_width(models: &Entity<ViewModels>, cx: &App) -> f32 {
    let kept = models.read(cx).layout.read(cx).member_width();
    let default = || Theme::of(cx).layout.member_list_width.into();
    kept.map_or_else(default, |w| w as f32)
        .clamp(RANGE.0, RANGE.1)
}

impl ServerShell {
    /// The member list's width: the one dragged to, else the one kept.
    pub(super) fn member_width(&self, cx: &App) -> Pixels {
        let live = self.member_rows.edge.live();
        px(live.unwrap_or_else(|| kept_width(&self.models, cx)))
    }

    /// The member list with the edge that resizes it.
    pub(super) fn member_column(&self, cx: &mut Context<Self>) -> AnyElement {
        let width = self.member_width(cx);
        // Short of the rounded corners.
        let corner = Theme::of(cx).radius.lg;
        let edge = EDGE.handle(&self.member_rows.edge, width.into(), RANGE, cx);
        div()
            .relative()
            .flex_none()
            .min_h_0()
            .flex()
            .child(CachedColumn::column(&self.member_pane, width))
            .child(edge.absolute().left_0().top(corner).bottom(corner))
            .into_any_element()
    }
}

/// Whether the user folded each of `groups` away.
pub(super) fn folded(
    groups: &[MemberGroup],
    session: Option<SessionId>,
    m: &ViewModels,
    cx: &App,
) -> Vec<bool> {
    let server = session.and_then(|s| m.server_key(s, cx));
    let layout = m.layout.read(cx);
    (groups.iter())
        .map(|g| server.is_some_and(|server| layout.members_folded(server, &g.kind)))
        .collect()
}

/// The header of a group. A press folds or unfolds it; in a search, which
/// shows whom it finds, it is a label (`fold` is `None`).
pub(super) fn group_header(
    group: &MemberGroup,
    fold: Option<bool>,
    session: Option<SessionId>,
    models: &Entity<ViewModels>,
    keys: &ListFocus<Stop>,
    cx: &App,
) -> AnyElement {
    let label = group_label(group);
    let (Some(folded), Some(session)) = (fold, session) else {
        return section_label(label, cx).into_any_element();
    };
    let name = match &group.kind {
        GroupKind::Role(id) => format!("member-group-{id}"),
        GroupKind::Unlisted(name) => format!("member-group-{name}"),
        GroupKind::Online => "member-group-online".to_owned(),
        GroupKind::Offline => "member-group-offline".to_owned(),
    };
    let hover = Theme::of(cx).colors.text_normal;
    let (models, kind) = (models.clone(), group.kind.clone());
    let header = CategoryHeader::named(UserText::new(label.to_string())).folded(folded);
    let el = div()
        .id(gpui::SharedString::from(name.clone()))
        .debug_selector(move || name)
        .cursor_pointer()
        .hover(move |s| s.text_color(hover))
        .child(header)
        .on_click(move |_, _, cx| {
            let m = models.read(cx);
            let Some(server) = m.server_key(session, cx).cloned() else {
                return;
            };
            m.layout.clone().update(cx, |l, cx| {
                if l.set_members_folded(&server, &kind, !folded) {
                    cx.notify();
                }
            });
        });
    keys.row(&Stop::Group(group.kind.clone()), el, cx)
        .into_any_element()
}
