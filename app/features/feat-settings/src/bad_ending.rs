//! The card in the corner after a run that ended badly (UI-129): what
//! happened and when, and a way to save a report. It stays until the user
//! closes it, and never takes the focus.

use gpui::{
    App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px,
};
use owncord_client::last_run::{Ending, LastRun};
use owncord_services::SupportDesk;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, time_text};
use owncord_viewmodel::{TimeFormats, TimeZone, ViewModels, local_time, today};

/// The card; draws nothing while there is no news.
pub struct BadEnding {
    models: Entity<ViewModels>,
    _changes: Option<Subscription>,
}

const fn what(last: &LastRun) -> Key {
    match last.ending {
        Ending::Froze => Key::LastRunFroze,
        Ending::OutOfMemory => Key::LastRunMemory,
        Ending::Crashed | Ending::Unknown => Key::LastRunCrashed,
    }
}

fn when(last: &LastRun, times: &TimeFormats, tz: &TimeZone) -> SharedString {
    local_time(last.seen_ms / 1_000, tz)
        .map(|at| time_text(times.time_label(at, today(tz))))
        .unwrap_or_default()
}

/// The line about the last run in the settings, when it ended badly.
pub(crate) fn line(times: &TimeFormats, tz: &TimeZone, cx: &App) -> Option<SharedString> {
    let desk = SupportDesk::get(cx)?.read(cx);
    let last = desk.bad_ending()?;
    let line = Text::new(Key::LastRunLine)
        .arg("what", Text::new(what(last)).resolve())
        .arg("time", when(last, times, tz));
    Some(line.resolve())
}

impl BadEnding {
    /// The card over the app's desk.
    pub fn start(models: Entity<ViewModels>, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            models,
            _changes: follow(cx),
        })
    }
}

/// Whether the card shows. The other ones in that corner wait for it, and
/// follow it with [`follow`].
pub(crate) fn shows(cx: &App) -> bool {
    SupportDesk::get(cx).is_some_and(|d| d.read(cx).notice().is_some())
}

/// Draws `T` again when the card comes or goes.
pub(crate) fn follow<T: 'static>(cx: &mut Context<T>) -> Option<Subscription> {
    SupportDesk::get(cx).map(|d| cx.observe(&d, |_, _, cx| cx.notify()))
}

fn dismiss(cx: &mut App) {
    if let Some(desk) = SupportDesk::get(cx) {
        desk.update(cx, SupportDesk::dismiss);
    }
}

fn save(cx: &mut App) {
    if let Some(desk) = SupportDesk::get(cx) {
        desk.update(cx, |d, cx| d.save(&[], cx));
    }
}

impl Render for BadEnding {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let desk = SupportDesk::get(cx);
        let desk = desk.as_ref().map(|d| d.read(cx));
        let Some((last, saving)) = desk.and_then(|d| Some((d.notice()?, d.saving()))) else {
            return div();
        };
        let models = self.models.read(cx);
        let time = when(last, models.times.read(cx), models.tz());
        let title = Text::new(what(last)).resolve();
        // Over the message box, or lower where there is none.
        let chat = models.servers.read(cx).active().is_some();
        let bottom = if chat { px(88.) } else { px(24.) };
        let button = |id: &'static str, button: Button| {
            div()
                .flex_none()
                .debug_selector(move || id.into())
                .child(button.small())
        };
        let says = if saving {
            Key::HelpSaving
        } else {
            Key::HelpSave
        };
        div().absolute().bottom(bottom).right(px(24.)).child(
            div()
                .debug_selector(|| "bad-ending".into())
                .occlude()
                .w(px(360.))
                .max_w_full()
                .flex()
                .rounded(t.radius.sm)
                .border_1()
                .border_color(c.border_strong)
                .bg(c.bg_secondary)
                .shadow_lg()
                .overflow_hidden()
                .child(owncord_ui::toast::above_here())
                .child(div().flex_none().w(px(3.)).bg(c.text_warning))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(14.))
                        .py(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .text_size(t.text.sm)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    icon(IconName::TriangleAlert)
                                        .size(px(18.))
                                        .text_color(c.text_warning),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(c.text_normal)
                                        .child(title),
                                )
                                .child(button(
                                    "bad-ending-close",
                                    Button::icon(
                                        "bad-ending-close",
                                        IconName::X,
                                        Text::new(Key::LastRunDismiss),
                                    )
                                    .on_click(|_, cx| dismiss(cx)),
                                )),
                        )
                        .child(
                            div()
                                .text_color(c.text_muted)
                                .child(Text::new(Key::LastRunNotice).arg("time", time).resolve()),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(button(
                                    "bad-ending-save",
                                    Button::new(
                                        "bad-ending-save",
                                        ButtonKind::Primary,
                                        Text::new(says),
                                    )
                                    .on_click(|_, cx| save(cx)),
                                ))
                                .child(button(
                                    "bad-ending-dismiss",
                                    Button::new(
                                        "bad-ending-dismiss",
                                        ButtonKind::Secondary,
                                        Text::new(Key::LastRunDismiss),
                                    )
                                    .on_click(|_, cx| dismiss(cx)),
                                )),
                        ),
                ),
        )
    }
}
