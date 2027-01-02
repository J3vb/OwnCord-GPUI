//! The certificate prompt (TLS-2 first use, TLS-5 change), with the look and
//! words of the current client's (J3vb/OwnCord `Client/src/styles/login.css`
//! `.cert-*`, `Client/src/i18n/connect.ts` `cert.*`) and what
//! `docs/design/UI-03.md` adds: the fingerprint in groups of four with a copy
//! button, an optional field that compares a pasted fingerprint, and for a
//! changed certificate a tick box that must be ticked before Accept. The
//! safe button (Cancel, Disconnect) has the focus.

use std::time::Instant;

use gpui::{
    AnyElement, App, ClipboardItem, Context, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};

use crate::confirm::OnChoice;
use crate::dialog::{self, SETTLE};
use crate::fonts::mono_font;
use crate::kit::{Button, ButtonKind, CheckBox, IconName, TextField, icon};
use crate::text::{Key, Text};
use crate::theme::Theme;

/// A certificate waiting for the user's decision (TLS-2, TLS-5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertPrompt {
    /// The server (`host:port`).
    pub host: SharedString,
    /// The presented certificate's fingerprint.
    pub fingerprint: SharedString,
    /// The pinned fingerprint it replaces, for a changed certificate.
    pub previous: Option<SharedString>,
}

/// Characters per fingerprint group.
pub const GROUP_LEN: usize = 4;
/// Groups per row (16 groups of a SHA-256 fingerprint make two rows).
pub const GROUPS_PER_ROW: usize = 8;

/// The fingerprint as shown: hex digits only, upper case, in groups of
/// [`GROUP_LEN`]. Colons and spaces in `fingerprint` are dropped.
pub fn fingerprint_groups(fingerprint: &str) -> Vec<SharedString> {
    let digits = normalize_fingerprint(fingerprint);
    let chars: Vec<char> = digits.chars().collect();
    chars
        .chunks(GROUP_LEN)
        .map(|c| SharedString::from(c.iter().collect::<String>()))
        .collect()
}

/// `s` without spaces and colons, upper case: the form two fingerprints
/// are compared in.
pub fn normalize_fingerprint(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && *c != ':')
        .flat_map(char::to_uppercase)
        .collect()
}

/// How a pasted fingerprint compares with the shown one: `None` while the
/// field is empty.
pub fn compare_fingerprint(shown: &str, pasted: &str) -> Option<bool> {
    let pasted = normalize_fingerprint(pasted);
    if pasted.is_empty() {
        return None;
    }
    Some(pasted == normalize_fingerprint(shown))
}

/// The prompt's card.
pub struct CertificateCard {
    prompt: CertPrompt,
    listed: Option<bool>,
    on_accept: OnChoice,
    on_reject: OnChoice,
    compare: TextField,
    checked: bool,
    copied: bool,
    safe_button: FocusHandle,
    opened: Instant,
    _subscription: Subscription,
}

impl CertificateCard {
    /// A card for `prompt`. `on_accept` runs once the user trusts it (for a
    /// change only with the box ticked), `on_reject` on Cancel, Disconnect
    /// and Close.
    pub fn new(
        prompt: CertPrompt,
        on_accept: OnChoice,
        on_reject: OnChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let compare = TextField::new(Text::new(Key::CertComparePlaceholder), false, window, cx);
        let subscription = compare.subscribe(window, cx, |_, _, _, cx| cx.notify());
        Self {
            prompt,
            listed: None,
            on_accept,
            on_reject,
            compare,
            checked: false,
            copied: false,
            safe_button: cx.focus_handle(),
            opened: cx.background_executor().now(),
            _subscription: subscription,
        }
    }

    /// Whether the public server list has this fingerprint for the server,
    /// `None` when it has none: a hint beside the question of a first use,
    /// which the user still answers.
    #[must_use]
    pub fn with_listed(mut self, listed: Option<bool>) -> Self {
        self.listed = listed.filter(|_| !self.is_change());
        self
    }

    /// What [`Self::with_listed`] said.
    pub fn listed(&self) -> Option<bool> {
        self.listed
    }

    /// The prompt shown.
    pub fn prompt(&self) -> &CertPrompt {
        &self.prompt
    }

    /// Whether the certificate changed since it was trusted (TLS-5).
    pub fn is_change(&self) -> bool {
        self.prompt.previous.is_some()
    }

    /// Whether Accept is enabled: always for a first use; for a change
    /// only once the tick box is ticked.
    pub fn can_accept(&self) -> bool {
        !self.is_change() || self.checked
    }

