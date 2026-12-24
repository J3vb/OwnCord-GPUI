//! The pieces both tabs draw with.

use std::rc::Rc;

use gpui::{
    AnyElement, App, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::moderation::QueueState;
use owncord_ui::components::label_text;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, streamer};

use owncord_ui::moderation_words::state_key;

/// Runs when a control is used.
pub(crate) type OnUse = Rc<dyn Fn(&mut Window, &mut App)>;
/// Runs with the place of the choice that was picked.
pub(crate) type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// The heading of a part of the open item.
pub(crate) fn heading(key: Key, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .mt(t.space.s4)
        .mb(t.space.s2)
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .child(Text::new(key).resolve().to_uppercase())
        .into_any_element()
}

/// The title of the open item.
pub(crate) fn title(text: SharedString, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .debug_selector(|| "mod-title".into())
        .mb(t.space.s2)
        .text_size(t.text.lg)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.header_primary)
        .child(text)
        .into_any_element()
}

/// A quiet line of explanation.
pub(crate) fn hint(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .text_size(t.text.sm)
        .text_color(t.colors.text_muted)
        .child(text.into())
        .into_any_element()
}

/// [`hint`] from the catalog.
pub(crate) fn hint_key(key: Key, cx: &App) -> AnyElement {
    hint(Text::new(key).resolve(), cx)
}

/// A line that says what is wrong with a field.
pub(crate) fn wrong(id: &'static str, text: Text, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .debug_selector(move || id.into())
        .mt(t.space.s1)
        .text_size(t.text.sm)
        .text_color(t.colors.text_danger)
        .child(text.resolve())
        .into_any_element()
}

/// Somebody by the name everyone sees, which another may have too, and the
/// username, which is theirs alone.
pub(crate) fn both_names(name: &str, username: &str) -> SharedString {
    let (name, username) = (label_text(name), label_text(username));
    if name == username {
        return name;
    }
    let both = Text::new(Key::ModBothNames).arg("name", name);
    both.arg("username", username).resolve()
}

/// Text somebody wrote, as they wrote it ([`streamer::written`]): nothing in it
/// is a link.
pub(crate) fn written(text: &str, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .text_size(t.text.sm)
        .text_color(t.colors.text_normal)
        .child(streamer::written(text, cx))
        .into_any_element()
}

