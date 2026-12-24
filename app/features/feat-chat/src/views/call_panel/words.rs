//! The words of a call that is one row: short ones in the popup, whose title
//! has the name, with the whole sentence as the tooltip.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div,
};
use owncord_ui::kit::tooltip;
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::{DmCallView, Unanswered};

use super::{Person, Shown, caption, status};

/// "Declined", "No answer" and the like, when there is such a thing to say.
pub(super) fn short(s: &Shown, cx: &App) -> Option<SharedString> {
    let (line, _) = status(s, cx)?;
    if s.has_trouble() {
        return Some(line);
    }
    let key = match &s.view {
        DmCallView::Unanswered(Unanswered::Declined) => Key::CallDeclinedWord,
        DmCallView::Unanswered(Unanswered::Offline) => Key::CallOfflineWord,
        DmCallView::Unanswered(Unanswered::NotRung) => Key::CallNotRungWord,
        DmCallView::Connected {
            peer_left: true, ..
        } => Key::CallPeerLeftWord,
        _ => return Some(line),
    };
    Some(Text::new(key).resolve())
}

/// "anna is speaking", or without who that is.
pub(super) fn speaking(p: &Person, popup: bool) -> SharedString {
    if popup {
        return Text::new(Key::CallSpeakingWord).resolve();
    }
    Text::new(Key::CallSpeaking)
        .arg("name", p.label())
        .resolve()
}

/// The sentence behind the row's words.
pub(super) fn full(s: &Shown, title: &SharedString, cx: &App) -> SharedString {
    if let Some((line, _)) = status(s, cx) {
        let sentence = caption(s).filter(|_| !s.has_trouble());
        return sentence.map_or(line, |[sentence, _]| sentence);
    }
    match s
        .speaker()
        .filter(|_| matches!(s.view, DmCallView::Connected { .. }))
    {
        Some(p) => speaking(p, false),
        None => title.clone(),
    }
}

/// One line or two, always as high as two: the row does not move when
/// somebody starts to speak.
pub(super) fn lines(
    title: SharedString,
    sub: Option<SharedString>,
    hint: Option<SharedString>,
    cx: &App,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let room = div()
        .w_0()
        .flex_none()
        .invisible()
        .child(div().text_size(t.text.sm).child("0"))
        .child(div().text_size(t.text.xs).child("0"));
    let words = div()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .debug_selector(|| "call-row-title".into())
                .truncate()
                .text_size(t.text.sm)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(c.header_primary)
                .child(title),
        )
        .children(sub.map(|sub| {
            div()
                .truncate()
                .text_size(t.text.xs)
                .text_color(c.text_muted)
                .child(sub)
        }));
    div()
        .id("call-row-words")
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .when_some(hint, |d, hint| d.tooltip(tooltip(hint)))
        .child(room)
        .child(words)
}
