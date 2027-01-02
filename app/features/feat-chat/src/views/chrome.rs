//! The top bar and the bottom bar of option D (section 10.1).
//!
//! The first row of the top bar is `top_bar`, the server tabs under it are
//! `server_tabs` (UI-08). The DM tabs and the Direct button are
//! `super::direct` (UI-12).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyView, App, Bounds, Context, FontWeight, InteractiveElement as _, ParentElement as _, Pixels,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::types::SessionId;
use owncord_ui::kit::{IconName, tooltip};
use owncord_ui::play_on_hover;
pub use owncord_ui::voice::{VoiceButton, VoiceButtons, voice_buttons};
use owncord_ui::{Button, Key, Text, Theme, ThemeTokens, name_tooltip, name_width};

use super::own_face::{own_name, own_picture};
use super::own_status::status_menu;
use super::probes::probe;
use super::shell::{Fold, ServerShell};

mod more_tabs;
pub(super) mod server_tabs;
mod top_bar;

pub(super) use top_bar::{lamp, sidebar_menu, small, top_bar};

/// Opens `session`'s server.
pub(super) fn open_server(
    models: &gpui::Entity<owncord_viewmodel::ViewModels>,
    session: SessionId,
    cx: &mut gpui::App,
) {
    let m = models.read(cx);
    let (servers, navigator) = (m.servers.clone(), m.navigator.clone());
    servers.update(cx, |s, cx| {
        if s.activate(session) {
            cx.notify();
        }
    });
    navigator.update(cx, |n, cx| {
        if n.open_server(session) {
            cx.notify();
        }
    });
}

/// What hovering over the user bar says: the `name` too when it, `wide` as it
/// is, does not fit its `room`.
fn user_tip(
    name: SharedString,
    wide: Pixels,
    room: Rc<Cell<Bounds<Pixels>>>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |window, cx| {
        let hint = Text::new(Key::StatusChange).resolve();
        if wide > room.get().size.width {
            name_tooltip(name.clone(), Some(hint))(window, cx)
        } else {
            tooltip(hint)(window, cx)
        }
    }
}

/// The size the own name is drawn in.
fn own_name_size(t: &ThemeTokens) -> Pixels {
    t.text.sm
}

/// The own name with a line under it, as the user bar has them.
pub(super) fn own_lines(name: SharedString, line: SharedString, t: &ThemeTokens) -> gpui::Div {
    let c = t.colors;
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .debug_selector(|| "own-name".into())
                .truncate()
                .text_size(own_name_size(t))
                .line_height(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.header_primary)
                .child(name),
        )
        .child(
            div()
                .truncate()
                .text_size(t.text.xs)
                .line_height(px(15.))
                .text_color(c.text_muted)
                .child(line),
        )
}

/// Mute, deafen and Settings at the end of the user bar. Mic and deafen work
/// in and out of a call (UI-14, D-59); deafened shows the mic muted too, as
/// the current client.
pub(super) fn own_buttons(shell: &ServerShell, cx: &Context<ServerShell>) -> [gpui::Div; 3] {
    let me = cx.entity().downgrade();
    let (mute, deafen, settings) = (me.clone(), me.clone(), me);
    let buttons = shell.voice_buttons(cx);
    let red = Theme::of(cx).colors.red;
    // Red while the user closed it, not when something else did.
    let button = |id: &'static str, icon: IconName, label: Key| {
        let button = Button::tool(id, icon, Text::new(label), (32., 18.), cx);
        if matches!(label, Key::Unmute | Key::Undeafen) {
            button.label_color(red)
        } else {
            button
        }
    };
    let mic = button("user-mute", buttons.mic.icon, buttons.mic.label)
        .disabled(buttons.mic.disabled)
        .on_click(move |_, cx| {
            mute.update(cx, |s, cx| s.toggle_mute(cx)).ok();
        });
    let ears = button("user-deafen", buttons.deafen.icon, buttons.deafen.label)
        .disabled(buttons.deafen.disabled)
        .on_click(move |_, cx| {
            deafen.update(cx, |s, cx| s.toggle_deafen(cx)).ok();
        });
    let gear = button("user-settings", IconName::Settings, Key::Settings).on_click(move |_, cx| {
        settings.update(cx, |s, cx| s.open_settings(cx)).ok();
    });
    [
        ("user-mute", mic),
        ("user-deafen", ears),
        ("user-settings", gear),
    ]
    .map(|(name, button)| {
        div()
            .flex_none()
            .debug_selector(move || name.into())
            .child(button)
    })
}

/// The bottom bar without what stands in it.
pub(super) fn bar_row(t: &ThemeTokens) -> gpui::Div {
    div()
        .h(t.layout.bottom_bar_height)
        .flex_none()
        .flex()
        .items_center()
        .gap(t.layout.frame_gap)
        .px(t.layout.frame_gap)
}

/// The place of the user at the start of that bar.
pub(super) fn user_card() -> gpui::Div {
    div()
        .debug_selector(|| "user-bar".into())
        .w(px(300.))
        .min_w_0()
        .h_full()
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(6.))
}

/// The bottom bar: the user at the left, then the DM tabs and the
/// Direct button (`super::direct`).
pub fn bottom_bar(
    shell: &ServerShell,
    fold: Fold,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> gpui::Div {
    let t = *Theme::of(cx);
    let c = t.colors;
    let phone = ServerShell::on_phone(window, cx);
    let models = shell.models.read(cx);
    let (user, picture) = (own_name(models, cx), own_picture(models, cx));
    // How wide the name is and where it is drawn, for the tooltip.
    let wide = name_width(&user, own_name_size(&t), FontWeight::SEMIBOLD, window);
    let room = Rc::default();
    let own = shell.own_presence(cx);
    bar_row(&t)
        .child(owncord_ui::toast::above_here())
        .child(
            user_card()
                .relative()
                .when(phone, |d| d.flex_1())
                .child(
                    play_on_hover(
                        owncord_ui::pressable(div().id("user-identity"), cx),
                        &picture,
                    )
                    .debug_selector(|| "user-identity".into())
                    .flex_1()
                    .min_w_0()
                    .h(px(40.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(4.))
                    .rounded(t.radius.sm)
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.bg_hover))
                    .tooltip(user_tip(user.clone(), wide, Rc::clone(&room)))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_status_menu(window, cx);
                    }))
                    .child(shell.own_face.clone())
                    .child(
                        own_lines(user, own.line(), &t)
                            .relative()
                            .child(probe(room)),
                    ),
                )
                // The bar centres its children, a floating one too: the menu
                // hangs from a corner of its own.
                .when(shell.status_menu, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .child(status_menu(shell, window, cx)),
                    )
                })
                .children(own_buttons(shell, cx)),
        )
        // The sidebar's voice panel is hidden here (UI-10).
        .when(fold == Fold::Narrow && !phone, |d| {
            d.child(shell.voice_strip.clone())
        })
        // The DM tabs and the Direct button fill the rest of the bar
        // (UI-12); the popup and panels open upward from it.
        .child(shell.dock().clone())
}
