//! How the security part of the Account tab is drawn (UI-41).

use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _, canvas,
    div, prelude::FluentBuilder as _, px,
};
use owncord_client::account::{ApiToken, SignedInDevice};
use owncord_client::types::ExposeSecret as _;
use owncord_client::username_input::MAX_USERNAME_CHARS;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{
    Button, ButtonKind, CheckBox, Key, Text, TextField, Theme, UserText, device_text, streamer,
    time_text,
};
use owncord_viewmodel::{device_label, server_time_label};

use super::{AccountPage, Copy, Form, Row, Setup, grouped};
use crate::kept_secret::code_box;
use crate::pages::{section, section_with};
use crate::privacy::Load;
use crate::profile::counter;
use crate::search::marked;

/// Widest a form's fields get (the 41A drawing).
const FIELD_WIDTH: f32 = 360.;
/// The width of a row's icon and the space after it: forms line up with
/// the row's title.
const INDENT: f32 = 26.;

/// Space kept around a row that is scrolled into view.
const REVEAL_MARGIN: f32 = 12.;

/// How safe a row's state is, as its icon.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Ok,
    Warn,
    Unknown,
}

/// One row of the Security list.
struct Line {
    row: Row,
    title: Key,
    state: State,
    result: SharedString,
    /// The button's label while the form is closed.
    action: Key,
    /// The next recommended step gets the accent.
    next: bool,
}

impl Line {
    fn add_phone() -> Self {
        Self {
            row: Row::Phone,
            title: Key::AddPhone,
            state: State::Unknown,
            result: SharedString::default(),
            action: Key::AddPhone,
            next: false,
        }
    }
}

type Cx<'a> = Context<'a, AccountPage>;

fn name_of(row: Row) -> &'static str {
    match row {
        Row::Name => "name",
        Row::TwoFactor => "two-factor",
        Row::Kit => "kit",
        Row::Password => "password",
        Row::Devices => "devices",
        Row::Phone => "phone",
        Row::Delete => "delete",
    }
}

fn text(key: Key) -> SharedString {
    Text::new(key).resolve()
}

/// A small word beside a name.
fn badge(key: Key, color: gpui::Hsla, cx: &Cx) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .px(px(6.))
        .rounded(t.radius.sm)
        .bg(t.colors.bg_active)
        .text_size(t.text.xxs)
        .text_color(color)
        .child(text(key))
}

/// A line of muted text.
fn note(key: Key, cx: &Cx) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .text_size(t.text.xs)
        .text_color(t.colors.text_muted)
        .child(marked(text(key), cx))
        .into_any_element()
}

/// A column of a form's parts.
fn column(parts: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(10.))
        .children(parts)
        .into_any_element()
}

/// How far to move a page showing `view` so `row` is in sight: its end when
/// it fits, else its start. Zero when all of it shows.
fn shift(view: Bounds<Pixels>, row: Bounds<Pixels>) -> Pixels {
    let margin = px(REVEAL_MARGIN);
    let above = view.top() + margin - row.top();
    let below = row.bottom() + margin - view.bottom();
    if below > px(0.) {
        // Never past the row's start.
        (-below).max(above.min(px(0.)))
    } else {
        above.max(px(0.))
    }
}

impl AccountPage {
    /// Whether the devices list may open by itself: a form that the user
    /// typed in stays until it is closed.
    pub(crate) fn may_review_devices(&self) -> bool {
        let in_the_way = !matches!(self.form, None | Some(Form::Devices { .. }));
        !self.locked() && !(self.typed && in_the_way)
    }