    /// Ticks or clears the "checked with the owner" box.
    pub fn set_checked(&mut self, checked: bool, cx: &mut Context<Self>) {
        if self.checked != checked {
            self.checked = checked;
            cx.notify();
        }
    }

    /// The safe button's focus handle.
    pub fn safe_button(&self) -> FocusHandle {
        self.safe_button.clone()
    }

    /// Whether the safe button has the focus.
    pub fn safe_button_focused(&self, window: &Window) -> bool {
        self.safe_button.is_focused(window)
    }

    /// Accept or Trust: does nothing until [`Self::can_accept`], nor for a key
    /// that was meant for the form underneath.
    pub fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open_for = (cx.background_executor().now()).saturating_duration_since(self.opened);
        if !self.can_accept() || open_for < SETTLE {
            return;
        }
        // After this update: the screen reads this card to check the tick.
        let f = OnChoice::clone(&self.on_accept);
        window.defer(cx, move |window, cx| f(window, cx));
    }

    /// Cancel, Disconnect or Close.
    pub fn reject(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        OnChoice::clone(&self.on_reject)(window, cx);
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(
            self.prompt.fingerprint.to_string(),
        ));
        self.copied = true;
        cx.notify();
    }

    /// The title with Close, the warning sign and what is asked.
    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let (title, heading, description) = if self.is_change() {
            (
                Key::CertMismatchTitle,
                Key::CertMismatchHeading,
                Key::CertMismatchDescription,
            )
        } else {
            (
                Key::CertFirstUseTitle,
                Key::CertFirstUseHeading,
                Key::CertFirstUseDescription,
            )
        };
        let me = cx.entity().downgrade();
        let close = Button::icon("cert-close", IconName::X, Text::new(Key::Close)).on_click(
            move |window, cx| {
                me.update(cx, |c, cx| c.reject(window, cx)).ok();
            },
        );
        let top = div()
            .flex()
            .items_start()
            .justify_between()
            .gap(t.space.s3)
            .child(dialog::title(&t, Text::new(title)))
            .child(close);
        let sign = div()
            .mx_auto()
            .mb(t.space.s4)
            .size(px(64.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(t.colors.yellow.opacity(0.12))
            .child(
                icon(IconName::TriangleAlert)
                    .size(px(32.))
                    .text_color(t.colors.text_warning),
            );
        let said = |key| {
            div()
                .mb(t.space.s5)
                .text_center()
                .text_size(t.text.sm)
                .text_color(t.colors.text_muted)
                .child(Text::new(key).resolve())
        };
        let listed = self.listed.map(|same| {
            if same {
                Key::CertListed
            } else {
                Key::CertNotListed
            }
        });
        div()
            .flex()
            .flex_col()
            .child(top)
            .child(sign)
            .child(
                div()
                    .mb(t.space.s2)
                    .text_center()
                    .text_size(t.text.xl)
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.colors.header_primary)
                    .child(Text::new(heading).resolve()),
            )
            .child(said(description))
            .children(listed.map(|key| said(key).debug_selector(|| "cert-listed".into())))
    }

    /// The host with a copy button, then the fingerprints.
    fn details(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let me = cx.entity().downgrade();
        let copy_label = if self.copied {
            Key::CertCopied
        } else {
            Key::CertCopy
        };
        let copy = Button::new("cert-copy", ButtonKind::Ghost, Text::new(copy_label)).on_click(
            move |_, cx| {
                me.update(cx, |c, cx| c.copy(cx)).ok();
            },
        );
        let host = div()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .child(
                div()
                    .w(px(90.))
                    .flex_none()
                    .text_color(t.colors.text_faint)
                    .child(Text::new(Key::CertHost).resolve()),
            )
            // All of it: the end says who owns the name.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_family(mono_font())
                    .text_color(t.colors.text_normal)
                    .child(crate::streamer::cover(self.prompt.host.clone(), cx)),
            )
            .child(copy);
        let previous = (self.prompt.previous.clone())
            .map(|p| Self::fingerprint_block(Key::CertPrevious, &p, cx));
        let current_label = if self.is_change() {
            Key::CertCurrent
        } else {
            Key::CertFingerprint
        };
        div()
            .px(t.space.s4)
            .py(t.space.s3)
            .rounded(t.radius.sm)
            .bg(t.colors.bg_tertiary)
            .text_size(t.text.xs)
            .child(host)
            .children(previous)
            .child(Self::fingerprint_block(
                current_label,
                &self.prompt.fingerprint,
                cx,
            ))
    }

    fn fingerprint_block(label: Key, fingerprint: &str, cx: &App) -> AnyElement {
        let t = Theme::of(cx);
        let groups = fingerprint_groups(fingerprint);
        let rows = groups.chunks(GROUPS_PER_ROW).map(|row| {
            div()
                .flex()
                .gap(t.space.s1)
                .children(row.iter().map(|g| div().w(px(40.)).child(g.clone())))
        });
        div()
            .mt(t.space.s2)
            .child(
                div()
                    .mb(t.space.s1)
                    .text_color(t.colors.text_faint)
                    .child(Text::new(label).resolve()),
            )
            .child(
                div()
                    .font_family(mono_font())
                    .text_size(t.text.sm)
                    .text_color(t.colors.text_warning)
                    .flex()
                    .flex_col()
                    .gap(t.space.s1)
                    .children(rows),
            )
            .into_any_element()
    }

    fn compare_block(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let result = compare_fingerprint(&self.prompt.fingerprint, &self.compare.value(cx));
        div()
            .mt(t.space.s4)
            .child(
                dialog::field_label(&t, Key::CertCompareLabel, None)
                    .mb(t.space.s1)
                    .text_color(t.colors.text_faint),
            )
            .child(
                div()
                    .font_family(mono_font())
                    .child(self.compare.render("cert-compare".into())),
            )
            .when_some(result, move |d, matches| {
                let (glyph, color, key) = if matches {
                    (
                        IconName::CircleCheck,
                        t.colors.text_positive,
                        Key::CertCompareMatch,
                    )
                } else {
                    (
                        IconName::CircleX,
                        t.colors.text_danger,
                        Key::CertCompareMismatch,
                    )
                };
                d.child(
                    div()
                        .id("cert-compare-result")
                        .mt(t.space.s1)
                        .flex()
                        .items_center()
                        .gap(t.space.s1)
                        .text_size(t.text.sm)
                        .text_color(color)
                        .child(icon(glyph).size(px(16.)))
                        .child(Text::new(key).resolve()),
                )
            })
    }

    fn buttons(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        let (safe, accept) = if self.is_change() {
            (Key::CertReject, Key::CertMismatchAccept)
        } else {
            (Key::Cancel, Key::CertFirstUseAccept)
        };
        let (me, me2) = (cx.entity().downgrade(), cx.entity().downgrade());
        dialog::footer(t)
            .child(
                Button::new("cert-reject", ButtonKind::Ghost, Text::new(safe))
                    .label_color(t.colors.text_muted)
                    .track_focus(&self.safe_button)
                    .on_click(move |window, cx| {
                        me.update(cx, |c, cx| c.reject(window, cx)).ok();
                    }),
            )
            .child(
                Button::new("cert-accept", ButtonKind::Danger, Text::new(accept))
                    .disabled(!self.can_accept())
                    .on_click(move |window, cx| {
                        me2.update(cx, |c, cx| c.accept(window, cx)).ok();
                    }),
            )
    }
}

