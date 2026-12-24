//! A volume in a menu: its name and percentage over a slider. The menu stays
//! open while it moves.
//!
//! The arrows of a menu pass such an entry by; Tab goes to its slider, which
//! Left and Right move, and past the last one back to the menu.

use std::rc::Rc;

use gpui::{
    App, Context, Focusable as _, FontWeight, InteractiveElement as _, MouseButton,
    ParentElement as _, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};

use super::menu_entries::ICON_ROOM;
use super::{EntryKind, IconName, MenuItem, SliderField, icon};
use crate::{Key, Text, Theme};

/// How far one press of an arrow moves the slider, in percent.
const STEP: i64 = 5;

/// What a move of the slider does.
type Set = Rc<dyn Fn(u16, &mut Window, &mut App)>;

/// What a slider in a menu stands at and moves.
#[derive(Clone)]
pub(super) struct MenuSlider {
    max: u16,
    now: u16,
    set: Set,
}

impl MenuItem {
    /// A volume of 0 to `max` percent, at `now`; `set` hears each move.
    pub fn volume(
        label: Text,
        (now, max): (u16, u16),
        set: impl Fn(u16, &mut Window, &mut App) + 'static,
    ) -> Self {
        let set = Rc::new(set);
        let slider = MenuSlider { max, now, set };
        Self::labelled(label.resolve(), EntryKind::Slider(slider))
    }

    /// The percentage a volume stands at; `None` for every other entry.
    pub fn percent(&self) -> Option<u16> {
        match &self.kind {
            EntryKind::Slider(slider) => Some(slider.now),
            _ => None,
        }
    }
}

impl MenuSlider {
    /// The entry; `icons` when the menu keeps room for icons.
    pub(super) fn entry(
        &self,
        label: SharedString,
        glyph: Option<IconName>,
        icons: bool,
        window: &mut Window,
        cx: &mut Context<PopupMenu>,
    ) -> PopupMenuItem {
        let (now, max) = (i64::from(self.now), i64::from(self.max));
        let slider = SliderField::new(0, max, STEP, now, cx);
        let set = Rc::clone(&self.set);
        let moves = slider.subscribe(window, cx, move |_, percent, window, cx| {
            set(u16::try_from(percent).unwrap_or(0), window, cx);
            cx.notify();
        });
        cx.on_release(move |_, _| drop(moves)).detach();
        let spoken = label.clone();
        // Not to press: a click would close the menu.
        PopupMenuItem::element(move |_, cx| {
            let t = Theme::of(cx);
            let percent = Text::new(Key::Percent).arg("percent", slider.value(cx).to_string());
            let selector = label.clone();
            div()
                .flex_1()
                .when(icons, |d| d.ml(px(-ICON_ROOM)))
                .pt(px(2.))
                .text_color(t.colors.text_normal)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .children(glyph.map(|g| icon(g).size(px(12.))))
                        .child(
                            div()
                                .flex_1()
                                .max_w(px(220.))
                                .truncate()
                                .child(label.clone()),
                        )
                        .child(
                            div()
                                .pl(t.space.s4)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(percent.resolve()),
                        ),
                )
                .child(
                    div()
                        .debug_selector(move || format!("menu-volume-{selector}"))
                        // Room for the thumb at both ends.
                        .px(px(6.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(slider.render()),
                )
        })
        .accessibility_label(spoken)
        .disabled(true)
    }
}

/// Lets Tab go through the sliders of a menu of `items`.
pub(super) fn slider_keys(items: &[MenuItem], window: &Window, cx: &mut Context<PopupMenu>) {
    if !(items.iter()).any(|i| matches!(i.kind, EntryKind::Slider(_))) {
        return;
    }
    let (menu, opened_in) = (cx.entity().downgrade(), window.window_handle());
    let keys = cx.intercept_keystrokes(move |ev, window, cx| {
        let Some(menu) = menu
            .upgrade()
            .filter(|_| window.window_handle() == opened_in)
        else {
            return;
        };
        let focus = menu.focus_handle(cx);
        if !focus.contains_focused(window, cx) {
            return;
        }
        let modifiers = ev.keystroke.modifiers;
        match ev.keystroke.key.as_str() {
            "tab" if !modifiers.control && !modifiers.alt => {
                cx.stop_propagation();
                if modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                if !focus.contains_focused(window, cx) {
                    window.focus(&focus, cx);
                }
            }
            // The entries are the menu's.
            "up" | "down" => window.focus(&focus, cx),
            _ => {}
        }
    });
    cx.on_release(move |_, _| drop(keys)).detach();
}
