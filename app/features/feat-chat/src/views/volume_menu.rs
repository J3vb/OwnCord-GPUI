//! The volume menu of a person in voice (UI-57): how loud this device plays
//! them, from 0 to 200 percent, and a mute for this device only. A right
//! click on their row in the channel tree opens it where the pointer is.
//! Both are saved per server and reach the running call at once. Under them
//! is the volume of the screen and of the music they share.

use owncord_services::{Spot, avatar_picture};
use owncord_ui::dialog::popup;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnchoredPositionMode, AnyView, AppContext as _, Context, DismissEvent, Entity, FocusHandle,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window,
    anchored, deferred, div, px, relative,
};
use owncord_client::PeerSound;
use owncord_client::types::{SessionId, UserId, UserStatus};
use owncord_ui::Avatar;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Key, SliderField, Text, Theme, Toggle};

use super::moderator_lines::ModeratorLines;
use super::shell::ServerShell;
use crate::ChatActions;

/// The loudest a person plays, in percent.
const MAX_PERCENT: i64 = 200;
/// One step of the slider.
const STEP: i64 = 5;

/// The open menu.
pub(crate) struct VolumeMenu {
    shell: WeakEntity<ServerShell>,
    chat: Rc<dyn ChatActions>,
    session: SessionId,
    user: UserId,
    avatar: Option<Arc<str>>,
    name: SharedString,
    status: UserStatus,
    at: Point<Pixels>,
    slider: SliderField,
    /// How loud the screen and the music they share play.
    shared: Option<AnyView>,
    /// What a moderator can do to them (UI-64).
    lines: Entity<ModeratorLines>,
    focus: FocusHandle,
    /// What had the focus before.
    back: Option<FocusHandle>,
    _subscriptions: [Subscription; 2],
}

impl VolumeMenu {
    pub(super) fn has_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    fn sound(&self, cx: &gpui::App) -> PeerSound {
        self.chat.peer_sound(self.session, self.user, cx)
    }

    /// The slider moved: that volume is heard, so a mute ends.
    fn set(&mut self, percent: i64, cx: &mut Context<Self>) {
        let percent = u16::try_from(percent).unwrap_or(0);
        self.chat
            .set_peer_volume(self.session, self.user, percent, cx);
        self.changed(cx);
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.slider.set_value(100, window, cx);
        self.set(100, cx);
    }

    fn mute(&mut self, muted: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.chat.set_peer_muted(self.session, self.user, muted, cx);
        let volume = i64::from(self.sound(cx).volume.percent());
        self.slider.set_value(volume, window, cx);
        self.changed(cx);
    }

    /// The menu, and the mark on the person's row.
    fn changed(&self, cx: &mut Context<Self>) {
        cx.notify();
        drop(self.shell.update(cx, |_, cx| cx.notify()));
    }
}

impl ServerShell {
    /// Opens the volume menu of `user`, who is in voice on `session`, at
    /// the window point `at`.
    pub(crate) fn open_volume_menu(
        &mut self,
        session: SessionId,
        user: UserId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = self.models.read(cx);
        let name = m
            .shown_tree()
            .read(cx)
            .participant_name(user)
            .filter(|n| !n.is_empty())
            .map_or_else(
                || Text::new(Key::VoiceUnknownMember).resolve(),
                |n| SharedString::from(n.to_string()),
            );
        let status = m
            .shown_members()
            .read(cx)
            .members()
            .iter()
            .find(|x| x.user == user)
            .map_or(UserStatus::Offline, |x| x.presence.status);
        let avatar = m.avatar_of(session, user, cx);
        // One menu at a time; the focus goes back to where it was first.
        let back = match self.volume_menu.take() {
            Some(open) => open.read(cx).back.clone(),
            None => window.focused(cx),
        };
        let (shell, chat) = (cx.entity().downgrade(), Rc::clone(&self.chat));
        let models = self.models.clone();
        let volume = i64::from(chat.peer_sound(session, user, cx).volume.percent());
        let slider = SliderField::new(0, MAX_PERCENT, STEP, volume, cx);
        let shared = self.shared_volumes(session, user, window, cx);
        let lines = {
            let chat = Rc::clone(&chat);
            cx.new(|cx| ModeratorLines::new(models, chat, session, user, cx))
        };
        // From here and not from the menu, which cannot close itself.
        let picked = cx.subscribe_in(&lines, window, |shell, _, _: &DismissEvent, window, cx| {
            shell.close_volume_menu(window, cx);
        });
        let menu = cx.new(|cx| {
            let moves = slider.subscribe(window, cx, |this: &mut VolumeMenu, v, _, cx| {
                this.set(v, cx);
            });
            VolumeMenu {
                shell,
                chat,
                lines,
                session,
                user,
                avatar,
                name,
                status,
                at,
                slider,
                shared,
                focus: cx.focus_handle(),
                back,
                _subscriptions: [moves, picked],
            }
        });
        window.focus(&menu.read(cx).focus.clone(), cx);
        self.volume_menu = Some(menu);
        cx.notify();
    }

