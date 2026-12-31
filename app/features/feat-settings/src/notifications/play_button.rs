//! The button on a sound's tile that plays it and stops it.

use gpui::{
    Context, FocusHandle, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use owncord_client::sounds::SoundSwitch;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Key, Text, Theme};

use super::sounds::tile_look;
use super::{NotificationsPage, short};

impl NotificationsPage {
    /// Named after its tile's switch; `arrow` is its focus.
    pub(super) fn play_button(
        &self,
        switch: SoundSwitch,
        arrow: &FocusHandle,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let playing = self.previewing() == Some(switch);
        let id = SharedString::from(format!("settings-{}-play", short(switch.key())));
        let sel = id.to_string();
        let focus = arrow.clone();
        div()
            .id(id)
            .debug_selector(move || sel.clone())
            .size(px(24.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(t.radius.sm)
            .border_1()
            .border_color(if arrow.is_focused(window) {
                c.focus_ring
            } else {
                gpui::transparent_black()
            })
            .text_color(c.text_muted)
            .hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
            .track_focus(arrow)
            .tooltip(tooltip(
                Text::new(if playing {
                    Key::SettingsSoundStop
                } else {
                    Key::SettingsSoundPlay
                })
                .arg("sound", Text::new(tile_look(switch).1).resolve())
                .resolve(),
            ))
            // The tile under it must not take the press.
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.focus(&focus, cx);
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_preview(switch, cx);
            }))
            .child(
                icon(if playing {
                    IconName::Square
                } else {
                    IconName::Play
                })
                .size(px(14.)),
            )
    }
}