    /// `el`, brought into view when it is the row to reveal: a form that
    /// opens at the end of the page would grow out of sight.
    fn revealed(&self, row: Row, el: gpui::Div) -> AnyElement {
        let (scroll, reveal) = (self.scroll.clone(), Rc::clone(&self.reveal));
        el.relative()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        if reveal.get() != Some(row) {
                            return;
                        }
                        reveal.set(None);
                        let by = shift(scroll.bounds(), bounds);
                        if by != px(0.) {
                            let mut offset = scroll.offset();
                            offset.y += by;
                            scroll.set_offset(offset);
                            window.defer(cx, |window, _| window.refresh());
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element()
    }

    /// The username row, for the Profile section.
    pub(crate) fn username_row(&self, cx: &mut Cx) -> AnyElement {
        let name = self.own_name(cx);
        let t = *Theme::of(cx);
        let c = t.colors;
        let el = div()
            .py(px(8.))
            .flex()
            .flex_col()
            .child(
                div()
                    .min_h(px(28.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(marked(text(Key::UsernameLabel), cx)),
                    )
                    .child(
                        div()
                            .debug_selector(|| "account-username".into())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(t.text.sm)
                            .text_color(c.text_muted)
                            .child(UserText::new(name).0),
                    )
                    .child(self.row_button(Row::Name, Key::AccountNameEdit, false, cx)),
            )
            .children(self.under(Row::Name, px(0.), cx));
        self.revealed(Row::Name, el)
    }

    /// The Security list and the danger zone.
    pub(crate) fn sections(&self, cx: &mut Cx) -> Vec<AnyElement> {
        if self.api.is_none() {
            return Vec::new();
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        if (self.session).is_some_and(|s| self.others_stay.contains(&s)) {
            rows.push(
                self.message(Key::AccountSecurityOthersStay, "account-others-stay", cx)
                    .py(px(8.))
                    .text_color(Theme::of(cx).colors.text_warning)
                    .into_any_element(),
            );
        }
        let lines = self.lines(cx);
        rows.extend(lines.into_iter().map(|line| self.security_row(line, cx)));
        vec![
            section_with(Key::AccountSecurityHeading, self.pill(cx), rows, cx),
            section(Key::AccountDeleteHeading, [self.danger_row(cx)], cx),
        ]
    }

    /// The rows, top to bottom; what the server does not offer is left out.
    fn lines(&self, cx: &Cx) -> Vec<Line> {
        let mut lines = Vec::new();
        let unknown = |failed: bool| {
            if failed {
                (State::Warn, text(Key::AccountSecurityLoadFailed))
            } else {
                (State::Unknown, text(Key::AccountSecurityLoading))
            }
        };
        let mut next = true;
        let (mut state, mut action) = (unknown(false), Key::AccountTwoFactorManage);
        let mut first = false;
        match self.two_factor {
            Load::Ready(true) => state = (State::Ok, text(Key::AccountTwoFactorOn)),
            Load::Ready(false) => {
                state = (State::Warn, text(Key::AccountTwoFactorOff));
                action = Key::AccountTwoFactorEnable;
                first = std::mem::take(&mut next);
            }
            Load::Failed => (state, action) = (unknown(true), Key::PrivacyRetry),
            _ => next = false,
        }
        if self.two_factor != Load::Unavailable {
            lines.push(Line {
                row: Row::TwoFactor,
                title: Key::AccountTwoFactorTitle,
                state: state.0,
                result: state.1,
                action,
                next: first,
            });
        }
        let kit = match &self.kit {
            Load::Unavailable => None,
            Load::Failed => Some((unknown(true), Key::PrivacyRetry, false)),
            Load::Ready(kit) if kit.enrolled => Some((
                (State::Ok, text(Key::AccountKitReady)),
                Key::AccountKitReplace,
                false,
            )),
            Load::Ready(kit) => {
                let why = if kit.used_at.is_some() {
                    Key::AccountKitUsed
                } else {
                    Key::AccountKitMissing
                };
                Some(((State::Warn, text(why)), Key::AccountKitCreate, next))
            }
            Load::Idle | Load::Loading => Some((unknown(false), Key::AccountKitCreate, false)),
        };
        if let Some(((state, result), action, next)) = kit {
            lines.push(Line {
                row: Row::Kit,
                title: Key::AccountKitTitle,
                state,
                result,
                action,
                next,
            });
        }
        lines.push(Line {
            row: Row::Password,
            title: Key::AccountPasswordTitle,
            state: State::Ok,
            result: text(Key::AccountPasswordSet),
            action: Key::AccountPasswordChange,
            next: false,
        });
        let (state, result) = match &self.devices {
            Load::Ready(list) if list.len() == 1 => (State::Ok, text(Key::AccountSignedInOne)),
            Load::Ready(list) => (
                State::Ok,
                Text::new(Key::AccountSignedInCount)
                    .arg("count", list.len().to_string())
                    .resolve(),
            ),
            Load::Failed | Load::Unavailable => (State::Warn, text(Key::AccountSignedInFailed)),
            _ => unknown(false),
        };
        let new = self.new_devices(cx).len();
        let (state, result) = match new {
            0 => (state, result),
            1 => (State::Warn, text(Key::AccountSignedInNewOne)),
            n => (
                State::Warn,
                Text::new(Key::AccountSignedInNewCount)
                    .arg("count", n.to_string())
                    .resolve(),
            ),
        };
        lines.push(Line {
            row: Row::Devices,
            title: Key::AccountSignedInTitle,
            state,
            result,
            action: Key::AccountTwoFactorManage,
            next: false,
        });
        lines.extend(self.phones.as_ref().map(|_| Line::add_phone()));
        lines
    }

    /// "2 recommended steps" or "All set", once it is known.
    fn pill(&self, cx: &Cx) -> Option<AnyElement> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let steps = self.steps()?;
        let (glyph, color, label) = match steps {
            0 => (
                IconName::CircleCheck,
                c.text_positive,
                text(Key::AccountSecurityAllSet),
            ),
            1 => (
                IconName::TriangleAlert,
                c.text_warning,
                text(Key::AccountSecurityStep),
            ),
            n => (
                IconName::TriangleAlert,
                c.text_warning,
                Text::new(Key::AccountSecuritySteps)
                    .arg("count", n.to_string())
                    .resolve(),
            ),
        };
        Some(
            div()
                .debug_selector(|| "account-steps".into())
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(8.))
                .py(px(2.))
                .rounded_full()
                .border_1()
                .border_color(color)
                .text_size(t.text.xs)
                .font_weight(FontWeight::NORMAL)
                .text_color(c.text_normal)
                .child(icon(glyph).size(px(13.)).text_color(color))
                .child(label)
                .into_any_element(),
        )
    }

    fn row_button(&self, row: Row, action: Key, primary: bool, cx: &mut Cx) -> AnyElement {
        let open = self.open_row() == Some(row);
        let (label, kind) = match (open, primary, row) {
            (true, ..) => (Key::AccountSecurityClose, ButtonKind::Secondary),
            (_, true, _) => (action, ButtonKind::Primary),
            (.., Row::Delete) => (action, ButtonKind::Danger),
            _ => (action, ButtonKind::Secondary),
        };
        let id = SharedString::from(format!("account-{}", name_of(row)));
        let sel = id.to_string();
        let me = cx.entity().downgrade();
        let loading = match row {
            Row::TwoFactor => matches!(self.two_factor, Load::Idle | Load::Loading),
            Row::Kit => matches!(self.kit, Load::Idle | Load::Loading),
            _ => false,
        };
        div()
            .flex_none()
            .debug_selector(move || sel.clone())
            .child(
                Button::new(id, kind, Text::new(label))
                    .small()
                    .track_focus(self.row_handle(row))
                    .disabled(self.row_waits(row) || loading)
                    .on_click(move |window, cx| {
                        me.update(cx, |this, cx| this.press(row, window, cx)).ok();
                    }),
            )
            .into_any_element()
    }

    fn security_row(&self, line: Line, cx: &mut Cx) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (glyph, color) = match line.state {
            _ if line.row == Row::Phone => (IconName::Smartphone, c.text_muted),
            State::Ok => (IconName::CircleCheck, c.text_positive),
            State::Warn => (IconName::TriangleAlert, c.text_warning),
            State::Unknown => (IconName::CircleCheck, c.text_faint),
        };
        let name = name_of(line.row);
        let el = div()
            .py(px(8.))
            .flex()
            .flex_col()
            .child(
                div()
                    .min_h(px(28.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .child(icon(glyph).size(px(16.)).text_color(color))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .flex()
                            .flex_wrap()
                            .items_baseline()
                            .gap_x(px(10.))
                            .text_size(t.text.sm)
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(c.text_normal)
                                    .child(marked(text(line.title), cx)),
                            )
                            .child(
                                div()
                                    .debug_selector(move || format!("account-{name}-state"))
                                    .min_w_0()
                                    .text_color(c.text_muted)
                                    .child(line.result),
                            ),
                    )
                    .child(self.row_button(line.row, line.action, line.next, cx)),
            )
            .children(self.under(line.row, px(INDENT), cx));
        self.revealed(line.row, el)
    }

