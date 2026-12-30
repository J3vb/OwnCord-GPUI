//! The strip over the call's tiles (UI-221): who is live, Stage or Grid,
//! Chat, View and the way to a window of its own.
//!
//! The look follows J3vb/OwnCord `Client/src/styles/app/deck-stage.css` and
//! `Client/src/features/voice/videoGrid/callStrip.ts` (AGPL-3.0).

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
    px,
};
use owncord_client::settings::registry;
use owncord_ui::chrome::TopBarControl as _;
use owncord_ui::components::live_badge;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Button, ButtonKind, Key, MenuItem, MenuSide, Text, Theme, UserText, pressable};
use owncord_viewmodel::{CallGrid, CallViewChoices, ViewModels};

use super::call_view::CallView;
use crate::actions::CallActions;
use crate::follow::set_choice;
use crate::popout::movable;
use crate::preview::PreviewPlace;

/// Who shares a screen, in words.
pub fn live_line(grid: &CallGrid) -> Option<SharedString> {
    let (me, others) = grid.sharing();
    let first = others.first();
    let name = |n: &str| {
        if n.is_empty() {
            Text::new(Key::VoiceUnknownMember).resolve()
        } else {
            UserText::new(n.to_owned()).0
        }
    };
    let text = match (first, others.len()) {
        (None, _) if me => Text::new(Key::CallSharingMe),
        (None, _) => return None,
        (Some(p), 1) => Text::new(Key::CallSharingOne).arg("name", name(&p.name)),
        (Some(p), n) => Text::new(Key::CallSharingMore)
            .arg("name", name(&p.name))
            .arg("count", (n - 1).to_string()),
    };
    Some(text.resolve())
}

/// The View menu's rows: each choice, ticked while it is on.
pub fn view_items(choices: CallViewChoices, actions: &Rc<dyn CallActions>) -> Vec<MenuItem> {
    [
        (
            Key::CallViewPeople,
            IconName::User,
            registry::CALL_PEOPLE,
            choices.people,
        ),
        (
            Key::CallViewSelf,
            IconName::SquareUser,
            registry::CALL_SELF_CAMERA,
            choices.self_camera,
        ),
        (
            Key::CallViewStrip,
            IconName::LayoutGrid,
            registry::CALL_STRIP,
            choices.strip,
        ),
    ]
    .into_iter()
    .map(|(label, glyph, key, on)| {
        let actions = Rc::clone(actions);
        MenuItem::new(Text::new(label), move |_, _| set_choice(&actions, key, !on))
            .icon(glyph)
            .checked(on)
    })
    .collect()
}

/// What the strip takes above the tiles, and its buttons of that.
const STRIP: (f32, f32) = (38., 30.);
/// An icon in the strip.
const GLYPH: f32 = 14.;
/// Narrower than this the button of the call's own window has only its icon.
const NARROW: f32 = 560.;

impl CallView {
    /// Whether the call's chat can take its place: the call is in the main
    /// window and its channel has one.
    fn chat_there(&self, cx: &App) -> bool {
        let place = self.grid(cx).place();
        self.at != PreviewPlace::CallWindow
            && place.is_some_and(|(s, ch)| self.models.read(cx).voice_chat_on(s, ch, cx))
    }

    /// The View menu: the choices, the call's own window and the chat.
    fn view_menu(&self, cx: &App) -> Vec<MenuItem> {
        let mut items = view_items(self.grid(cx).choices(), &self.actions);
        let windowed = self.at == PreviewPlace::CallWindow;
        let (label, glyph) = out_words(windowed);
        let (models, actions) = (self.models.clone(), Rc::clone(&self.actions));
        items.push(MenuItem::separator());
        items.push(
            MenuItem::new(Text::new(label), move |_, cx| {
                move_call(windowed, &models, &actions, cx);
            })
            .icon(glyph),
        );
        if self.chat_there(cx) {
            let models = self.models.clone();
            let show = move |_: &mut gpui::Window, cx: &mut App| {
                models.update(cx, |m, cx| m.close_call(cx));
            };
            items.push(
                MenuItem::new(Text::new(Key::CallShowChat), show).icon(IconName::MessageSquare),
            );
        }
        items
    }

