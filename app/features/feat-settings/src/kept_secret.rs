//! A secret the server shows once that the Account page could not hand
//! over: the window was closed, the server changed or the session ended
//! while it was on screen or on its way. The old one stopped working by
//! then, so the new one waits here, drawn over every screen, until the
//! user says they saved it. It lives as long as the app, not the window.

use std::collections::VecDeque;

use gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, FontWeight,
    Global, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, WeakEntity, Window, div, px,
};
use owncord_client::types::{ExposeSecret as _, SecretString};
use owncord_ui::dialog::modal;
use owncord_ui::fonts::MONO_FONT;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, streamer};

use crate::account::{AccountPage, Hold};

/// Which secret it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    /// New recovery codes, one per line.
    Codes,
    /// A recovery kit's secret.
    Kit,
}

struct Kept {
    kind: SecretKind,
    /// The account it belongs to: "owl · My server".
    whose: SharedString,
    text: SecretString,
}

struct Shelf(Entity<KeptSecret>);

impl Global for Shelf {}

/// The secrets still to be saved, the oldest one shown; draws nothing
/// while there are none.
pub struct KeptSecret {
    /// Holds the keys while a secret is shown, so none reach what is behind.
    focus: FocusHandle,
    /// What had the focus before the box took it.
    back: Option<FocusHandle>,
    kept: VecDeque<Kept>,
    /// Asked for and not answered yet.
    coming: usize,
    /// The page that showed a secret last; while it still does, the user has
    /// not said they saved it.
    page: Option<WeakEntity<AccountPage>>,
    /// A closed or reopened window hides it again: others may look on.
    shown: bool,
    copied: bool,
    /// Quit was held back for what is kept now.
    asked: bool,
}

impl KeptSecret {
    /// Installs the place [`keep`] puts secrets, for the app to draw.
    pub fn install(cx: &mut App) -> Entity<Self> {
        let shelf = cx.new(|cx| Self {
            focus: cx.focus_handle(),
            back: None,
            kept: VecDeque::new(),
            coming: 0,
            page: None,
            shown: false,
            copied: false,
            asked: false,
        });
        cx.set_global(Shelf(shelf.clone()));
        let hide = shelf.downgrade();
        cx.on_window_closed(move |cx, _| {
            hide.update(cx, |s, _| s.shown = false).ok();
        })
        .detach();
        shelf
    }

    /// Whether to show the window in place of quitting, because a secret
    /// would be lost. Only once for each: a second quit goes through.
    pub fn holds_quit(cx: &mut App) -> bool {
        let Some(Shelf(shelf)) = cx.try_global::<Shelf>() else {
            return false;
        };
        shelf.clone().update(cx, |s, cx| {
            let page = s.page.as_ref().and_then(WeakEntity::upgrade);
            let on_page = page.is_some_and(|p| p.read(cx).hold() == Hold::Secret);
            let waits = on_page || s.coming > 0 || !s.kept.is_empty();
            waits && !std::mem::replace(&mut s.asked, true)
        })
    }

    fn show(&mut self, cx: &mut Context<Self>) {
        self.shown = true;
        cx.notify();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if let Some(kept) = self.kept.front() {
            let text = kept.text.expose_secret().to_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.copied = true;
            cx.notify();
        }
    }

    fn saved(&mut self, cx: &mut Context<Self>) {
        self.kept.pop_front();
        self.shown = false;
        self.copied = false;
        cx.notify();
    }
}

/// Keeps `text` until the user saved it.
pub fn keep(kind: SecretKind, whose: SharedString, text: SecretString, cx: &mut App) {
    let Some(Shelf(shelf)) = cx.try_global::<Shelf>() else {
        // The app installs it before any window opens.
        return;
    };
    shelf.clone().update(cx, |s, cx| {
        s.kept.push_back(Kept { kind, whose, text });
        s.asked = false;
        cx.notify();
    });
}

/// `change` more secrets are asked for now, or fewer once answered.
pub(crate) fn expect(change: isize, cx: &mut App) {
    if let Some(Shelf(shelf)) = cx.try_global::<Shelf>() {
        shelf.clone().update(cx, |s, _| {
            s.coming = s.coming.saturating_add_signed(change);
            s.asked &= change < 0;
        });
    }
}

/// `page` shows a new secret.
pub(crate) fn on_page(page: WeakEntity<AccountPage>, cx: &mut App) {
    if let Some(Shelf(shelf)) = cx.try_global::<Shelf>() {
        shelf.clone().update(cx, |s, _| {
            s.page = Some(page);
            s.asked = false;
        });
    }
}

/// A secret in a box, one line per line of `value`.
pub(crate) fn code_box(name: &'static str, value: &str, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .debug_selector(move || name.into())
        .max_w_full()
        .px(px(12.))
        .py(px(8.))
        .rounded(t.radius.sm)
        .bg(t.colors.bg_active)
        .font_family(MONO_FONT)
        .text_size(t.text.sm)
        .text_color(t.colors.text_normal)
        .child(streamer::cover(
            div().children(value.lines().map(|l| div().child(l.to_owned()))),
            cx,
        ))
        .into_any_element()
}

impl Render for KeptSecret {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(kept) = self.kept.front() else {
            if let Some(back) = self.back.take() {
                window.focus(&back, cx);
            }
            return div().into_any_element();
        };
        if !self.focus.contains_focused(window, cx) {
            self.back = window.focused(cx);
            window.focus(&self.focus, cx);
        }
        let t = *Theme::of(cx);
        let c = t.colors;
        let (title, save, copy) = match kept.kind {
            SecretKind::Codes => (
                Key::AccountCodesTitle,
                Key::AccountCodesSave,
                Key::AccountTwoFactorCopyCodes,
            ),
            SecretKind::Kit => (
                Key::AccountKitTitle,
                Key::AccountKitSave,
                Key::AccountKitCopy,
            ),
        };
        let copy = if self.copied {
            Key::AccountSecurityCopied
        } else {
            copy
        };
        let button = |id: &'static str, kind, label, act: fn(&mut Self, &mut Context<Self>)| {
            let this = cx.entity().downgrade();
            div().debug_selector(move || id.into()).child(
                Button::new(id, kind, Text::new(label)).on_click(move |_, cx| {
                    this.update(cx, act).ok();
                }),
            )
        };
        let body = div()
            .debug_selector(|| "kept-secret".into())
            .w(px(460.))
            .max_w_full()
            .mx(px(16.))
            .p(px(18.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(t.radius.md)
            .border_1()
            .border_color(c.border_strong)
            .bg(c.bg_secondary)
            .text_size(t.text.sm)
            .text_color(c.text_normal)
            .child(
                div()
                    .text_size(t.text.lg)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(Text::new(title).resolve()),
            )
            .child(div().text_color(c.text_muted).child(kept.whose.clone()))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(c.text_warning)
                    .child(Text::new(save).resolve()),
            )
            .children(
                self.shown
                    .then(|| code_box("kept-secret-text", kept.text.expose_secret(), cx)),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(button(
                        "kept-secret-copy",
                        ButtonKind::Secondary,
                        copy,
                        Self::copy,
                    ))
                    .children((!self.shown).then(|| {
                        button(
                            "kept-secret-show",
                            ButtonKind::Secondary,
                            Key::AccountSecretShow,
                            Self::show,
                        )
                    }))
                    .children((self.shown || self.copied).then(|| {
                        button(
                            "kept-secret-done",
                            ButtonKind::Primary,
                            Key::AccountSecurityDone,
                            Self::saved,
                        )
                    })),
            );
        modal(&t, "kept-secret-modal", &self.focus, body)
    }
}