    fn danger_row(&self, cx: &mut Cx) -> AnyElement {
        let button = self.row_button(Row::Delete, Key::AccountDeleteTitle, false, cx);
        let el = div()
            .py(px(8.))
            .flex()
            .flex_col()
            .child(
                div()
                    .min_h(px(28.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(note(Key::AccountDeleteAbout, cx)),
                    )
                    .child(button),
            )
            .children(self.under(Row::Delete, px(0.), cx));
        self.revealed(Row::Delete, el)
    }

    /// What shows under `row`: its open form, or the line that says it is
    /// done.
    fn under(&self, row: Row, indent: Pixels, cx: &mut Cx) -> Option<AnyElement> {
        let c = Theme::of(cx).colors;
        let form = (self.form.as_ref())
            .filter(|f| f.row() == row)
            .map(|f| self.form(f, cx));
        let done = self.done.filter(|(r, _)| *r == row).map(|(_, line)| {
            self.message(line, "account-done", cx)
                .text_color(c.text_positive)
                .into_any_element()
        });
        if form.is_none() && done.is_none() {
            return None;
        }
        Some(
            div()
                .pl(indent)
                .pt(px(8.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .children(form)
                .children(done)
                .into_any_element(),
        )
    }

    fn message(&self, line: Key, name: &'static str, cx: &Cx) -> gpui::Div {
        div()
            .debug_selector(move || name.into())
            .text_size(Theme::of(cx).text.sm)
            .child(text(line))
    }

    /// Why the open form was refused.
    fn why(&self, cx: &Cx) -> Option<AnyElement> {
        let c = Theme::of(cx).colors;
        self.problem.map(|line| {
            self.message(line, "account-problem", cx)
                .text_color(c.text_danger)
                .into_any_element()
        })
    }

    fn field(&self, label: Key, field: &TextField, name: &'static str, cx: &Cx) -> AnyElement {
        let t = Theme::of(cx);
        div()
            .w_full()
            .max_w(px(FIELD_WIDTH))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .text_size(t.text.sm)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text(label)),
            )
            .child(
                div()
                    .debug_selector(move || name.into())
                    .child(field.render(name.into())),
            )
            .into_any_element()
    }

    /// A form's buttons: the one that sends it, then `Cancel` when there is
    /// a step to go back to.
    fn send_row(&self, label: Key, kind: ButtonKind, cancel: bool, cx: &mut Cx) -> AnyElement {
        let me = cx.entity().downgrade();
        let send = Button::new("account-send", kind, Text::new(label))
            .loading(self.busy)
            .disabled(self.busy)
            .on_click(move |window, cx| {
                me.update(cx, |this, cx| this.submit(window, cx)).ok();
            });
        let me = cx.entity().downgrade();
        let back = cancel.then(|| {
            let back = Button::new(
                "account-back",
                ButtonKind::Secondary,
                Text::new(Key::Cancel),
            )
            .disabled(self.busy)
            .on_click(move |window, cx| {
                me.update(cx, |this, cx| this.back(window, cx)).ok();
            });
            div().debug_selector(|| "account-back".into()).child(back)
        });
        div()
            .flex()
            .gap(px(8.))
            .child(div().debug_selector(|| "account-send".into()).child(send))
            .children(back)
            .into_any_element()
    }

    /// A form that asks for the password only.
    fn password_form(
        &self,
        about: Key,
        send: Key,
        kind: ButtonKind,
        cancel: bool,
        cx: &mut Cx,
    ) -> AnyElement {
        let mut parts = vec![
            note(about, cx),
            self.field(
                Key::AccountSecurityOwnPassword,
                &self.password,
                "account-field-password",
                cx,
            ),
        ];
        parts.extend(self.why(cx));
        parts.push(self.send_row(send, kind, cancel, cx));
        column(parts)
    }

    fn form(&self, form: &Form, cx: &mut Cx) -> AnyElement {
        match form {
            Form::Name => self.name_form(cx),
            Form::TotpStart => self.password_form(
                Key::AccountTwoFactorAbout,
                Key::AccountTwoFactorEnable,
                ButtonKind::Primary,
                false,
                cx,
            ),
            Form::TotpSetup(setup) => self.setup_form(setup, cx),
            Form::TotpManage => self.manage_form(cx),
            Form::TotpOff => self.password_form(
                Key::AccountTwoFactorProtected,
                Key::AccountTwoFactorDisable,
                ButtonKind::Danger,
                true,
                cx,
            ),
            Form::NewCodes => self.password_form(
                Key::AccountCodesAbout,
                Key::AccountCodesNew,
                ButtonKind::Primary,
                true,
                cx,
            ),
            Form::Codes(codes) => self.shown_once(
                Key::AccountCodesSave,
                codes.expose_secret(),
                Key::AccountTwoFactorCopyCodes,
                cx,
            ),
            Form::KitStart => {
                let send = match &self.kit {
                    Load::Ready(kit) if kit.enrolled => Key::AccountKitReplace,
                    _ => Key::AccountKitCreate,
                };
                self.password_form(Key::AccountKitAbout, send, ButtonKind::Primary, false, cx)
            }
            Form::KitSecret(secret) => self.shown_once(
                Key::AccountKitSave,
                secret.expose_secret(),
                Key::AccountKitCopy,
                cx,
            ),
            Form::Password => self.new_password_form(cx),
            Form::Devices { end_all } => self.devices_form(*end_all, cx),
            Form::AddPhone(form) => form.clone().into_any_element(),
            Form::Delete => self.password_form(
                Key::AccountDeleteWarning,
                Key::AccountDeleteConfirm,
                ButtonKind::Danger,
                false,
                cx,
            ),
        }
    }

    fn name_form(&self, cx: &mut Cx) -> AnyElement {
        let t = *Theme::of(cx);
        let used = self.name.value(cx).chars().count();
        let hint = div()
            .w_full()
            .max_w(px(FIELD_WIDTH))
            .flex()
            .justify_between()
            .gap(px(8.))
            .text_size(t.text.xs)
            .text_color(t.colors.text_muted)
            .child(text(Key::AccountNameHint))
            .child(
                div()
                    .flex_none()
                    .child(counter(used, MAX_USERNAME_CHARS).resolve()),
            )
            .into_any_element();
        let mut parts = vec![
            self.field(Key::AccountNameNew, &self.name, "account-field-name", cx),
            hint,
        ];
        parts.extend(self.why(cx));
        parts.push(self.send_row(Key::AccountNameSave, ButtonKind::Primary, false, cx));
        column(parts)
    }

    fn new_password_form(&self, cx: &mut Cx) -> AnyElement {
        let mut parts = vec![
            self.field(
                Key::AccountPasswordOld,
                &self.password,
                "account-field-password",
                cx,
            ),
            self.field(
                Key::AccountPasswordNew,
                &self.new_password,
                "account-field-new",
                cx,
            ),
            self.field(
                Key::AccountPasswordConfirm,
                &self.confirm,
                "account-field-confirm",
                cx,
            ),
        ];
        if self.offers_tokens() {
            let me = cx.entity().downgrade();
            parts.push(
                div()
                    .debug_selector(|| "account-revoke-tokens".into())
                    .child(
                        CheckBox::new(
                            "account-revoke-tokens",
                            Text::new(Key::AccountPasswordTokens),
                        )
                        .checked(self.revoke_tokens)
                        .on_change(move |on, _, cx| {
                            me.update(cx, |this, cx| {
                                this.revoke_tokens = on;
                                cx.notify();
                            })
                            .ok();
                        }),
                    )
                    .into_any_element(),
            );
        }
        parts.extend(self.why(cx));
        parts.push(self.send_row(Key::AccountPasswordSubmit, ButtonKind::Primary, false, cx));
        column(parts)
    }

    /// A secondary or red button that runs `run`.
    fn plain_button(
        &self,
        name: SharedString,
        label: Key,
        kind: ButtonKind,
        cx: &mut Cx,
        run: impl Fn(&mut Self, &mut gpui::Window, &mut Cx) + 'static,
    ) -> AnyElement {
        let me = cx.entity().downgrade();
        let sel = name.to_string();
        div()
            .flex_none()
            .debug_selector(move || sel.clone())
            .child(
                Button::new(name, kind, Text::new(label))
                    .small()
                    .disabled(self.busy)
                    .on_first_click(move |window, cx| {
                        me.update(cx, |this, cx| run(this, window, cx)).ok();
                    }),
            )
            .into_any_element()
    }

    fn manage_form(&self, cx: &mut Cx) -> AnyElement {
        let codes = self.plain_button(
            "account-new-codes".into(),
            Key::AccountCodesNew,
            ButtonKind::Secondary,
            cx,
            |this, window, cx| this.open(Form::NewCodes, window, cx),
        );
        let off = self.plain_button(
            "account-two-factor-off".into(),
            Key::AccountTwoFactorDisable,
            ButtonKind::Danger,
            cx,
            |this, window, cx| this.open(Form::TotpOff, window, cx),
        );
        column(vec![
            note(Key::AccountTwoFactorProtected, cx),
            div()
                .flex()
                .gap(px(8.))
                .child(codes)
                .child(off)
                .into_any_element(),
        ])
    }

    /// Text in a box of its own, in the code font.
    fn copy_button(&self, what: Copy, label: Key, cx: &mut Cx) -> AnyElement {
        // The name stays while it says "Copied", and the focus with it.
        let name = match what {
            Copy::Key => "account-copy-key",
            Copy::Codes => "account-copy",
        };
        let copied = self.copied == Some(what);
        let label = if copied {
            Key::AccountSecurityCopied
        } else {
            label
        };
        self.plain_button(
            name.into(),
            label,
            ButtonKind::Secondary,
            cx,
            move |this, _, cx| this.copy(what, cx),
        )
    }

    fn warning(&self, key: Key, cx: &Cx) -> AnyElement {
        let t = Theme::of(cx);
        div()
            .text_size(t.text.sm)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.colors.text_warning)
            .child(text(key))
            .into_any_element()
    }