impl Render for CertificateCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let change = self.is_change();
        let checked = self.checked;
        let me_tick = cx.entity().downgrade();
        dialog::card(&t)
            .id("cert-card")
            .child(self.header(cx))
            .child(self.details(cx))
            .child(self.compare_block(cx))
            .when(change, |d| {
                d.child(
                    div().mt(t.space.s4).child(
                        CheckBox::new("cert-checked", Text::new(Key::CertCheckedWithOwner))
                            .checked(checked)
                            .on_change(move |value, _, cx| {
                                me_tick.update(cx, |c, cx| c.set_checked(value, cx)).ok();
                            }),
                    ),
                )
            })
            .child(self.buttons(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sha256_fingerprint_shows_as_sixteen_groups_in_two_rows() {
        let fp = (0u8..32)
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(":");
        let groups = fingerprint_groups(&fp);
        assert_eq!(groups.len(), 16);
        assert_eq!(groups.chunks(GROUPS_PER_ROW).count(), 2);
        assert_eq!(groups[0].as_ref(), "0001");
        assert_eq!(groups[15].as_ref(), "1E1F");
    }

    #[test]
    fn the_compare_ignores_spaces_colons_and_case_and_nothing_else() {
        let shown = "ab:cd:ef:01";
        assert_eq!(compare_fingerprint(shown, ""), None);
        assert_eq!(compare_fingerprint(shown, "  "), None);
        assert_eq!(compare_fingerprint(shown, "ABCD EF01"), Some(true));
        assert_eq!(compare_fingerprint(shown, "abcdef01"), Some(true));
        assert_eq!(compare_fingerprint(shown, "AB:CD:EF:0"), Some(false));
        assert_eq!(compare_fingerprint(shown, "AB-CD-EF-01"), Some(false));
    }
}