/// Label and value pairs, two beside each other.
pub(crate) fn facts(rows: Vec<(Key, SharedString)>, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    div()
        .flex()
        .flex_wrap()
        .gap_x(t.space.s4)
        .gap_y(t.space.s1)
        .text_size(t.text.sm)
        .children(rows.into_iter().map(|(label, value)| {
            div()
                .min_w(px(220.))
                .flex_1()
                .flex()
                .gap(t.space.s2)
                .child(
                    div()
                        .w(px(84.))
                        .flex_none()
                        .text_color(t.colors.text_muted)
                        .child(Text::new(label).resolve()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(t.colors.text_normal)
                        .child(value),
                )
        }))
        .into_any_element()
}

/// Where an item stands, as a pill.
pub(crate) fn pill(state: QueueState, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let color = match state {
        QueueState::Open => t.colors.text_warning,
        QueueState::Assigned => t.colors.text_link,
        _ => t.colors.text_muted,
    };
    div()
        .flex_none()
        .px(t.space.s2)
        .rounded(t.radius.pill)
        .border_1()
        .border_color(color)
        .text_size(t.text.xs)
        .text_color(color)
        .child(Text::new(state_key(state)).resolve())
        .into_any_element()
}

/// A button named `id`; it is off while a change is on its way.
pub(crate) fn button(
    id: &'static str,
    kind: ButtonKind,
    label: Key,
    face: Option<IconName>,
    busy: bool,
    run: OnUse,
) -> AnyElement {
    let mut button = Button::new(id, kind, Text::new(label)).disabled(busy);
    if let Some(face) = face {
        button = button.leading_icon(face);
    }
    div()
        .debug_selector(move || id.into())
        .flex_none()
        .child(button.on_click(move |window, cx| run(window, cx)))
        .into_any_element()
}

/// One of a few answers, each on a line, `name-0` and on. `chosen` is lit;
/// the arrow keys go to the next one.
pub(crate) fn choices(
    name: &'static str,
    options: &[Key],
    focus: &[FocusHandle],
    chosen: Option<usize>,
    pick: &OnPick,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let count = options.len();
    let stops: Rc<[FocusHandle]> = focus.into();
    let rows = (options.iter().zip(focus))
        .enumerate()
        .map(|(i, (label, own))| {
            let on = chosen == Some(i);
            let id = SharedString::from(format!("{name}-{i}"));
            let sel = id.to_string();
            let (click, keys, stops) = (Rc::clone(pick), Rc::clone(pick), Rc::clone(&stops));
            div()
                .id(id)
                .debug_selector(move || sel.clone())
                .track_focus(own)
                .flex()
                .items_center()
                .gap(t.space.s2)
                .px(t.space.s1)
                .py(px(3.))
                .rounded(t.radius.sm)
                .border_1()
                .border_color(gpui::transparent_black())
                .when(own.is_focused(window), |d| d.border_color(c.focus_ring))
                .cursor_pointer()
                .text_size(t.text.sm)
                .text_color(c.text_normal)
                .child(
                    icon(if on {
                        IconName::CircleDot
                    } else {
                        IconName::Circle
                    })
                    .size(px(16.))
                    .text_color(if on { c.accent_text } else { c.text_muted }),
                )
                .child(Text::new(*label).resolve())
                .on_click(move |_, window, cx| click(i, window, cx))
                .on_key_down(move |ev, window, cx| {
                    let to = match ev.keystroke.key.as_str() {
                        "enter" | "space" => i,
                        "up" => (i + count - 1) % count,
                        "down" => (i + 1) % count,
                        _ => return,
                    };
                    keys(to, window, cx);
                    if let Some(stop) = stops.get(to) {
                        window.focus(stop, cx);
                    }
                    cx.stop_propagation();
                })
        });
    div()
        .flex()
        .flex_col()
        .items_start()
        .children(rows)
        .into_any_element()
}

/// The label over a field of a window.
pub(crate) fn field_label(label: impl Into<Text>, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .mb(t.space.s1)
        .text_size(t.text.sm)
        .text_color(t.colors.text_muted)
        .child(label.into().resolve())
        .into_any_element()
}

/// A choice of which one is picked, side by side; `focus` has one handle per
/// label.
pub(crate) fn chips(
    id: &'static str,
    labels: &[Key],
    picked: usize,
    focus: &[FocusHandle],
    on_pick: OnPick,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let chips = labels.iter().zip(focus).enumerate();
    let chips = chips.map(|(i, (label, focus))| {
        let on = picked == i;
        let id = SharedString::from(format!("{id}-{i}"));
        let sel = id.to_string();
        let (click, key) = (Rc::clone(&on_pick), Rc::clone(&on_pick));
        div()
            .id(id)
            .debug_selector(move || sel.clone())
            .track_focus(focus)
            .px(t.space.s3)
            .py(px(5.))
            .rounded(t.radius.sm)
            .border_1()
            .border_color(if focus.is_focused(window) {
                c.focus_ring
            } else if on {
                c.accent
            } else {
                c.border_control
            })
            .when(on, |d| d.bg(c.bg_active))
            .when(!on, |d| d.hover(move |s| s.bg(c.bg_hover)))
            .cursor_pointer()
            .text_size(t.text.sm)
            .text_color(c.text_normal)
            .child(Text::new(*label).resolve())
            .on_click(move |_, window, cx| click(i, window, cx))
            .on_key_down(move |ev, window, cx| {
                if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                    key(i, window, cx);
                    cx.stop_propagation();
                }
            })
    });
    div()
        .flex()
        .flex_wrap()
        .gap(t.space.s2)
        .children(chips)
        .into_any_element()
}
