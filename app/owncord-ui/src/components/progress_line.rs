//! A thin line of how far something is, with the time gone and the whole time
//! under it.
//!
//! The look follows J3vb/OwnCord (AGPL-3.0):
//! `Client/src/styles/app/profiles-status.css` (`.upp-listening-bar`,
//! `.upp-listening-time`).

use gpui::{
    App, Empty, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Styled as _,
    Window, div, px, relative,
};
use owncord_viewmodel::time::clock;

use crate::theme::Theme;

/// The line and its times. It shows nothing when the whole time is not known.
#[derive(IntoElement)]
pub struct ProgressLine {
    gone_ms: u64,
    whole_ms: u64,
}

impl ProgressLine {
    /// `gone_ms` of `whole_ms`. A start in the future counts as nothing gone,
    /// and what is gone never passes the end.
    pub fn new(gone_ms: i64, whole_ms: u64) -> Self {
        let gone_ms = u64::try_from(gone_ms).unwrap_or(0).min(whole_ms);
        Self { gone_ms, whole_ms }
    }

    fn words(&self) -> String {
        let (gone, whole) = (clock(self.gone_ms / 1000), clock(self.whole_ms / 1000));
        format!("{gone} / {whole}")
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "a share of a width, not a count"
    )]
    fn share(&self) -> f32 {
        if self.whole_ms == 0 {
            0.
        } else {
            self.gone_ms as f32 / self.whole_ms as f32
        }
    }
}

impl RenderOnce for ProgressLine {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.whole_ms == 0 {
            return Empty.into_any_element();
        }
        let t = Theme::of(cx);
        let c = t.colors;
        div()
            .debug_selector(|| "progress-line".into())
            .flex()
            .flex_col()
            .child(
                div()
                    .mt(px(6.))
                    .h(px(4.))
                    .rounded(px(2.))
                    .overflow_hidden()
                    .bg(c.border_control)
                    .child(
                        div()
                            .debug_selector(|| "progress-fill".into())
                            .h_full()
                            .w(relative(self.share()))
                            .bg(c.accent),
                    ),
            )
            .child(
                div()
                    .mt(px(2.))
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(self.words()),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_says_the_time_gone_and_the_whole_time() {
        let line = ProgressLine::new(65_400, 185_000);
        assert_eq!(line.words(), "1:05 / 3:05");
        assert!((line.share() - 65_400. / 185_000.).abs() < 1e-6);
        assert_eq!(
            ProgressLine::new(3_723_000, 7_200_000).words(),
            "1:02:03 / 2:00:00"
        );
    }

    #[test]
    fn it_stays_between_the_start_and_the_end() {
        let early = ProgressLine::new(-5_000, 60_000);
        assert_eq!((early.words().as_str(), early.share()), ("0:00 / 1:00", 0.));
        let late = ProgressLine::new(90_000, 60_000);
        assert_eq!((late.words().as_str(), late.share()), ("1:00 / 1:00", 1.));
        assert_eq!(ProgressLine::new(10, 0).share(), 0.);
    }
}
