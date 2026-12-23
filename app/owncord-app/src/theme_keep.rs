//! "Keep this theme?" (UI-126): the bar over the whole app after one of the
//! user's own themes was switched on. Unless they keep it, the theme before
//! it is back after 15 seconds. Its colours are fixed, so no theme can hide
//! it. Also Ctrl+Shift+Backspace, which turns the theme off from anywhere.
//! As J3vb/OwnCord
//! `Client/src/features/custom-themes/customThemeKeepPrompt.ts`.

use gpui::{
    App, AppContext as _, Context, Entity, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, KeyBinding, KeyDownEvent, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, actions, div,
    prelude::FluentBuilder as _, px, rgb,
};
use owncord_services::ThemeDesk;
use owncord_ui::{Key, Text};

actions!(
    themes,
    [
        /// Turns the user's own theme off (Ctrl + Shift + Backspace).
        TurnOffTheme
    ]
);

/// The way out works everywhere, a text field included.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("ctrl-shift-backspace", TurnOffTheme, None)]);
}

/// Binds the key.
pub fn init(cx: &mut App) {
    bind_keys(cx);
    cx.on_action(|_: &TurnOffTheme, cx| {
        if let Some(desk) = ThemeDesk::get(cx) {
            desk.update(cx, |d, cx| d.turn_off(cx));
        }
    });
}

/// The bar.
pub struct KeepTheme {
    keep: FocusHandle,
    back: FocusHandle,
    /// What had the focus before the bar took it.
    before: Option<FocusHandle>,
    asking: bool,
    _changes: Option<Subscription>,
}

impl KeepTheme {
    /// The bar of the app's themes, hidden until one is on trial.
    pub fn new(cx: &mut App) -> Entity<Self> {
        cx.new(Self::view)
    }

    pub(crate) fn view(cx: &mut Context<Self>) -> Self {
        let changes = ThemeDesk::get(cx).map(|d| cx.observe(&d, |_, _, cx| cx.notify()));
        Self {
            keep: cx.focus_handle().tab_stop(true),
            back: cx.focus_handle().tab_stop(true),
            before: None,
            asking: false,
            _changes: changes,
        }
    }

    /// The focus goes to "Keep theme" with the bar and back after it.
    fn follow_focus(&mut self, asking: bool, window: &Window, cx: &mut Context<Self>) {
        if self.asking == asking {
            return;
        }
        self.asking = asking;
        if asking {
            self.before = window.focused(cx);
        }
        cx.defer_in(window, move |this, window, cx| {
            if asking {
                window.focus(&this.keep, cx);
            } else if (this.keep.is_focused(window) || this.back.is_focused(window))
                && let Some(before) = this.before.take()
            {
                window.focus(&before, cx);
            }
        });
    }

    fn button(
        id: &'static str,
        label: Key,
        filled: bool,
        focus: &FocusHandle,
        window: &Window,
        run: fn(&mut ThemeDesk, &mut Context<ThemeDesk>),
    ) -> impl IntoElement + use<> {
        let act = move |cx: &mut App| {
            if let Some(desk) = ThemeDesk::get(cx) {
                desk.update(cx, run);
            }
        };
        div()
            .id(id)
            .debug_selector(move || id.into())
            .track_focus(focus)
            .px(px(16.))
            .py(px(8.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(0xf2f3f5))
            .font_weight(FontWeight::SEMIBOLD)
            .when(filled, |d| d.bg(rgb(0x5865f2)))
            .when(focus.is_focused(window), |d| d.border_color(rgb(0xa3aaf8)))
            .cursor_pointer()
            .on_click(move |_, _, cx| act(cx))
            .on_key_down(move |ev: &KeyDownEvent, _, cx| {
                if ["enter", "space"].contains(&ev.keystroke.key.as_str()) {
                    act(cx);
                    cx.stop_propagation();
                }
            })
            .child(Text::new(label).resolve())
    }
}

impl Render for KeepTheme {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let left = ThemeDesk::get(cx).and_then(|d| d.read(cx).left());
        self.follow_focus(left.is_some(), window, cx);
        let bar = left.map(|seconds| {
            div()
                .debug_selector(|| "theme-keep".into())
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .occlude()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .px(px(16.))
                .py(px(12.))
                .border_t_2()
                .border_color(rgb(0x5865f2))
                .bg(rgb(0x1e1f22))
                .text_size(px(14.))
                .text_color(rgb(0xf2f3f5))
                .child(
                    Text::new(Key::ThemeKeepAsk)
                        .arg("seconds", seconds.to_string())
                        .resolve(),
                )
                .child(Self::button(
                    "theme-keep-yes",
                    Key::ThemeKeep,
                    true,
                    &self.keep,
                    window,
                    ThemeDesk::keep,
                ))
                .child(Self::button(
                    "theme-keep-no",
                    Key::ThemeGoBack,
                    false,
                    &self.back,
                    window,
                    ThemeDesk::go_back,
                ))
        });
        div()
            .absolute()
            .inset_0()
            .when(bar.is_none(), gpui::Styled::invisible)
            .children(bar)
    }
}
