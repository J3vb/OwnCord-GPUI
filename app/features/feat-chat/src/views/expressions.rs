//! The popup of a message box (UI-124): GIFs, stickers and emoji, a tab
//! each. Each button of the box opens it on its own tab. Rules as the
//! current client's (J3vb/OwnCord
//! `Client/src/features/messaging/composer/{ExpressionPopup,inputPopups}.ts`).

use std::rc::Rc;

use gpui::{
    Anchor, AnyView, App, AppContext as _, Bounds, Context, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Point, Render,
    Styled as _, Subscription, WeakEntity, Window, div, px,
};
use owncord_client::types::SessionId;
use owncord_services::GifDesk;
use owncord_ui::components::Segments;
use owncord_ui::{ComposerEditor, Key, MessageList, Text, Theme};
use owncord_viewmodel::ViewModels;

use super::gif_picker::GifPicker;
use super::message_box::MessageBox;
use super::reaction_picker::{OpenPicker, ReactionPicker, Target, picker_frame};
use super::shell::ServerShell;
use super::sticker_picker::StickerPicker;

/// A tab of the popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerTab {
    /// GIFs of the server's provider.
    Gifs,
    /// The server's stickers.
    Stickers,
    /// Emoji to type.
    Emoji,
}

impl PickerTab {
    fn label(self) -> Key {
        match self {
            Self::Gifs => Key::PickerGifs,
            Self::Stickers => Key::PickerStickers,
            Self::Emoji => Key::PickerEmoji,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Gifs => "gifs",
            Self::Stickers => "stickers",
            Self::Emoji => "emoji",
        }
    }

    /// The tabs `session`'s server has something for.
    fn offered(session: SessionId, cx: &App) -> Vec<Self> {
        let gifs = GifDesk::offered(session, cx).then_some(Self::Gifs);
        gifs.into_iter()
            .chain([Self::Stickers, Self::Emoji])
            .collect()
    }
}

/// The message box the popup writes to.
#[derive(Clone)]
pub(crate) struct Field {
    pub(crate) composer: ComposerEditor,
    pub(crate) session: SessionId,
    pub(crate) message_box: WeakEntity<MessageBox>,
    /// The popup's bottom edge: its middle over the emoji button, else its
    /// right corner.
    pub(crate) at: Point<Pixels>,
    /// The emoji button the popup stands over and its arrow points at.
    pub(crate) button: Option<Bounds<Pixels>>,
}

/// The open popup.
pub struct Expressions {
    shell: WeakEntity<ServerShell>,
    models: Entity<ViewModels>,
    field: Field,
    tabs: Vec<PickerTab>,
    tab: PickerTab,
    emoji: Entity<ReactionPicker>,
    gifs: Option<Entity<GifPicker>>,
    stickers: Option<Entity<StickerPicker>>,
    focus: FocusHandle,
    /// The blocks of the tabs, whose arrow keys change the tab.
    stops: Vec<FocusHandle>,
    _gifs_off: Option<Subscription>,
    _locked: Option<Subscription>,
}

impl Expressions {
    pub(super) fn open(
        shell: WeakEntity<ServerShell>,
        models: Entity<ViewModels>,
        field: Field,
        emoji: Entity<ReactionPicker>,
        tab: PickerTab,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        cx.new(|cx| {
            // A server that says it offers no GIFs says so in the tab, which
            // is gone the next time.
            let off = GifDesk::get(cx).map(|d| cx.observe(&d.saved, |_, _, cx| cx.notify()));
            // Its box was locked meanwhile: nothing may be put in it.
            let locked = field
                .message_box
                .upgrade()
                .map(|b| cx.observe_in(&b, window, Self::close_if_locked));
            let tabs = PickerTab::offered(field.session, cx);
            let stops = tabs.iter().map(|_| cx.focus_handle()).collect();
            let mut popup = Self {
                shell,
                models,
                tabs,
                field,
                tab,
                emoji,
                gifs: None,
                stickers: None,
                focus: cx.focus_handle(),
                stops,
                _gifs_off: off,
                _locked: locked,
            };
            popup.show(tab, window, cx);
            popup
        })
    }

    /// Closes the popup when its box was locked.
    fn close_if_locked(
        &mut self,
        _: Entity<MessageBox>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.field.composer.is_locked() {
            let shell = self.shell.clone();
            window.defer(cx, move |window, cx| {
                drop(shell.update(cx, |s, cx| s.close_reaction_picker(window, cx)));
            });
        }
    }

    /// The tab on show.
    pub fn tab(&self) -> PickerTab {
        self.tab
    }

