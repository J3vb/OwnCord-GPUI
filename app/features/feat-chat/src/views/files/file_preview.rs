//! A text or code file's card with its first lines, and the rest once it is
//! unfolded (UI-210).
//!
//! Ported from J3vb/OwnCord `Client/src/features/messaging/textPreview.ts`
//! and `.msg-textpreview` in `Client/src/styles/app/messages.css`.

use std::borrow::Cow;
use std::cell::Cell;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Pixels, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, div,
    linear_color_stop, linear_gradient, px, relative,
};
use owncord_client::text_files::{
    COLLAPSED_LINES, Colored, FileType, MAX_BYTES, MAX_LINES, Preview,
};
use owncord_client::types::{Attachment, SessionId};
use owncord_ui::code::{ColoredCode, code_highlights, colored_code, selectable_code};
use owncord_ui::fonts::mono_font;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Key, Text, Theme, UserText, pressable, streamer};

use super::{PreviewFold, frame, head};

/// The widest card with a preview (`.msg-textpreview`).
const WIDTH: f32 = 520.;
/// The line height of the code, in text sizes.
const LINE: f32 = 1.5;
/// The space above and below the code.
const PAD: f32 = 12.;
/// The highest an unfolded preview gets before it scrolls.
const UNFOLDED: f32 = 400.;

fn root(session: SessionId, a: &Attachment, (row, ix): (usize, usize), cx: &mut App) -> Div {
    frame(cx)
        .debug_selector(move || format!("file-preview-{row}-{ix}"))
        .max_w(px(WIDTH))
        .child(head(session, a, (row, ix), true, cx))
}

/// The height of a folded preview that is full.
fn folded_height(text: Pixels) -> Pixels {
    let lines = f32::from(u8::try_from(COLLAPSED_LINES).unwrap_or(u8::MAX));
    text * LINE * lines + px(2. * PAD)
}

fn foot(cx: &App) -> Div {
    let t = *Theme::of(cx);
    div()
        .flex()
        .items_center()
        .gap(t.space.s3)
        .min_h(px(33.))
        .px(t.space.s3)
        .border_t_1()
        .border_color(t.colors.border)
        .text_size(t.text.xs)
        .text_color(t.colors.text_muted)
}

/// The card while the file is on its way, as high as a full folded one.
pub(super) fn loading(
    session: SessionId,
    a: &Attachment,
    at: (usize, usize),
    cx: &mut App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let (row, ix) = at;
    root(session, a, at, cx)
        .child(
            div()
                .debug_selector(move || format!("file-preview-loading-{row}-{ix}"))
                .h(folded_height(t.text.sm))
                .bg(t.colors.bg_tertiary)
                .border_t_1()
                .border_color(t.colors.border),
        )
        .child(foot(cx))
        .into_any_element()
}

/// The card of a file that arrived.
pub(super) fn card(
    session: SessionId,
    a: &Attachment,
    file: FileType,
    preview: &Preview,
    fold: PreviewFold,
    at: (usize, usize),
    cx: &mut App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let more = preview.lines > COLLAPSED_LINES;
    let unfolded = fold.unfolded.filter(|_| more);
    let (code, lines) = match unfolded {
        Some(_) => (&preview.full, preview.lines),
        None => (&preview.head, preview.lines.min(COLLAPSED_LINES)),
    };
    let fade = (more && unfolded.is_none()).then(|| {
        let ground = t.colors.bg_tertiary;
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(t.text.sm * 3.)
            .bg(linear_gradient(
                180.,
                linear_color_stop(ground.opacity(0.), 0.),
                linear_color_stop(ground, 1.),
            ))
    });
    let toggle = more.then(|| toggle(unfolded.is_some(), fold.toggle, at, cx));
    let drawn = drawn(code, file, cx);
    let view = view(drawn, lines, unfolded, (fold.place, at), cx);
    let note = preview.truncated.then(|| {
        let note = if preview.line_capped {
            Text::new(Key::FileCutLines).arg("count", MAX_LINES.to_string())
        } else {
            Text::new(Key::FileCutBytes).arg("size", format!("{} KB", MAX_BYTES / 1024))
        };
        div()
            .px(t.space.s3)
            .py(px(6.))
            .border_t_1()
            .border_color(t.colors.border)
            .text_size(t.text.xs)
            .text_color(t.colors.text_muted)
            .child(note.resolve())
    });
    let count = match (preview.truncated, preview.lines) {
        (false, 1) => Key::FileLineOne,
        (false, _) => Key::FileLines,
        (true, 1) => Key::FileLineMoreOne,
        (true, _) => Key::FileLinesMore,
    };
    let count = Text::new(count).arg("count", preview.lines.to_string());
    let language = div().child(UserText::new(file.name).0);
    root(session, a, at, cx)
        .child(div().relative().child(view).children(fade))
        .child(
            foot(cx)
                .map(|foot| match toggle {
                    Some(toggle) => foot.child(toggle).child(language),
                    None => foot.child(language.ml_auto()),
                })
                .child(count.resolve()),
        )
        .children(note)
        .into_any_element()
}

