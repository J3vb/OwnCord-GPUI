//! RichTextView draws every markup corpus case (the current client's own
//! parser cases, crates/owncord-text/tests/corpus) without panicking, with
//! and without resolution and with spoilers revealed: GPUI text runs must
//! cover each block's text exactly, or GPUI panics.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext,
    Window, div, px, size,
};
use owncord_client::types::Mentions;
use owncord_ui::{NoResolve, RichTextView};

const CASES: &str = include_str!("../../../crates/owncord-text/tests/corpus/cases.json");

struct Corpus {
    reveal: bool,
}

impl Render for Corpus {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let cases: Vec<String> = serde_json::from_str(CASES).unwrap();
        let revealed: Rc<HashSet<u32>> = Rc::new((0..64).collect());
        let all = Mentions {
            everyone: true,
            here: true,
            ..Mentions::default()
        };
        div()
            .w(px(480.))
            .flex()
            .flex_col()
            .children(cases.iter().enumerate().map(|(i, c)| {
                let rich = owncord_text::parse(c);
                let view =
                    RichTextView::new(("case", i), &rich, &all, &NoResolve).on_action(|_, _, _| {});
                if self.reveal {
                    view.revealed(Rc::clone(&revealed))
                } else {
                    view
                }
            }))
    }
}

#[gpui::test]
fn every_corpus_case_draws(cx: &mut TestAppContext) {
    owncord_ui::testing::init(cx);
    for reveal in [false, true] {
        let (_, _, vcx) =
            owncord_ui::testing::open_window(cx, size(px(520.), px(4000.)), |_, cx| {
                cx.new(|_| Corpus { reveal })
            });
        vcx.run_until_parked();
    }
}
