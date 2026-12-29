//! How long the poll runs, and whether a voter may pick several answers.

use gpui::{Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div};
use owncord_client::types::POLL_HOURS;
use owncord_ui::kit::MenuItem;
use owncord_ui::{Button, ButtonKind, CheckBox, Key, Text, Theme};

use super::CreatePollDialog;

/// "4 hours", "3 days", "1 week".
pub(super) fn duration(hours: u32) -> Text {
    let n = |key, n: u32| Text::new(key).arg("n", n.to_string());
    match hours {
        1 => Text::new(Key::PollHourOne),
        168 => Text::new(Key::PollWeek),
        h if h > 24 && h % 24 == 0 => n(Key::PollDays, h / 24),
        h => n(Key::PollHours, h),
    }
}

impl CreatePollDialog {
    /// How long it runs, and whether a voter may pick several.
    pub(super) fn options(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let (me, multi) = (cx.entity().downgrade(), cx.entity().downgrade());
        let now = self.hours;
        let hours = Button::new("poll-hours", ButtonKind::Secondary, duration(now))
            .caret()
            .disabled(self.busy)
            .with_menu_from(move |_| {
                let item = |hours: u32| {
                    let me = me.clone();
                    MenuItem::new(duration(hours), move |_, cx| {
                        drop(me.update(cx, |d, cx| {
                            d.hours = hours;
                            d.changed(cx);
                        }));
                    })
                    .picked(hours == now)
                };
                POLL_HOURS.into_iter().map(item).collect()
            });
        div()
            .mt(t.space.s4)
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .text_size(t.text.sm)
                    .child(Text::new(Key::PollDuration).resolve())
                    .child(div().debug_selector(|| "poll-hours".into()).child(hours)),
            )
            .child(
                div().debug_selector(|| "poll-multi".into()).child(
                    CheckBox::new("poll-multi", Text::new(Key::PollMulti))
                        .checked(self.multi)
                        .on_change(move |on, _, cx| {
                            drop(multi.update(cx, |d, cx| {
                                if !d.busy {
                                    d.multi = on;
                                    d.changed(cx);
                                }
                            }));
                        }),
                ),
            )
    }
}