/// `code` as it may show: while streaming an invite in it names no server.
fn drawn(code: &Colored, file: FileType, cx: &App) -> ColoredCode {
    let colors = Theme::of(cx).colors;
    match streamer::without_invites(&code.text, cx) {
        Cow::Borrowed(_) => ColoredCode {
            text: SharedString::from(Arc::clone(&code.text)),
            highlights: code_highlights(&code.tokens, &colors),
        },
        Cow::Owned(hidden) => colored_code(&hidden, file.language, &colors),
    }
}

/// The line numbers and the code. Only the code scrolls sideways; unfolded,
/// both scroll up and down.
fn view(
    code: ColoredCode,
    lines: usize,
    unfolded: Option<ScrollHandle>,
    (place, (row, ix)): (u64, (usize, usize)),
    cx: &App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let id =
        |part: &str| ElementId::NamedInteger(format!("preview-{part}-{ix}").into(), row as u64);
    let numbers: Vec<String> = (1..=lines).map(|n| n.to_string()).collect();
    let selectable = selectable_code(id("text"), (place, ix), code, cx);
    let body = div()
        .id(id("body"))
        .debug_selector(move || format!("file-preview-code-{row}-{ix}"))
        .flex()
        .items_start()
        .bg(c.bg_tertiary)
        .border_t_1()
        .border_color(c.border)
        .font_family(mono_font())
        .text_size(t.text.sm)
        .line_height(relative(LINE))
        .child(
            div()
                .debug_selector(move || format!("file-preview-numbers-{row}-{ix}"))
                .flex_none()
                .py(px(PAD))
                .pl(px(12.))
                .pr(px(8.))
                .text_right()
                .text_color(c.text_micro)
                .child(numbers.join("\n")),
        )
        .child(
            div()
                .id(id("sideways"))
                .debug_selector(move || format!("file-preview-text-{row}-{ix}"))
                .flex_1()
                .min_w_0()
                .py(px(PAD))
                .pl(px(8.))
                .pr(px(12.))
                .whitespace_nowrap()
                // In a flex box the lines keep their width: that is what
                // there is to scroll to.
                .flex()
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .child(selectable),
        );
    let Some(handle) = unfolded else {
        return body.into_any_element();
    };
    let scrolled = handle.clone();
    let seen = Cell::new(handle.offset().y);
    body.max_h(px(UNFOLDED))
        .overflow_y_scroll()
        .restrict_scroll_to_axis()
        .track_scroll(&handle)
        // The message list takes the wheel only once this is at its end.
        .on_scroll(move |_, _, cx| {
            let end = -scrolled.max_offset().y;
            let within = |y: Pixels| y.max(end).min(px(0.));
            let now = scrolled.offset().y;
            if within(seen.replace(now)) != within(now) {
                cx.stop_propagation();
            }
        })
        .into_any_element()
}

/// The Expand or Collapse button.
fn toggle(
    unfolded: bool,
    toggle: super::Reveal,
    (row, ix): (usize, usize),
    cx: &App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let (arrow, label) = if unfolded {
        (IconName::ChevronUp, Key::FileCollapse)
    } else {
        (IconName::ChevronDown, Key::FileExpand)
    };
    let id = ElementId::NamedInteger(format!("preview-toggle-{ix}").into(), row as u64);
    pressable(div().id(id), cx)
        .debug_selector(move || format!("file-preview-toggle-{row}-{ix}"))
        .flex()
        .items_center()
        .gap(px(4.))
        .mr_auto()
        .ml(px(-6.))
        .px(px(6.))
        .py(px(4.))
        .rounded(t.radius.sm)
        .text_color(c.text_link)
        .cursor_pointer()
        .hover(|s| s.bg(c.bg_hover))
        .on_click(move |_, window, cx| toggle(window, cx))
        .child(icon(arrow).size(px(14.)))
        .child(Text::new(label).resolve())
        .into_any_element()
}
