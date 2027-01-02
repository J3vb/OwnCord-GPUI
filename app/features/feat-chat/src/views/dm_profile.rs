//! The profile that stands beside a 1:1 direct message in place of the
//! member list (UI-87). The member list's button shows and hides both.
//!
//! What it follows of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/direct-messages/dmProfilePanel.ts`.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, IntoElement as _, Pixels, StyleRefinement, Styled as _, Window, px,
};
use owncord_services::{Person, profile_panel};

use super::shell::{Fold, ServerShell};
use crate::actions::ToggleMembers;

const WIDTH: Pixels = px(340.);

impl ServerShell {
    /// Who the main pane's 1:1 direct message is with, while the server
    /// lists them.
    pub(super) fn dm_partner(&self, cx: &App) -> Option<Person> {
        let open = self.open.as_ref()?;
        let m = self.models.read(cx);
        let entry = m.direct.read(cx).entry(open.session, open.channel)?;
        let peer = entry.row.peers.first().filter(|_| !entry.row.is_group)?;
        m.members_of(open.session, cx)?.member(peer.id)?;
        Some(Person {
            session: open.session,
            user: peer.id,
        })
    }

    /// How wide the column on the right is.
    pub(super) fn right_width(&self, cx: &App) -> Pixels {
        match self.dm_partner(cx) {
            Some(_) => WIDTH,
            None => self.member_width(cx),
        }
    }

    /// The column on the right: the profile beside a 1:1 direct message,
    /// else the member list.
    pub(super) fn right_column(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let hide = Rc::new(move |window: &mut Window, cx: &mut App| {
            drop(me.update(cx, |s, cx| s.hide_right_column(window, cx)));
        });
        let panel = (self.dm_partner(cx)).and_then(|p| profile_panel(p, hide, window, cx));
        match panel {
            Some(panel) => {
                let mut style = StyleRefinement::default().w(WIDTH).flex_none();
                style.min_size.height = Some(Pixels::ZERO.into());
                panel.cached(style).into_any_element()
            }
            None => self.member_column(cx),
        }
    }

    /// Hides the column and lets the user write on.
    fn hide_right_column(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.models.read(cx).navigator.read(cx).members_open();
        if self.members_overlay || (Self::fold(window, cx) == Fold::Wide && open) {
            self.toggle_members(&ToggleMembers, window, cx);
        }
        self.focus_composer(window, cx);
    }
}
