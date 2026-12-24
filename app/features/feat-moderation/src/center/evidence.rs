//! The evidence of the open report: the messages it was made about, or why
//! they are not shown.

use gpui::InteractiveElement as _;
use gpui::{
    AnyElement, App, FontWeight, IntoElement, ParentElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::moderation::{EvidenceRow, EvidenceWithheld, ReportDetail};
use owncord_client::types::ChannelId;
use owncord_services::{Spot, member_picture};
use owncord_ui::{Avatar, ButtonKind, Key, Text, Theme, UserText};
use owncord_viewmodel::files;

use super::report_view::Cx;
use crate::center::ModerationCenter;
use crate::center::reports::ReportWrite;
use crate::parts::{button, hint, hint_key, written};

impl ModerationCenter {
    /// Whether the user has not agreed to see `channel`, or took it back.
    fn blocked(&self, channel: Option<ChannelId>, cx: &App) -> bool {
        channel
            .and_then(|id| self.models.read(cx).channel(self.session, id))
            .is_some_and(|c| c.nsfw && !c.nsfw_acknowledged)
    }

    pub(super) fn evidence(&self, r: &ReportDetail, busy: bool, cx: &mut Cx) -> AnyElement {
        let t = *Theme::of(cx);
        let stack = div()
            .debug_selector(|| "mod-evidence".into())
            .flex()
            .flex_col()
            .items_start()
            .gap(t.space.s2);
        let withheld = r.evidence_withheld.or_else(|| {
            (!r.evidence.is_empty() && self.blocked(r.channel_id, cx))
                .then_some(EvidenceWithheld::Consent)
        });
        match (withheld, r.channel_id) {
            (Some(EvidenceWithheld::Consent), Some(channel)) => {
                let agree = Self::on_use(cx, move |this, _, cx| {
                    this.send_report(ReportWrite::Agree(channel), cx);
                });
                return stack
                    .child(hint_key(Key::ModEvidenceConsent, cx))
                    .child(button(
                        "mod-evidence-agree",
                        ButtonKind::Secondary,
                        Key::ModEvidenceAgree,
                        None,
                        busy,
                        agree,
                    ))
                    .into_any_element();
            }
            (Some(_), _) => {
                return stack
                    .child(hint_key(Key::ModEvidenceUnavailable, cx))
                    .into_any_element();
            }
            (None, _) if r.evidence.is_empty() && r.evidence.skipped() == 0 => {
                return stack
                    .child(hint_key(Key::ModEvidenceNone, cx))
                    .into_any_element();
            }
            (None, _) => {}
        }
        let rows: Vec<_> = r
            .evidence
            .iter()
            .map(|e| self.evidence_row(e, cx))
            .collect();
        stack
            .child(div().w_full().flex().flex_col().children(rows))
            .when(r.evidence.skipped() > 0, |d| {
                d.child(
                    div()
                        .debug_selector(|| "mod-evidence-unread".into())
                        .child(hint_key(Key::ModEvidenceUnread, cx)),
                )
            })
            .child(hint_key(Key::ModEvidenceHint, cx))
            .into_any_element()
    }

    fn evidence_row(&self, e: &EvidenceRow, cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let reported = e.seq == 0;
        let names = self.names();
        let name = names.short(e.author_id, cx);
        let picture = e.author_id.and_then(|user| {
            let spot = Spot("mod-evidence", e.seq);
            member_picture(names.models.read(cx), names.session, user, spot, cx)
        });
        let files = e.attachments.iter().map(|f| {
            let kind = if f.mime.is_empty() { "?" } else { &f.mime };
            let line = Text::new(Key::ModEvidenceFile)
                .arg("name", UserText::new(f.filename.clone()).0)
                .arg("type", UserText::new(kind.to_owned()).0)
                .arg("size", files::size_text(f.size));
            hint(line.resolve(), cx)
        });
        let files: Vec<_> = files.collect();
        let seq = e.seq;
        div()
            .debug_selector(move || format!("mod-evidence-{seq}"))
            .flex()
            .gap(t.space.s2)
            .px(t.space.s2)
            .py(t.space.s1)
            .border_l_2()
            .border_color(if reported { c.accent } else { c.border })
            .when(reported, |d| d.bg(c.bg_active))
            .child(Avatar::new(name.clone(), px(24.)).picture(picture))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(t.space.s2)
                            .text_size(t.text.sm)
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c.text_normal)
                                    .child(name),
                            )
                            .when(reported, |d| {
                                d.child(
                                    div()
                                        .text_size(t.text.xs)
                                        .text_color(c.text_muted)
                                        .child(Text::new(Key::ModEvidenceReported).resolve()),
                                )
                            }),
                    )
                    .child(if e.content.is_empty() {
                        hint_key(Key::ModEvidenceNoText, cx)
                    } else {
                        written(UserText::new(e.content.clone()).0, cx)
                    })
                    .children(files),
            )
            .into_any_element()
    }
}