    /// A secret that cannot be shown again, with Copy and Done.
    fn shown_once(&self, save: Key, secret: &str, copy: Key, cx: &mut Cx) -> AnyElement {
        let copy = self.copy_button(Copy::Codes, copy, cx);
        let done = self.plain_button(
            "account-secret-done".into(),
            Key::AccountSecurityDone,
            ButtonKind::Primary,
            cx,
            Self::close_form,
        );
        column(vec![
            self.warning(save, cx),
            code_box("account-secret", secret, cx),
            div()
                .flex()
                .gap(px(8.))
                .child(copy)
                .child(done)
                .into_any_element(),
        ])
    }

    fn setup_form(&self, setup: &Setup, cx: &mut Cx) -> AnyElement {
        let t = *Theme::of(cx);
        let label = |key| {
            div()
                .text_size(t.text.sm)
                .child(text(key))
                .into_any_element()
        };
        let mut parts = Vec::new();
        if let Some(qr) = &setup.qr {
            parts.push(label(Key::AccountTwoFactorScan));
            parts.push(
                div()
                    .debug_selector(|| "account-qr".into())
                    .child(streamer::cover(qr.render(px(200.)), cx))
                    .into_any_element(),
            );
        }
        if let Some(key) = &setup.key {
            parts.push(label(Key::AccountTwoFactorEnterKey));
            let copy = self.copy_button(Copy::Key, Key::AccountTwoFactorCopyKey, cx);
            parts.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(code_box("account-key", &grouped(key.expose_secret()), cx))
                    .child(copy)
                    .into_any_element(),
            );
        }
        // Without a code or key to use, the link is all there is.
        if self.show_link || setup.key.is_none() || setup.qr.is_none() {
            parts.push(code_box("account-link", setup.uri.expose_secret(), cx));
        } else {
            parts.push(self.plain_button(
                "account-show-link".into(),
                Key::AccountTwoFactorShowLink,
                ButtonKind::Ghost,
                cx,
                |this, _, cx| {
                    this.show_link = true;
                    cx.notify();
                },
            ));
        }
        if !setup.codes.expose_secret().is_empty() {
            parts.push(self.warning(Key::AccountTwoFactorBackup, cx));
            parts.push(code_box("account-secret", setup.codes.expose_secret(), cx));
            parts.push(self.copy_button(Copy::Codes, Key::AccountTwoFactorCopyCodes, cx));
        }
        parts.push(self.field(
            Key::AccountTwoFactorCode,
            &self.code,
            "account-field-code",
            cx,
        ));
        parts.extend(self.why(cx));
        parts.push(self.send_row(Key::AccountTwoFactorVerify, ButtonKind::Primary, true, cx));
        column(parts)
    }

    fn time(&self, server: &str, cx: &Cx) -> SharedString {
        let m = self.models.read(cx);
        server_time_label(server, m.times.read(cx), m.tz())
            .map_or_else(|| text(Key::AccountSecurityUnknown), time_text)
    }

    /// A line of the devices or tokens list.
    fn list_row(
        &self,
        title: AnyElement,
        detail: impl IntoElement,
        button: Option<AnyElement>,
        cx: &Cx,
    ) -> AnyElement {
        let t = Theme::of(cx);
        div()
            .w_full()
            .min_h(px(42.))
            .py(px(6.))
            .flex()
            .items_center()
            .gap(px(10.))
            .border_b_1()
            .border_color(t.colors.border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .text_size(t.text.sm)
                    .child(title)
                    .child(
                        div()
                            .text_size(t.text.xs)
                            .text_color(t.colors.text_muted)
                            .child(detail),
                    ),
            )
            .children(button)
            .into_any_element()
    }

    fn device_row(&self, d: &SignedInDevice, cx: &mut Cx) -> AnyElement {
        let t = *Theme::of(cx);
        let ip = if d.ip.is_empty() {
            text(Key::AccountSignedInNoIp)
        } else {
            UserText::new(d.ip.clone()).0
        };
        let detail = Text::new(Key::AccountSignedInDetail)
            .arg("ip", ip.clone())
            .arg("time", self.time(&d.last_used, cx))
            .resolve();
        let detail = if d.ip.is_empty() {
            detail.into_any_element()
        } else {
            streamer::cover_in(detail, &ip, cx)
        };
        let (id, agent) = (d.id, UserText::new(d.device.clone()).0);
        let title = div()
            .id(SharedString::from(format!("account-device-name-{id}")))
            .flex()
            .items_center()
            .gap(px(8.))
            .font_weight(FontWeight::SEMIBOLD)
            // The full User-Agent stays one hover away.
            .when(!agent.is_empty(), |el| el.tooltip(tooltip(agent)))
            .child(device_text(device_label(&d.device)))
            .when(d.is_current, |el| {
                el.child(badge(Key::AccountSignedInThis, t.colors.text_positive, cx))
            })
            .when(self.new_devices(cx).contains(&d.id), |el| {
                el.child(
                    badge(Key::AccountSignedInNew, t.colors.text_warning, cx)
                        .debug_selector(move || format!("account-device-new-{id}")),
                )
            })
            .into_any_element();
        // Signing this device out is what "Sign out everywhere" and Log out
        // are for.
        let button = (!d.is_current).then(|| {
            self.plain_button(
                format!("account-device-{id}").into(),
                Key::AccountSignedInEnd,
                ButtonKind::Secondary,
                cx,
                move |this, window, cx| this.sign_out_device(id, window, cx),
            )
        });
        self.list_row(title, detail, button, cx)
    }

    fn token_row(&self, token: &ApiToken, cx: &mut Cx) -> AnyElement {
        let used = match token.last_used.as_deref() {
            Some(time) => self.time(time, cx),
            None => text(Key::AccountTokensNever),
        };
        let detail = Text::new(Key::AccountTokensDetail)
            .arg("created", self.time(&token.created_at, cx))
            .arg("used", used)
            .resolve();
        let title = div()
            .truncate()
            .font_weight(FontWeight::SEMIBOLD)
            .child(UserText::new(token.label.clone()).0)
            .into_any_element();
        let id = token.id;
        let button = self.plain_button(
            format!("account-token-{id}").into(),
            Key::AccountTokensRevoke,
            ButtonKind::Secondary,
            cx,
            move |this, window, cx| this.revoke_token(id, window, cx),
        );
        self.list_row(title, detail, Some(button), cx)
    }

    fn devices_form(&self, end_all: bool, cx: &mut Cx) -> AnyElement {
        let t = *Theme::of(cx);
        let mut parts = vec![note(Key::AccountSignedInAbout, cx)];
        match &self.devices {
            Load::Ready(list) => parts.extend(list.iter().map(|d| self.device_row(d, cx))),
            Load::Idle | Load::Loading => parts.push(note(Key::AccountSecurityLoading, cx)),
            Load::Failed | Load::Unavailable => parts.push(self.plain_button(
                "account-devices-retry".into(),
                Key::PrivacyRetry,
                ButtonKind::Secondary,
                cx,
                |this, window, cx| this.load(super::Part::Devices, window, cx),
            )),
        }
        // Tokens act as the user too, so they belong with the sign-ins; an
        // account without any sees nothing about them.
        if let Load::Ready(list) = &self.tokens
            && !list.is_empty()
        {
            parts.push(
                div()
                    .debug_selector(|| "account-tokens".into())
                    .mt(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(t.text.sm)
                            .font_weight(FontWeight::BOLD)
                            .child(text(Key::AccountTokensTitle)),
                    )
                    .child(note(Key::AccountTokensAbout, cx))
                    .into_any_element(),
            );
            parts.extend(list.iter().map(|token| self.token_row(token, cx)));
        }
        if end_all {
            parts.push(
                self.message(
                    Key::AccountSignedInAllWarning,
                    "account-end-all-warning",
                    cx,
                )
                .text_color(t.colors.text_danger)
                .into_any_element(),
            );
            parts.extend(self.why(cx));
            parts.push(self.send_row(Key::AccountSignedInAll, ButtonKind::Danger, true, cx));
        } else {
            parts.extend(self.why(cx));
            parts.push(self.plain_button(
                "account-end-all".into(),
                Key::AccountSignedInAll,
                ButtonKind::Secondary,
                cx,
                |this, _, cx| {
                    this.form = Some(Form::Devices { end_all: true });
                    this.problem = None;
                    this.reveal.set(Some(Row::Devices));
                    cx.notify();
                },
            ));
        }
        column(parts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    #[test]
    fn a_row_out_of_sight_moves_the_page_just_enough() {
        let at =
            |top: f32, height: f32| Bounds::new(point(px(0.), px(top)), size(px(300.), px(height)));
        let view = at(100., 500.);
        assert_eq!(shift(view, at(200., 100.)), px(0.));
        // Its end is 50 below the edge.
        assert_eq!(shift(view, at(450., 200.)), px(-62.));
        // Too tall to fit: its start shows.
        assert_eq!(shift(view, at(300., 900.)), px(-188.));
        // It starts above the page's top.
        assert_eq!(shift(view, at(40., 100.)), px(72.));
        // Too tall and already past its start: left alone.
        assert_eq!(shift(view, at(-300., 1200.)), px(0.));
    }
}
