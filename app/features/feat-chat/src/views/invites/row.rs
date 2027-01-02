//! One link of the list: its code, what is left of it, and what can be done.

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, div, prelude::FluentBuilder as _, px,
};
use owncord_client::invites::Invite;
use owncord_ui::fonts::mono_font;
use owncord_ui::kit::IconName;
use owncord_ui::streamer;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};
use owncord_viewmodel::invites::InviteState;

use super::words::about;
use super::{Invites, copy, short_code};

impl Invites {
    pub(super) fn row(
        &self,
        invite: &Invite,
        first: bool,
        now: i64,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let id = invite.id;
        let key = id.unsigned_abs();
        let state = InviteState::of(invite, now);
        let code = invite.code.as_str();
        let short = short_code(code);
        let mark = match state {
            InviteState::UsedUp => Some(Key::InviteUsedUp),
            InviteState::Expired => Some(Key::InviteExpired),
            _ => None,
        };
        let sure = self.sure.as_ref().is_some_and(|(asked, _)| *asked == id);
        let revoke = if sure {
            let sure = Text::new(Key::InviteRevokeSure);
            Button::new(("invite-revoke", key), ButtonKind::Danger, sure)
        } else {
            let revoke = Text::new(Key::InviteRevoke);
            Button::new(("invite-revoke", key), ButtonKind::Ghost, revoke)
                .label_color(c.text_danger)
        };
        let (me, link) = (cx.entity().downgrade(), invite.link.clone());
        let part = |name: &str| {
            let name = format!("{name}-{id}");
            div().flex_none().debug_selector(move || name)
        };
        part("invite")
            .px(t.space.s3)
            .py(px(10.))
            .flex()
            .items_center()
            .gap(t.space.s3)
            .hover(move |s| s.bg(c.bg_hover))
            .when(!first, |d| d.border_t_1().border_color(c.border_control))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.space.s2)
                            .font_family(mono_font())
                            .text_size(t.text.sm)
                            .text_color(if state.works() {
                                c.header_primary
                            } else {
                                c.text_muted
                            })
                            .child(streamer::cover(short, cx)),
                    )
                    .child(
                        div()
                            .text_size(t.text.xs)
                            .text_color(c.text_muted)
                            .child(about(invite, state, true)),
                    ),
            )
            .children(mark.map(|m| {
                div()
                    .flex_none()
                    .px(px(10.))
                    .py(px(2.))
                    .border_1()
                    .border_color(c.text_warning)
                    .rounded_full()
                    .text_size(t.text.xs)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_warning)
                    .child(Text::new(m).resolve())
            }))
            .when(state.works(), |d| {
                let text = Text::new(Key::InviteCopy);
                d.child(
                    part("invite-copy").child(
                        Button::new(("invite-copy", key), ButtonKind::Secondary, text)
                            .small()
                            .leading_icon(IconName::Copy)
                            .on_click(move |_, cx| copy(&link, cx)),
                    ),
                )
            })
            .child(
                part("invite-revoke").child(
                    revoke
                        .small()
                        .leading_icon(IconName::Trash)
                        .loading(self.revoking.contains(&id))
                        .on_click(move |_, cx| {
                            me.update(cx, |d, cx| d.revoke(id, cx)).ok();
                        }),
                ),
            )
            .into_any_element()
    }
}
