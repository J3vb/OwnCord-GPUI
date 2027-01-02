//! Once after an update: the new version's notes, then a card that asks for
//! feedback (UI-131), as the current client's (J3vb/OwnCord
//! `Client/src/features/whats-new/whatsNewPrompt.ts` and
//! `Client/src/features/feedback-notice/feedbackNotice.ts`). A fresh install
//! has nothing new, so it only remembers its version.

use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use owncord_client::SettingsStore;
use owncord_client::settings::{SettingValue, registry};
use owncord_ui::dialog::modal;
use owncord_ui::kit::IconName;
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};
use owncord_viewmodel::{RouteKind, SettingsTab, ViewModels};

use crate::bad_ending;
use crate::release_notes::{self, REPO_URL, Release};

const REDDIT_URL: &str = "https://www.reddit.com/r/OwnCord/";
const FEEDBACK_DUE: &str = "due";

/// The notes and the card, drawn over the chat; nothing while neither is
/// due.
pub struct WhatsNew {
    store: Arc<SettingsStore>,
    models: Entity<ViewModels>,
    notes: Option<Release>,
    /// The card waits for the next start: the user went to the history.
    hold_card: bool,
    focus: FocusHandle,
    back: Option<FocusHandle>,
    _route: Subscription,
    _bad_ending: Option<Subscription>,
}

impl WhatsNew {
    /// Looks once whether `version` is new here, with `releases` the notes
    /// this build has.
    pub fn start(
        version: &str,
        releases: Vec<Release>,
        store: Arc<SettingsStore>,
        models: Entity<ViewModels>,
        cx: &mut App,
    ) -> Entity<Self> {
        let notes = updated(version, &store)
            .then(|| releases.into_iter().find(|r| r.version == version))
            .flatten();
        // Notes that nobody has seen are there again at the next start.
        if notes.is_none() {
            saw(version, &store);
        }
        let navigator = models.read(cx).navigator.clone();
        cx.new(|cx| Self {
            store,
            models,
            notes,
            hold_card: false,
            focus: cx.focus_handle(),
            back: None,
            _route: cx.observe(&navigator, |_, _, cx| cx.notify()),
            _bad_ending: bad_ending::follow(cx),
        })
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.notes = None;
        cx.notify();
    }

    fn history(&mut self, cx: &mut Context<Self>) {
        self.hold_card = true;
        self.close(cx);
        let navigator = self.models.read(cx).navigator.clone();
        navigator.update(cx, |n, cx| {
            n.open_settings(SettingsTab::About);
            cx.notify();
        });
    }

    fn card_done(&mut self, cx: &mut Context<Self>) {
        set(&self.store, registry::FEEDBACK, "done");
        cx.notify();
    }

    fn button(
        id: &'static str,
        kind: ButtonKind,
        label: Key,
        act: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        let me = cx.entity().downgrade();
        div()
            .debug_selector(move || id.into())
            .child(
                Button::new(id, kind, Text::new(label)).on_click(move |_, cx| {
                    me.update(cx, |this, cx| act(this, cx)).ok();
                }),
            )
            .into_any_element()
    }