    /// Who is live on the left; Stage or Grid, Chat and View on the right.
    pub(crate) fn top_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let line = live_line(self.grid(cx));
        let modes = self.modes(cx);
        let windowed = self.at == PreviewPlace::CallWindow;
        let chat = self.chat_there(cx);
        let me = cx.entity().downgrade();
        let bar = div()
            .id("call-top-bar")
            .debug_selector(|| "call-top-bar".into())
            .flex_none()
            .h(px(STRIP.0))
            .pt(px(STRIP.0 - STRIP.1))
            .px(t.space.s3)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .when_some(line, |d, line| {
                        d.child(live_badge(cx)).child(
                            div()
                                .debug_selector(|| "call-live-line".into())
                                .min_w_0()
                                .truncate()
                                .child(line),
                        )
                    }),
            )
            .child(modes)
            .when(chat, |d| {
                d.child(
                    strip_button(
                        "call-chat",
                        IconName::MessageSquare,
                        Some(Key::CallChat),
                        cx,
                    )
                    .tooltip(tooltip(Text::new(Key::CallShowChat).resolve()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.models.clone().update(cx, |m, cx| m.close_call(cx));
                    })),
                )
            })
            .child(
                div().debug_selector(|| "call-view-menu".into()).child(
                    Button::new(
                        "call-view-menu",
                        ButtonKind::Secondary,
                        Text::new(Key::CallView),
                    )
                    .boxed(STRIP.1, c.bg_secondary, cx)
                    .caret()
                    .with_menu_at(
                        MenuSide::BelowEnd,
                        move |cx| {
                            me.read_with(cx, |v, cx| v.view_menu(cx))
                                .unwrap_or_default()
                        },
                        |_, _, _| {},
                    ),
                ),
            )
            .child(self.out_button(windowed, cx));
        if windowed {
            // The window has no title bar: this one moves it.
            return movable(bar, &self.actions, &self.press)
                .child(self.close_button(cx))
                .into_any_element();
        }
        bar.into_any_element()
    }

    /// Moves the call to a window of its own, or back.
    fn out_button(&self, windowed: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = if windowed {
            "call-bring-back"
        } else {
            "call-pop-out"
        };
        let (label, glyph) = out_words(windowed);
        let word = (self.width() > NARROW).then_some(label);
        strip_button(id, glyph, word, cx)
            .when(word.is_none(), |d| {
                d.tooltip(tooltip(Text::new(label).resolve()))
            })
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                move_call(windowed, &this.models, &this.actions, cx);
            }))
    }

    /// Closes the call's own window, which brings the call back.
    fn close_button(&self, _cx: &mut Context<Self>) -> impl IntoElement + use<> {
        div()
            .debug_selector(|| "call-window-close".into())
            .top_bar_control()
            .child(
                Button::icon(
                    "call-window-close",
                    IconName::X,
                    Text::new(Key::CallCloseWindow),
                )
                .small()
                .on_click(|window, _| window.remove_window()),
            )
    }

    /// Stage or Grid: the one in use is marked.
    fn modes(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let grid = self.grid(cx);
        let staged = grid.stage().is_some();
        let candidate = grid.stage_candidate();
        let blocked = !staged && candidate.is_none();
        div()
            .debug_selector(|| "call-modes".into())
            .flex_none()
            .flex()
            .overflow_hidden()
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.border_control)
            .bg(c.bg_secondary)
            .child(
                mode(
                    "call-stage",
                    (IconName::Maximize, Key::CallStage),
                    staged,
                    cx,
                )
                .when(blocked, |d| {
                    d.opacity(0.5)
                        .cursor_default()
                        .tooltip(tooltip(Text::new(Key::CallStageHint).resolve()))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !staged && candidate.is_some() {
                        this.with_grid(cx, |g| g.set_stage(candidate));
                    }
                })),
            )
            .child(
                mode(
                    "call-grid",
                    (IconName::LayoutGrid, Key::CallGrid),
                    !staged,
                    cx,
                )
                .border_l_1()
                .border_color(c.border_control)
                .on_click(cx.listener(|this, _, _, cx| this.with_grid(cx, |g| g.set_stage(None)))),
            )
            .into_any_element()
    }
}

/// What the button that moves the call to a window of its own, or back, says.
fn out_words(windowed: bool) -> (Key, IconName) {
    if windowed {
        (Key::CallBringBackAll, IconName::SquareArrowDownLeft)
    } else {
        (Key::CallPopOutAll, IconName::ExternalLink)
    }
}

/// Moves the call to a window of its own, or back from it.
fn move_call(
    windowed: bool,
    models: &gpui::Entity<ViewModels>,
    actions: &Rc<dyn CallActions>,
    cx: &mut App,
) {
    let (models, actions) = (models.clone(), Rc::clone(actions));
    // The view's window may close with it.
    cx.defer(move |cx| {
        if windowed {
            actions.show_main_window(cx);
        }
        models.update(cx, |m, cx| m.pop_out_call(!windowed, cx));
    });
}

/// The accent line under what is in use.
pub(crate) fn in_use(cx: &App) -> impl IntoElement + use<> {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(2.))
        .bg(Theme::of(cx).colors.accent)
}

/// One of the two layouts.
fn mode(
    id: &'static str,
    (glyph, label): (IconName, Key),
    on: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = Theme::of(cx);
    let c = t.colors;
    pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .relative()
        .overflow_hidden()
        .h(px(STRIP.1 - 2.))
        .px(px(11.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(t.text.sm)
        .text_color(c.text_muted)
        .cursor_pointer()
        .when(on, |d| {
            d.bg(c.bg_active)
                .text_color(c.header_primary)
                .font_weight(gpui::FontWeight::SEMIBOLD)
        })
        .child(icon(glyph).size(px(GLYPH)))
        .child(Text::new(label).resolve())
        .when(on, |d| d.child(in_use(cx)))
}

/// A bordered button of the strip; without a `label` only its icon.
fn strip_button(
    id: &'static str,
    glyph: IconName,
    label: Option<Key>,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = Theme::of(cx);
    let c = t.colors;
    pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .flex_none()
        .h(px(STRIP.1))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(t.radius.sm)
        .border_1()
        .border_color(c.border_control)
        .bg(c.bg_secondary)
        .text_size(t.text.sm)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(c.text_normal)
        .cursor_pointer()
        .hover(move |s| s.bg(c.bg_tertiary))
        .child(icon(glyph).size(px(GLYPH)))
        .children(label.map(|l| Text::new(l).resolve()))
}