    /// The tabs there are, in order.
    pub fn tabs(&self) -> &[PickerTab] {
        &self.tabs
    }

    /// The GIFs, once their tab was open (tests).
    pub fn gifs(&self) -> Option<&Entity<GifPicker>> {
        self.gifs.as_ref()
    }

    /// The stickers, once their tab was open (tests).
    pub fn stickers(&self) -> Option<&Entity<StickerPicker>> {
        self.stickers.as_ref()
    }

    /// Whether the keyboard is in the popup.
    pub(super) fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
    }

    /// Shows `tab`, and its search takes the keys.
    fn show(&mut self, tab: PickerTab, window: &mut Window, cx: &mut Context<Self>) {
        self.switch(tab, window, cx);
        self.focus_panel(window, cx);
    }

    fn switch(&mut self, tab: PickerTab, window: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        let session = self.field.session;
        match tab {
            PickerTab::Gifs if self.gifs.is_none() => {
                let key = self.models.read(cx).server_key(session, cx).cloned();
                let (shell, field) = (self.shell.clone(), self.field.clone());
                self.gifs = key.map(|key| {
                    let on_pick: super::gif_picker::OnPick = Rc::new(move |gif, window, cx| {
                        picked(&shell, &field, window, cx, |b, window, cx| {
                            b.pick_gif(gif, window, cx)
                        });
                    });
                    GifPicker::new(self.shell.clone(), session, key, on_pick, window, cx)
                });
            }
            PickerTab::Stickers if self.stickers.is_none() => {
                let (shell, field) = (self.shell.clone(), self.field.clone());
                let on_pick: super::sticker_picker::OnPick = Rc::new(move |s, window, cx| {
                    picked(&shell, &field, window, cx, |b, window, cx| {
                        b.send_sticker(&s, window, cx)
                    });
                });
                let models = self.models.clone();
                self.stickers = Some(StickerPicker::new(models, session, on_pick, window, cx));
            }
            _ => {}
        }
        cx.notify();
    }

    fn focus_panel(&self, window: &mut Window, cx: &mut App) {
        match self.tab {
            PickerTab::Emoji => self.emoji.read(cx).search().clone().focus(window, cx),
            PickerTab::Gifs => {
                if let Some(p) = &self.gifs {
                    p.clone().update(cx, |p, cx| p.focus(window, cx));
                }
            }
            PickerTab::Stickers => {
                if let Some(p) = &self.stickers {
                    p.clone().update(cx, |p, cx| p.focus(window, cx));
                }
            }
        }
    }

    /// A key while the popup is open; returns whether it was used.
    pub(super) fn key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.stops.iter().any(|stop| stop.is_focused(window)) {
            return match self.tab {
                PickerTab::Emoji => (self.emoji).update(cx, |p, cx| p.key(key, window, cx)),
                PickerTab::Gifs => (self.gifs.clone())
                    .is_some_and(|p| p.update(cx, |p, cx| p.key(key, window, cx))),
                PickerTab::Stickers => (self.stickers.clone())
                    .is_some_and(|p| p.update(cx, |p, cx| p.key(key, window, cx))),
            };
        }
        let (at, last) = (
            self.tabs.iter().position(|t| *t == self.tab).unwrap_or(0),
            self.tabs.len() - 1,
        );
        let to = match key {
            "right" => (at + 1) % self.tabs.len(),
            "left" => at.checked_sub(1).unwrap_or(last),
            "home" => 0,
            "end" => last,
            "enter" | "space" | "down" => {
                self.focus_panel(window, cx);
                return true;
            }
            _ => return false,
        };
        self.switch(self.tabs[to], window, cx);
        if let Some(stop) = self.stops.get(to) {
            window.focus(stop, cx);
        }
        true
    }

    fn tab_row(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = Theme::of(cx).colors;
        let chosen = self.tabs.iter().position(|t| *t == self.tab).unwrap_or(0);
        let me = cx.entity().downgrade();
        let control = (self.tabs.iter())
            .fold(Segments::new("picker-tab", chosen), |control, tab| {
                control.segment(tab.id(), Text::new(tab.label()).resolve())
            })
            .focus(&self.stops)
            .on_pick(move |i, window, cx| {
                drop(me.update(cx, |p, cx| {
                    if let Some(&tab) = p.tabs.get(i) {
                        p.show(tab, window, cx);
                    }
                }));
            });
        div()
            .flex_none()
            .flex()
            .px(px(8.))
            .py(px(6.))
            .bg(c.bg_secondary)
            .border_b_1()
            .border_color(c.border)
            .child(control)
    }
}

