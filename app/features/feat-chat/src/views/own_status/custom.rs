//! The status menu's custom status line and when it clears.

use std::cmp::Ordering;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, div, prelude::FluentBuilder as _, px,
};
use owncord_ui::kit::{Button, ButtonKind, IconName, MenuItem, MenuSide};
use owncord_ui::{Key, Text, Theme};

use super::ends::when;
use super::{ClearAfter, length};
use crate::views::chat_bar::note_place;
use crate::views::shell::ServerShell;
use crate::views::status_menu::CUSTOM_STATUS_MAX;

/// The custom status field between its emoji button and the X that empties
/// it, with the rule of its length under it.
pub(super) fn custom_row(shell: &ServerShell, cx: &mut Context<ServerShell>) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let field = &shell.own_status.field;
    let text = field.value(cx);
    let count = length(&text);
    let over = count > CUSTOM_STATUS_MAX;
    let me = cx.entity().downgrade();
    let emoji = me.clone();
    let row = div()
        .flex()
        .items_center()
        .gap(t.space.s1)
        .child(
            div()
                .debug_selector(|| "custom-status-emoji".into())
                .relative()
                .child(note_place(&shell.own_status.emoji_at))
                .child(
                    Button::icon(
                        "custom-status-emoji",
                        IconName::FaceSlightlySmiling,
                        Text::new(Key::StatusEmoji),
                    )
                    .small()
                    .on_click(move |window, cx| {
                        emoji
                            .update(cx, |s, cx| s.open_status_emoji(window, cx))
                            .ok();
                    }),
                ),
        )
        .child(
            div()
                .debug_selector(|| "custom-status".into())
                .flex_1()
                .min_w_0()
                .px(px(4.))
                .h(px(34.))
                .flex()
                .items_center()
                .rounded(t.radius.sm)
                .bg(c.bg_tertiary)
                .border_1()
                .border_color(if over { c.red } else { c.border })
                .child(field.render_plain("custom-status".into())),
        )
        .when(!text.is_empty() || !shell.own_status.sent.is_empty(), |d| {
            d.child(
                div().debug_selector(|| "status-clear-custom".into()).child(
                    Button::icon(
                        "status-clear-custom",
                        IconName::Close,
                        Text::new(Key::StatusClearCustom),
                    )
                    .small()
                    .on_click(move |window, cx| {
                        me.update(cx, |s, cx| s.clear_custom(window, cx)).ok();
                    }),
                ),
            )
        });
    let (id, color, line) = match count.cmp(&CUSTOM_STATUS_MAX) {
        Ordering::Less => ("custom-status-hint", c.text_muted, Key::LimitLineHint),
        Ordering::Equal => ("custom-status-count", c.text_normal, Key::LimitReached),
        Ordering::Greater => (
            "custom-status-count",
            c.text_danger,
            Key::StatusCustomTooLong,
        ),
    };
    let line = Text::new(line).arg("max", CUSTOM_STATUS_MAX.to_string());
    let rule = div()
        .debug_selector(move || id.into())
        .mt(px(6.))
        .text_size(t.text.xs)
        .text_color(color)
        .child(line.resolve());
    div().child(row).child(rule).into_any_element()
}

/// "Clear after" and its list.
pub(super) fn clear_row(
    shell: &ServerShell,
    now: i64,
    midnight: i64,
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let picked = shell.clear_after(now, midnight, cx);
    // The end it has stays on offer after another is picked.
    let kept = match ClearAfter::of(shell.own_presence(cx).custom_until_ms, now, midnight) {
        ClearAfter::AsSet(at) => Some(at),
        _ => None,
    }
    .or(match picked {
        ClearAfter::AsSet(at) => Some(at),
        _ => None,
    });
    let keep = kept.map(|at| {
        let label =
            Text::new(Key::StatusClearKeep).arg("when", when(shell.models.read(cx), at, cx));
        (ClearAfter::AsSet(at), label)
    });
    let choices: Rc<[(ClearAfter, Text)]> = keep
        .into_iter()
        .chain(ClearAfter::CHOICES.map(|(choice, key)| (choice, Text::new(key))))
        .collect();
    let label = (choices.iter().find(|(choice, _)| *choice == picked)).map_or_else(
        || Text::new(Key::StatusClearNever),
        |(_, label)| label.clone(),
    );
    let me = cx.entity().downgrade();
    let items = move |_: &App| {
        choices
            .iter()
            .map(|(choice, label)| {
                let (me, choice) = (me.clone(), *choice);
                MenuItem::new(label.clone(), move |_, cx| {
                    me.update(cx, |s, cx| s.pick_clear(choice, cx)).ok();
                })
                .picked(choice == picked)
            })
            .collect()
    };
    div()
        .mt(px(6.))
        .flex()
        .items_center()
        .gap(t.space.s2)
        .child(
            div()
                .flex_none()
                .text_size(t.text.xs)
                .text_color(t.colors.text_muted)
                .child(Text::new(Key::StatusClearAfter).resolve()),
        )
        .child(
            div()
                .debug_selector(|| "status-clear-after".into())
                .flex_1()
                .min_w_0()
                .child(
                    Button::new("status-clear-after", ButtonKind::Secondary, label)
                        .small()
                        .caret()
                        .full_width()
                        .with_menu_at(MenuSide::Below, items, |_, _, _| {}),
                ),
        )
        .into_any_element()
}