    /// Closes the volume menu; false when none is open.
    pub(crate) fn close_volume_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(menu) = self.volume_menu.take() else {
            return false;
        };
        if let Some(back) = &menu.read(cx).back.clone() {
            window.focus(back, cx);
        }
        cx.notify();
        true
    }
}

impl Render for VolumeMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let sound = self.sound(cx);
        let picture = (self.avatar.as_deref())
            .and_then(|a| avatar_picture(self.session, a, Spot("volume-menu", self.user.get())));
        let row = |glyph: IconName, label: Key| {
            div()
                .px(t.space.s2)
                .py(px(6.))
                .flex()
                .items_center()
                .gap(t.space.s2)
                .rounded(t.radius.sm)
                .child(
                    icon(glyph)
                        .size(px(16.))
                        .text_color(c.text_muted)
                        .flex_none(),
                )
                .child(div().flex_1().child(Text::new(label).resolve()))
        };
        let me = cx.entity().downgrade();
        let (shell, lines) = (self.shell.clone(), self.lines.clone());
        let percent = Text::new(Key::VolumeUser).arg("percent", sound.volume.percent().to_string());
        let marks = div()
            .mt(px(2.))
            .flex()
            .justify_between()
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .children(["0", "100", "200"]);
        let menu = popup(&t)
            .id("volume-menu")
            .debug_selector(|| "volume-menu".into())
            .track_focus(&self.focus)
            .w(px(260.))
            // A moderator's lines and shared sounds can need more than a
            // low window has.
            .max_h(owncord_ui::room(window).height - px(16.))
            .p(t.space.s2)
            .text_size(t.text.sm)
            .text_color(c.text_normal)
            .on_mouse_down_out(move |ev, window, cx| {
                if lines.read(cx).covers(ev.position) {
                    return;
                }
                drop(shell.update(cx, |s, cx| s.close_volume_menu(window, cx)));
            })
            .child(
                div()
                    .px(t.space.s2)
                    .pt(t.space.s1)
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .child(
                        Avatar::new(self.name.clone(), px(28.))
                            .picture(picture)
                            .status(self.status, c.bg_secondary),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.name.clone()),
                    ),
            )
            .child(
                div()
                    .px(t.space.s2)
                    .pt(t.space.s2)
                    .pb(t.space.s1)
                    .child(
                        div()
                            .debug_selector(|| "volume-percent".into())
                            .pb(t.space.s1)
                            .text_size(t.text.xs)
                            .text_color(c.text_muted)
                            .child(percent.resolve()),
                    )
                    .child(
                        div()
                            .relative()
                            // Unity gain, behind the thumb.
                            .child(
                                div()
                                    .absolute()
                                    .left(relative(0.5))
                                    .top_0()
                                    .bottom_0()
                                    .w(px(1.))
                                    .bg(c.text_muted),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "volume-slider".into())
                                    .child(self.slider.render()),
                            ),
                    )
                    .child(marks),
            )
            .child(div().my(t.space.s1).h(px(1.)).bg(c.border))
            .child(
                owncord_ui::pressable(
                    row(IconName::Volume2, Key::VolumeReset).id("volume-reset"),
                    cx,
                )
                .debug_selector(|| "volume-reset".into())
                .cursor_pointer()
                .hover(move |s| s.bg(c.bg_hover))
                .on_click(cx.listener(|this, _, window, cx| this.reset(window, cx))),
            )
            .child(row(IconName::VolumeX, Key::VolumeMuteForMe).child(
                div().debug_selector(|| "volume-mute".into()).child(
                    Toggle::new("volume-mute", sound.muted).on_change(move |on, window, cx| {
                        drop(me.update(cx, |m, cx| m.mute(on, window, cx)));
                    }),
                ),
            ))
            .children(self.shared.clone())
            .child(self.lines.clone())
            .with_bar(Bar::List);
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Window)
                .position(self.at)
                .snap_to_window()
                .child(menu),
        )
        .with_priority(1)
    }
}
