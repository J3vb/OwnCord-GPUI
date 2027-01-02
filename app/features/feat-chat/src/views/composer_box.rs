//! The box around a message's text: the "+", the name of the conversation
//! under the main chat, the text, and the buttons at its end.
//!
//! Sizes and colours follow J3vb/OwnCord (AGPL-3.0)
//! `Client/src/styles/app/{composer,deck-composer}.css`; the name
//! `Client/src/features/messaging/composer/composerDeck.ts`.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Div, ElementId, FontWeight, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, Window, div, px, relative,
};
use owncord_ui::Theme;
use owncord_ui::kit::Pasting;
use owncord_viewmodel::DraftKey;

use super::chat_bar::{ChatBar, TOOL, note_place};
use super::shell::ServerShell;
use super::upload_tray::{Gate, Pane, UploadTray};
use super::voice_bar::VoiceBar;

/// The line around the box that has the keyboard, and how far it is out.
const RING: f32 = 2.;

/// The kit's field has 10 px beside its text, and 4 are wanted.
const TEXT_OUT: f32 = -6.;

impl UploadTray {
    /// "#general", "@Ana" or a group's name; `None` while it is not known.
    fn tag(&self, at: DraftKey, cx: &App) -> Option<SharedString> {
        let m = self.models.read(cx);
        if let Some(dm) = m.direct.read(cx).entry(at.session, at.channel) {
            return Some(if dm.row.is_group {
                dm.title.to_string().into()
            } else {
                format!("@{}", dm.title).into()
            });
        }
        let channel = m.shown_tree().read(cx).channel(at.channel)?;
        Some(format!("#{}", channel.name).into())
    }

    /// The box of the conversation `at`.
    pub(super) fn message_field(
        &self,
        at: DraftKey,
        gate: &Gate,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        // Where the viewer may not post, the reason is all the box says.
        let locked = self.locked();
        let main = self.pane == Pane::Main && !self.beside_call.get();
        let id = ElementId::from(self.pane.composer());
        let me: WeakEntity<Self> = cx.entity().downgrade();
        let field = self.composer.render_with(id, move |pasting, _, cx| {
            me.update(cx, |t, cx| match pasting {
                Pasting::Here(item) => t.paste(item, cx),
                Pasting::Coming(picture) => t.paste_coming(picture, cx),
            })
            .unwrap_or(false)
        });
        let phone = ServerShell::on_phone(window, cx);
        let tag = (self.tag(at, cx).filter(|_| main && !phone)).map(|name| tag(name, cx));
        let under_files = !self.files(cx).is_empty();
        div()
            .id(SharedString::from(self.name("message-field")))
            .relative()
            .flex()
            .items_end()
            .p(px(if phone { 2. } else { 4. }))
            .rounded(t.radius.md)
            .when(under_files, |d| d.rounded_t_none())
            .border_1()
            .border_color(c.border_control)
            .bg(c.bg_input)
            // A narrow box cuts the reason short.
            .when(locked, |d| {
                d.tooltip(owncord_ui::kit::tooltip(self.placeholder.resolve()))
            })
            .when(self.pane == Pane::Main, |d| {
                d.child(owncord_ui::toast::over_here())
            })
            .children(self.plus_button(gate, cx))
            .children(tag)
            .child(div().flex_1().min_w_0().mx(px(TEXT_OUT)).child(field))
            .when(!locked, |d| d.child(self.end(at, gate, main, cx)))
            .when(self.composer.is_focused(window, cx), |d| {
                d.child(ring(c.focus_ring, t.radius.md))
            })
            .into_any_element()
    }

    /// The ring of the length limit and slow mode, and the buttons.
    fn end(&self, at: DraftKey, gate: &Gate, main: bool, cx: &mut Context<Self>) -> Div {
        // A recording is a file.
        let mic = (ChatBar::get(cx).voice && gate.refused.is_none())
            .then(|| VoiceBar::button(&self.voice, cx))
            .flatten();
        let layout = Theme::of(cx).layout;
        // A finger needs the room of one of the two: the microphone while
        // there is nothing to send.
        let mic_only = layout.touch && mic.is_some() && !self.has_something(cx);
        let mic = mic.filter(|_| mic_only || !layout.touch);
        div()
            .relative()
            .flex_none()
            .h(layout.row(px(TOOL.0)))
            .flex()
            .items_center()
            .child(note_place(&self.buttons))
            // Its room stays free, so the text never moves when it comes.
            .child(div().w(px(30.)).child(self.ring.clone()))
            .children(self.bar_buttons(at.session, cx))
            .children(mic)
            .when(!mic_only, |d| d.child(self.send_button(main, cx)))
    }

    /// Whether the box holds something to send.
    pub(super) fn has_something(&self, cx: &App) -> bool {
        !self.composer.value(cx).is_empty() || !self.files(cx).is_empty()
    }
}

/// The name of the conversation before the text.
fn tag(name: SharedString, cx: &App) -> Div {
    let t = Theme::of(cx);
    let c = t.colors;
    div()
        .debug_selector(|| "composer-tag".into())
        .flex_none()
        .h(px(26.))
        .max_w(relative(0.3))
        .mx(px(4.))
        .mb(px(5.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(t.radius.sm)
        .border_1()
        .border_color(c.border)
        .bg(c.bg_tertiary)
        .text_size(t.text.xs)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c.text_normal)
        .child(div().min_w_0().truncate().child(name))
}

/// The line around the whole box while its text has the keyboard.
fn ring(color: gpui::Hsla, radius: gpui::Pixels) -> Div {
    // From inside the box's own line, over the gap.
    let out = px(-(1. + 2. * RING));
    div()
        .debug_selector(|| "composer-focus".into())
        .absolute()
        .top(out)
        .right(out)
        .bottom(out)
        .left(out)
        .rounded(radius + px(2. * RING))
        .border(px(RING))
        .border_color(color)
}
