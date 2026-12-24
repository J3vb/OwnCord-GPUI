//! The way to a newer app, on the page of a server that wants one.

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Styled as _, div,
};
use owncord_client::updater::Offer;
use owncord_services::updates::{Answer, Updates};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};
use owncord_viewmodel::SessionEnd;

/// The newer version there is for a server that wants one: also one that
/// other servers do not take yet, as this server is lost without.
fn newer(u: &Updates) -> Option<&Offer> {
    u.offer().or(u.waits().map(|w| &w.offer))
}

/// The way to the newer app, on the page of a server that wants one.
pub(super) fn update_button(end: SessionEnd, cx: &App) -> Option<AnyElement> {
    let updates = Updates::global(cx).filter(|_| end == SessionEnd::AppTooOld)?;
    let u = updates.read(cx);
    let asking = u.answer() == Answer::Checking;
    let (label, act): (Key, fn(&mut Updates, &mut Context<Updates>)) = match newer(u) {
        Some(offer) if offer.package.is_some() => (Key::UpdateNow, Updates::update_anyway),
        Some(offer) => {
            offer.page()?;
            (Key::UpdateDownload, |u, cx| {
                if let Some(page) = newer(u).and_then(Offer::page) {
                    cx.open_url(page);
                }
            })
        }
        None => (Key::UpdatesCheck, Updates::check_now),
    };
    let button = Button::new("ended-update", ButtonKind::Primary, Text::new(label))
        .loading(asking || u.progress().busy())
        .on_click({
            let updates = updates.downgrade();
            move |_, cx| {
                updates.update(cx, act).ok();
            }
        });
    let sel = div().debug_selector(|| "ended-update".into());
    Some(sel.child(button).into_any_element())
}

/// What the page of a server that wants a newer app says about it while there
/// is none to get.
fn update_answer(end: SessionEnd, cx: &App) -> Option<Key> {
    if end != SessionEnd::AppTooOld {
        return None;
    }
    let Some(updates) = Updates::global(cx) else {
        return Some(Key::UpdatesNone);
    };
    let u = updates.read(cx);
    match u.answer() {
        Answer::Checking => Some(Key::UpdatesChecking),
        Answer::Failed(_) if newer(u).is_none() => Some(Key::UpdatesFailed),
        Answer::Done if newer(u).is_none() => Some(Key::UpdatesUpToDate),
        _ => None,
    }
}

/// That line, drawn.
pub(super) fn answer_line(end: SessionEnd, cx: &App) -> Option<impl IntoElement + use<>> {
    let t = *Theme::of(cx);
    let key = update_answer(end, cx)?;
    let line = div()
        .debug_selector(move || format!("ended-{key:?}"))
        .text_center()
        .text_size(t.text.sm)
        .text_color(t.colors.text_muted)
        .child(Text::new(key).resolve());
    Some(line)
}