    fn dialog(&self, release: &Release, height: Pixels, cx: &Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let over = Text::new(Key::WhatsNewUpdatedTo).arg("version", release.version.clone());
        let body = div()
            .debug_selector(|| "whats-new".into())
            .w(px(560.))
            .max_w_full()
            .max_h(px(560.).min(height))
            .mx(px(16.))
            .flex()
            .flex_col()
            .rounded(t.radius.md)
            .border_1()
            .border_color(c.border_strong)
            .bg(c.bg_secondary)
            .text_color(c.text_normal)
            .child(
                div()
                    .flex_none()
                    .p(px(18.))
                    .border_b_1()
                    .border_color(c.border)
                    .child(
                        div()
                            .text_size(t.text.xs)
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.accent_text)
                            .child(over.resolve().to_uppercase()),
                    )
                    .child(
                        div()
                            .text_size(t.text.xl)
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.header_primary)
                            .child(Text::new(Key::WhatsNewTitle).resolve()),
                    ),
            )
            .child(
                div()
                    .id("whats-new-notes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(18.))
                    .text_size(t.text.md)
                    .child(release_notes::view("whats-new-text", &release.notes))
                    .with_bar(Bar::Page),
            )
            .child(
                div()
                    .flex_none()
                    .p(px(14.))
                    .border_t_1()
                    .border_color(c.border)
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(Self::button(
                        "whats-new-history",
                        ButtonKind::Secondary,
                        Key::AboutHistory,
                        Self::history,
                        cx,
                    ))
                    .child(Self::button(
                        "whats-new-close",
                        ButtonKind::Primary,
                        Key::WhatsNewClose,
                        Self::close,
                        cx,
                    )),
            );
        let escape = cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
            if ev.keystroke.key == "escape" {
                this.close(cx);
                cx.stop_propagation();
            }
        });
        let framed = div().on_key_down(escape).child(body);
        modal(&t, "whats-new-modal", &self.focus, framed)
    }

    fn card(cx: &Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let go = |id, label, url: &'static str| {
            let act = move |this: &mut Self, cx: &mut Context<Self>| {
                cx.open_url(url);
                this.card_done(cx);
            };
            Self::button(id, ButtonKind::Secondary, label, act, cx)
        };
        let me = cx.entity().downgrade();
        let close = Button::icon("feedback-close", IconName::X, Text::new(Key::Close))
            .small()
            .on_click(move |_, cx| {
                me.update(cx, Self::card_done).ok();
            });
        div()
            .debug_selector(|| "feedback-card".into())
            .absolute()
            .right(px(16.))
            // Over the message box.
            .bottom(px(88.))
            .occlude()
            .w(px(320.))
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(t.radius.md)
            .border_1()
            .border_color(c.border_strong)
            .bg(c.bg_secondary)
            .shadow_lg()
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .child(owncord_ui::toast::above_here())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(t.text.md)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(Text::new(Key::FeedbackTitle).resolve()),
                    )
                    .child(
                        div()
                            .debug_selector(|| "feedback-close".into())
                            .child(close),
                    ),
            )
            .child(Text::new(Key::FeedbackBody).resolve())
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(go("feedback-reddit", Key::FeedbackReddit, REDDIT_URL))
                    .child(go("feedback-github", Key::FeedbackGithub, REPO_URL)),
            )
            .into_any_element()
    }
}

/// Whether another version ran here before `version`. After an update the
/// card for feedback is due, once ever.
fn updated(version: &str, store: &SettingsStore) -> bool {
    let seen = store.text(registry::SEEN_VERSION);
    if seen.is_empty() || seen == version {
        return false;
    }
    if store.text(registry::FEEDBACK) == "none" {
        set(store, registry::FEEDBACK, FEEDBACK_DUE);
    }
    true
}

/// The notes of `version`, or that there are none, are no news any more.
fn saw(version: &str, store: &SettingsStore) {
    if store.text(registry::SEEN_VERSION) != version {
        set(store, registry::SEEN_VERSION, version);
    }
}

fn set(store: &SettingsStore, key: &str, value: &str) {
    // Refused only for a build whose version is not one: it asks again.
    store.set(key, SettingValue::Text(Arc::from(value))).ok();
}

impl Render for WhatsNew {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let navigator = self.models.read(cx).navigator.read(cx);
        // Over a server, not over the sign-in or the settings.
        let in_chat =
            navigator.main().kind() != RouteKind::Connect && navigator.settings().is_none();
        if let Some(release) = self.notes.as_ref().filter(|_| in_chat) {
            if !self.focus.contains_focused(window, cx) {
                self.back = window.focused(cx);
                window.focus(&self.focus, cx);
            }
            saw(&release.version, &self.store);
            return self.dialog(release, owncord_ui::room(window).height, cx);
        }
        if let Some(back) = self.back.take()
            && navigator.settings().is_none()
        {
            window.focus(&back, cx);
        }
        let due = self.store.text(registry::FEEDBACK) == FEEDBACK_DUE;
        if in_chat && due && !self.hold_card && !bad_ending::shows(cx) {
            return Self::card(cx);
        }
        div().into_any_element()
    }
}
