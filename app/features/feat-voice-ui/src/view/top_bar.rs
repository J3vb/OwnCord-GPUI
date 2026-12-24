//! The call view's top bar (UI-68): who is live, Stage or Grid, Chat and
//! View.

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
use owncord_viewmodel::{CallGrid, CallViewChoices};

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
        (Key::CallViewPeople, registry::CALL_PEOPLE, choices.people),
        (
            Key::CallViewSelf,
            registry::CALL_SELF_CAMERA,
            choices.self_camera,
        ),
        (Key::CallViewStrip, registry::CALL_STRIP, choices.strip),
    ]
    .into_iter()
    .map(|(label, key, on)| {
        let actions = Rc::clone(actions);
        MenuItem::new(Text::new(label), move |_, _| set_choice(&actions, key, !on)).checked(on)
    })
    .collect()
}

/// Narrower than this the call's bars show icons only.
const COMPACT: f32 = 480.;
/// What the People button takes with its name and gap.
const PEOPLE_BUTTON: f32 = 72.;

impl CallView {
    /// Whether the bars have little room.
    pub(super) fn compact(&self, cx: &App) -> bool {
        let width = self.width();
        let people = if self.strip_works(cx) {
            PEOPLE_BUTTON
        } else {
            0.
        };
        width > 0. && width < COMPACT + people
    }

    /// Who is live on the left; Stage or Grid, Chat and View on the right.
    pub(crate) fn top_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let grid = self.grid(cx);
        let line = live_line(grid);
        let compact = self.compact(cx);
        let video = grid.videos().next().is_some();
        let choices = grid.choices();
        let chat = grid
            .place()
            .is_some_and(|(s, ch)| self.models.read(cx).voice_chat_on(s, ch, cx));
        let modes = video.then(|| self.modes(cx));
        let (chat_actions, view_actions) = (Rc::clone(&self.actions), Rc::clone(&self.actions));
        let models = self.models.clone();
        let windowed = self.at == PreviewPlace::CallWindow;
        let chat = chat && !windowed;
        let bar = div()
            .id("call-top-bar")
            .debug_selector(|| "call-top-bar".into())
            .flex_none()
            .h(px(44.))
            .px(px(10.))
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
            .children(modes)
            .when(chat, |d| {
                d.child(
                    toggle(
                        "call-chat",
                        IconName::MessageSquare,
                        Key::CallChat,
                        Key::CallChat,
                        choices.chat,
                        compact,
                        cx,
                    )
                    .on_click(move |_, _, _| {
                        set_choice(&chat_actions, registry::CALL_CHAT, !choices.chat);
                    }),
                )
            })
            .child(
                div().debug_selector(|| "call-view-menu".into()).child(
                    Button::new(
                        "call-view-menu",
                        ButtonKind::Secondary,
                        Text::new(Key::CallView),
                    )
                    .small()
                    .caret()
                    .with_menu_at(
                        MenuSide::BelowEnd,
                        move |cx| {
                            let choices = models.read(cx).call_grid.read(cx).choices();
                            view_items(choices, &view_actions)
                        },
                        |_, _, _| {},
                    ),
                ),
            )
            .child(self.out_button(windowed, compact, cx));
        if windowed {
            // The window has no title bar: this one moves it.
            return movable(bar, &self.actions, &self.press)
                .child(self.close_button(cx))
                .into_any_element();
        }
        bar.into_any_element()
    }

    /// Moves the call to a window of its own, or back.
    fn out_button(
        &self,
        windowed: bool,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (id, glyph, label) = if windowed {
            (
                "call-bring-back",
                IconName::PictureInPicture2,
                Key::CallBringBackAll,
            )
        } else {
            ("call-pop-out", IconName::ExternalLink, Key::CallPopOutAll)
        };
        toggle(id, glyph, label, label, true, compact, cx)
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                let (models, actions) = (this.models.clone(), Rc::clone(&this.actions));
                // This view's window may close with it.
                cx.defer(move |cx| {
                    if windowed {
                        actions.show_main_window(cx);
                    }
                    models.update(cx, |m, cx| m.pop_out_call(!windowed, cx));
                });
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
        let compact = self.compact(cx);
        let grid = self.grid(cx);
        let staged = grid.stage().is_some();
        let candidate = grid.stage_candidate();
        let blocked = !staged && candidate.is_none();
        div()
            .flex_none()
            .flex()
            .child(
                toggle(
                    "call-stage",
                    IconName::Maximize,
                    Key::CallStage,
                    if blocked {
                        Key::CallStageHint
                    } else {
                        Key::CallStage
                    },
                    staged,
                    compact,
                    cx,
                )
                .when(staged, |d| d.child(in_use(cx)))
                .when(blocked, |d| d.opacity(0.5).cursor_default())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !staged && candidate.is_some() {
                        this.with_grid(cx, |g| g.set_stage(candidate));
                    }
                })),
            )
            .child(
                toggle(
                    "call-grid",
                    IconName::LayoutGrid,
                    Key::CallGrid,
                    Key::CallGrid,
                    !staged,
                    compact,
                    cx,
                )
                .when(!staged, |d| d.child(in_use(cx)))
                .on_click(cx.listener(|this, _, _, cx| this.with_grid(cx, |g| g.set_stage(None)))),
            )
            .into_any_element()
    }
}

/// The accent line under the mode in use.
pub(crate) fn in_use(cx: &App) -> impl IntoElement + use<> {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(2.))
        .bg(Theme::of(cx).colors.accent)
}

/// A bordered button of the top bar that is on or off.
fn toggle(
    id: &'static str,
    glyph: IconName,
    label: Key,
    hint: Key,
    on: bool,
    compact: bool,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let t = Theme::of(cx);
    let c = t.colors;
    pressable(div().id(id), cx)
        .debug_selector(move || id.into())
        .relative()
        .overflow_hidden()
        .flex_none()
        .h(px(26.))
        .px(px(9.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(t.radius.sm)
        .border_1()
        .border_color(if on { c.border_strong } else { c.border })
        .bg(if on { c.bg_active } else { c.bg_input })
        .text_size(t.text.sm)
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(if on { c.header_primary } else { c.text_muted })
        .cursor_pointer()
        .hover(move |s| s.bg(c.bg_active))
        .child(icon(glyph).size(px(14.)))
        .tooltip(tooltip(Text::new(hint).resolve()))
        .when(!compact, |d| d.child(Text::new(label).resolve()))
}