/// Hands a pick to the message box, closes the popup and gives the box the
/// focus; `give` answers whether a message went out.
fn picked(
    shell: &WeakEntity<ServerShell>,
    field: &Field,
    window: &mut Window,
    cx: &mut App,
    give: impl FnOnce(&mut MessageBox, &mut Window, &mut Context<MessageBox>) -> bool,
) {
    let sent = (field.message_box).update(cx, |b, cx| give(b, window, cx));
    let place = field.message_box.read_with(cx, |b, _| b.place());
    shell
        .update(cx, |s, cx| {
            s.close_reaction_picker(window, cx);
            let to = place.ok().flatten().filter(|_| matches!(sent, Ok(true)));
            if let Some(p) = to.and_then(|(_, channel)| s.shown(channel, cx)) {
                p.list.update(cx, MessageList::scroll_to_end);
            }
        })
        .ok();
    drop((field.message_box).update(cx, |b, cx| b.focus_box(window, cx)));
}

impl Render for Expressions {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A dialog the popup opened lies under it: the popup waits.
        let covered = (self.shell)
            .read_with(cx, |s, cx| s.overlay.read(cx).depth() > 0)
            .unwrap_or(false);
        if covered {
            return div().into_any_element();
        }
        let panel: Option<AnyView> = match self.tab {
            PickerTab::Emoji => Some(self.emoji.clone().into()),
            PickerTab::Gifs => self.gifs.clone().map(Into::into),
            PickerTab::Stickers => self.stickers.clone().map(Into::into),
        };
        let body = div()
            .track_focus(&self.focus)
            // The search field keeps the keys after a press beside it.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .size_full()
            .flex()
            .flex_col()
            .child(self.tab_row(cx))
            .child(div().flex_1().min_h_0().children(panel));
        picker_frame(
            "expression-popup",
            &self.shell,
            (
                match self.field.button {
                    Some(_) => (Anchor::BottomCenter, self.field.at),
                    None => (Anchor::BottomRight, self.field.at),
                },
                self.field.button,
            ),
            456.,
            body,
            window,
            cx,
        )
        .into_any_element()
    }
}

impl ServerShell {
    /// Opens the popup of the message box `field` on `tab`, or on the emoji
    /// where the server has nothing for that tab. A press on the button of
    /// the tab on show has closed it already, and does not open it again.
    pub(crate) fn open_expressions(
        &mut self,
        field: Field,
        tab: PickerTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shut = self.picker_shut_at.take();
        if shut == Some((window.mouse_position(), Some(tab))) {
            drop((field.message_box).update(cx, |b, cx| b.focus_box(window, cx)));
            return;
        }
        let tab = if PickerTab::offered(field.session, cx).contains(&tab) {
            tab
        } else {
            PickerTab::Emoji
        };
        let back = (field.message_box)
            .read_with(cx, |b, cx| b.box_handle(cx))
            .ok();
        let (shell, models) = (cx.entity().downgrade(), self.models.clone());
        let emoji = ReactionPicker::open(
            shell.clone(),
            models.clone(),
            Rc::clone(&self.names),
            Target::Field(field.composer.clone(), field.session),
            window,
            cx,
        );
        let popup = Expressions::open(shell, models, field, emoji.clone(), tab, window, cx);
        let focus = emoji.read(cx).focus().clone();
        self.reaction_picker = Some(OpenPicker {
            view: emoji,
            focus,
            popup: Some(popup),
            back,
        });
        cx.notify();
    }

    /// Ctrl+G: the GIFs over the message box in use, or away with them.
    pub(super) fn toggle_gifs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(popup) = self.expressions().cloned() {
            if popup.read(cx).tab() == PickerTab::Gifs {
                self.close_reaction_picker(window, cx);
            } else if popup.read(cx).tabs().contains(&PickerTab::Gifs) {
                popup.update(cx, |p, cx| p.show(PickerTab::Gifs, window, cx));
            }
            return;
        }
        if self.overlay.read(cx).depth() > 0 {
            return;
        }
        let tray = self.key_tray(window, cx);
        let Some(field) = tray.read(cx).field() else {
            return;
        };
        if PickerTab::offered(field.session, cx).contains(&PickerTab::Gifs) {
            self.close_reaction_picker(window, cx);
            self.open_expressions(field, PickerTab::Gifs, window, cx);
        }
    }

    /// The open popup of a message box.
    pub fn expressions(&self) -> Option<&Entity<Expressions>> {
        self.reaction_picker.as_ref()?.popup.as_ref()
    }
}
