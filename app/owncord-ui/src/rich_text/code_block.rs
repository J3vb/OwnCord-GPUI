//! A fenced code block: its colours, its language label and its Copy button.

use std::time::Duration;

use gpui::{
    AnyElement, App, ClipboardItem, ElementId, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText,
    Task, Window, div, prelude::FluentBuilder as _, px, relative,
};
use owncord_text::highlight::Language;

use super::{Ctx, LaidBlock, invites};
use crate::code::colored_code;
use crate::fonts::mono_font;
use crate::row_focus::{focus_ring, pressable_if};
use crate::text::{Key, Text, UserText};
use crate::theme::{Colors, Theme};

/// How long the button says "Copied!".
const COPIED_FOR: Duration = Duration::from_secs(2);

/// What code stands on (`--bg-tertiary`). A theme whose chat has that very
/// colour gets a tint of the text's instead.
pub(super) fn ground(c: &Colors) -> Hsla {
    if c.bg_tertiary == c.bg_primary {
        c.text_normal.opacity(0.1)
    } else {
        c.bg_tertiary
    }
}

pub(super) fn code_block(
    ctx: &Ctx,
    b: &LaidBlock,
    ix: usize,
    language: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let group: SharedString = format!("code-{ix}").into();
    let copy_text = b.text.clone();
    let child_id = |name: &str| {
        ElementId::NamedChild(
            std::sync::Arc::new(ctx.id.clone()),
            format!("{name}-{ix}").into(),
        )
    };
    let ring = focus_ring(cx);
    // The click whose "Copied!" still shows.
    let copied = window.use_keyed_state(child_id("code-copied"), cx, |_, _| None::<Task<()>>);
    let label = if copied.read(cx).is_some() {
        Key::CodeCopied
    } else {
        Key::CodeCopy
    };
    let mut shown = invites::code(b, cx);
    let colored = colored_code(&shown.text, language.and_then(Language::of_tag), &c);
    shown.text = colored.text.to_string();
    let code = StyledText::new(colored.text).with_highlights(colored.highlights);
    let layout = code.layout().clone();
    let code = ctx.finish(ix, &shown, layout, code, Vec::new(), cx);
    div()
        .id(ElementId::NamedChild(
            std::sync::Arc::new(ctx.id.clone()),
            format!("code-{ix}").into(),
        ))
        .group(group.clone())
        .relative()
        .mt(px(4.))
        .child(
            div()
                .id(ElementId::NamedChild(
                    std::sync::Arc::new(ctx.id.clone()),
                    format!("code-body-{ix}").into(),
                ))
                .bg(ground(&c))
                .border_1()
                .border_color(c.border)
                .rounded(t.radius.md)
                .p(px(12.))
                .when(language.is_some(), |d| d.pt(px(20.)))
                .font_family(mono_font())
                .text_size(t.text.sm)
                .line_height(relative(1.5))
                .whitespace_nowrap()
                // In a flex box the lines keep their width: that is what
                // there is to scroll to.
                .flex()
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .child(code),
        )
        .when_some(language, |d, lang| {
            d.child(
                div()
                    .absolute()
                    .top(px(4.))
                    .left(px(10.))
                    .font_family(mono_font())
                    .text_size(t.text.xxs)
                    .text_color(c.text_micro)
                    .child(UserText::new(lang.to_uppercase()).0),
            )
        })
        .child(
            pressable_if(ctx.stops, div().id(child_id("code-copy")), cx)
                .absolute()
                .top(px(4.))
                .right(px(4.))
                .px(px(8.))
                .py(px(2.))
                .text_size(t.text.xs)
                .bg(c.bg_tertiary)
                .border_1()
                .border_color(c.border)
                .rounded(t.radius.sm)
                .text_color(c.text_muted)
                // Not invisible, which Tab would pass by.
                .opacity(0.)
                .group_hover(group, |s| s.opacity(1.))
                .focus_visible(move |s| s.opacity(1.).shadow(ring))
                .hover(|s| s.bg(c.bg_hover).text_color(c.text_normal))
                .cursor_pointer()
                .debug_selector(move || {
                    if label == Key::CodeCopied {
                        "code-copied"
                    } else {
                        "code-copy"
                    }
                    .into()
                })
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                    copied.update(cx, |copied, cx| {
                        *copied = Some(cx.spawn(async |this, cx| {
                            cx.background_executor().timer(COPIED_FOR).await;
                            let _ = this.update(cx, |copied, cx| {
                                *copied = None;
                                cx.notify();
                            });
                        }));
                        cx.notify();
                    });
                })
                .child(Text::new(label).resolve()),
        )
        .into_any_element()
}
