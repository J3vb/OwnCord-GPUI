//! A profile: banner, picture, names, what they do now, about me, the
//! viewer's note and the actions. It opens beside what was pressed, with an
//! arrow to it (UI-83), or stands as a panel beside a direct message (UI-87).
//!
//! The rows and where the card goes follow J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/profiles/userProfileDeck.ts` and
//! `Client/src/features/profiles/profilePlacement.ts`.

mod buttons;
mod place;
mod rows;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnchoredPositionMode, AnyElement, App, AppContext as _, Bounds, Context, Div, Entity,
    FocusHandle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    WeakEntity, Window, anchored, deferred, div, prelude::FluentBuilder as _, px, size,
};
use owncord_services::{HidePanel, Person, Spot, banner_picture, moving_picture};
use owncord_ui::components::status_label;
use owncord_ui::dialog::popup;
use owncord_ui::kit::{FocusTrapElement as _, IconName, tooltip};
use owncord_ui::status_end::status_clears;
use owncord_ui::streamer;
use owncord_ui::theme::{ThemeTokens, parse_hex};
use owncord_ui::{Avatar, Banner, Button, Key, OverlayHost, Text, Theme, UserText};
use owncord_viewmodel::{Audience, Member, ViewModels, now_unix_ms};

pub(crate) use self::place::GAP;
use self::place::{EDGE, arrow, beside};
use self::rows::{eyebrow, status_line};
use crate::ProfileActions;
use crate::layer::{Profiles, connected, is_me, member};
use crate::note::NoteField;

pub(crate) const WIDTH: Pixels = px(320.);
/// The panel beside a direct message.
pub const PANEL_WIDTH: Pixels = px(340.);
const MINUTE: Duration = Duration::from_secs(60);
const BANNER: Pixels = px(104.);
const PICTURE: Pixels = px(76.);
/// The picture's edge, in the card's colour.
const RIM: Pixels = px(4.);

/// How a profile is shown.
pub(crate) enum Shape {
    /// As a card beside what was pressed.
    Beside(Bounds<Pixels>),
    /// As a panel, with what hides it.
    Panel(HidePanel),
}

/// An open profile.
pub struct ProfileCard {
    models: Entity<ViewModels>,
    actions: Rc<dyn ProfileActions>,
    layer: WeakEntity<Profiles>,
    /// Where the windows of the card's menus open.
    overlay: Entity<OverlayHost>,
    /// Which of its menus is open: a press beside the card is for that menu.
    menu_open: Rc<Cell<Option<&'static str>>>,
    person: Person,
    shape: Shape,
    /// Nobody writes a note about themselves.
    note: Option<Entity<NoteField>>,
    /// Whether the person's server was connected at the last look.
    connected: bool,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
    _minutes: Task<()>,
}

impl ProfileCard {
    pub(crate) fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn ProfileActions>,
        (layer, overlay): (WeakEntity<Profiles>, Entity<OverlayHost>),
        person: Person,
        shape: Shape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let note = (!is_me(models.read(cx), person, cx))
            .then(|| cx.new(|cx| NoteField::new(Rc::clone(&actions), person, window, cx)));
        let view = cx.entity_id();
        let mut _subscriptions = ViewModels::follow(&models, Audience::Everything, view, cx);
        let servers = models.read(cx).servers.clone();
        _subscriptions.push(cx.observe_in(&servers, window, |this, _, window, cx| {
            this.follow_connection(window, cx);
        }));
        // "for 23 min" goes on while the profile stands there.
        let _minutes = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(MINUTE).await;
                let there = this.update(cx, |this: &mut Self, cx| {
                    if this.plays(cx) {
                        cx.notify();
                    }
                });
                if there.is_err() {
                    break;
                }
            }
        });
        Self {
            connected: connected(models.read(cx), person, cx),
            models,
            actions,
            layer,
            overlay,
            menu_open: Rc::default(),
            person,
            shape,
            note,
            focus: cx.focus_handle(),
            _subscriptions,
            _minutes,
        }
    }

    pub(crate) fn person(&self) -> Person {
        self.person
    }

    pub(crate) fn focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }

    /// The note, on anybody's card but the viewer's own.
    pub fn note(&self) -> Option<&Entity<NoteField>> {
        self.note.as_ref()
    }

    /// Once the connection is back the note is read again.
    fn follow_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = connected(self.models.read(cx), self.person, cx);
        let before = std::mem::replace(&mut self.connected, now);
        if now && !before {
            self.read_note_again(window, cx);
        }
    }

    pub(crate) fn read_note_again(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(note) = &self.note {
            note.update(cx, |n, cx| n.ask(window, cx));
        }
    }

    pub(crate) fn closed(&mut self, cx: &mut Context<Self>) {
        let name = (member(self.models.read(cx), self.person, cx))
            .map_or_else(SharedString::default, |m| m.name.to_string().into());
        if let Some(note) = &self.note {
            note.update(cx, |n, cx| n.closed(name, cx));
        }
    }

    /// When the custom status goes: the server tells only the viewer about
    /// their own.
    fn clears(&self, member: &Member, cx: &App) -> Option<SharedString> {
        let m = self.models.read(cx);
        let until = (member.presence.custom_until_ms).filter(|_| is_me(m, self.person, cx));
        status_clears(m, until, now_unix_ms(), cx)
    }

    fn plays(&self, cx: &App) -> bool {
        member(self.models.read(cx), self.person, cx).is_some_and(|m| m.presence.activity.is_some())
    }

    /// What closes this profile.
    fn hide(&self) -> HidePanel {
        match &self.shape {
            Shape::Panel(hide) => Rc::clone(hide),
            Shape::Beside(_) => {
                let layer = self.layer.clone();
                Rc::new(move |window, cx| drop(layer.update(cx, |l, cx| l.close(window, cx))))
            }
        }
    }

    /// Escape closes the profile, unless an input method takes it.
    fn on_key(&self) -> impl Fn(&gpui::KeyDownEvent, &mut Window, &mut App) + 'static {
        let (hide, note) = (self.hide(), self.note.clone());
        move |ev, window, cx| {
            let composing = (note.as_ref()).is_some_and(|n| n.read(cx).editor().is_composing(cx));
            if ev.keystroke.key != "escape" || ev.keystroke.modifiers.modified() || composing {
                return;
            }
            cx.stop_propagation();
            hide(window, cx);
        }
    }

    /// What a button does: `f` on the profiles.
    fn on(
        &self,
        f: impl Fn(&mut Profiles, Person, &mut Window, &mut Context<Profiles>) + 'static,
    ) -> impl Fn(&mut Window, &mut App) + 'static {
        let (layer, person) = (self.layer.clone(), self.person);
        move |window, cx| drop(layer.update(cx, |l, cx| f(l, person, window, cx)))
    }

    fn top(&self, member: &Member, width: Pixels, t: &ThemeTokens, cx: &App) -> Div {
        let c = t.colors;
        let (session, row) = (self.person.session, &member.row);
        let spot = Spot("profile", member.user.get());
        let banner = (row.banner.as_deref()).and_then(|b| banner_picture(session, b, spot));
        let picture = (row.avatar.as_deref()).and_then(|a| moving_picture(session, a, spot));
        let color = (row.banner_color.as_deref())
            .and_then(parse_hex)
            .unwrap_or(c.accent);
        let status = Text::new(status_label(member.status())).resolve();
        let more = self.more(cx).map(|more| {
            div()
                .absolute()
                .top(px(8.))
                .right(px(8.))
                .rounded(t.radius.sm)
                .bg(c.bg_secondary)
                .child(more)
        });
        div()
            .relative()
            .child(Banner::new(size(width - px(2.), BANNER), color, banner))
            .child(
                div()
                    .id("profile-picture")
                    .debug_selector(|| "profile-picture".into())
                    .mt(-(PICTURE / 2. + RIM))
                    .ml(px(12.))
                    .size(PICTURE + RIM * 2.)
                    .p(RIM)
                    .rounded_full()
                    .bg(c.bg_secondary)
                    .tooltip(tooltip(status))
                    .child(
                        Avatar::new(member.name.to_string(), PICTURE)
                            .picture(picture)
                            .status(member.status(), c.bg_secondary)
                            .phone(member.presence.mobile),
                    ),
            )
            .children(more)
    }
}

impl Render for ProfileCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let m = self.models.read(cx);
        let (Some(member), Some(list)) = (
            member(m, self.person, cx),
            m.members_of(self.person.session, cx),
        ) else {
            return div().into_any_element();
        };
        let words = |text: &str| UserText::new(text.to_owned()).0;
        let custom = member.presence.custom_status.as_deref();
        let about = member.row.about.as_deref();
        let filled = |s: &&str| !s.trim().is_empty();
        let docked = matches!(self.shape, Shape::Panel(_));
        let handle = Text::new(Key::ProfileHandle).arg("username", words(&member.row.username));
        let content = div()
            .px(px(16.))
            .pt(px(8.))
            .pb(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .child(
                        div()
                            .debug_selector(|| "profile-name".into())
                            .truncate()
                            .text_size(t.text.between(17.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.header_primary)
                            .child(words(&member.name)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_color(c.text_muted)
                            .child(handle.resolve()),
                    )
                    .when(docked, |d| d.child(status_line(member, &t))),
            )
            .children(custom.filter(filled).map(|status| {
                div()
                    .debug_selector(|| "profile-custom-status".into())
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(t.radius.sm)
                    .bg(c.bg_tertiary)
                    .child(streamer::line(status, cx).0)
                    .children(self.clears(member, cx).map(|clears| {
                        div()
                            .debug_selector(|| "profile-status-clears".into())
                            .text_size(t.text.xs)
                            .text_color(c.text_muted)
                            .child(clears)
                    }))
            }))
            .child(self.rows(member, list, &t, cx))
            .children(about.filter(filled).map(|about| {
                div()
                    .debug_selector(|| "profile-about".into())
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(eyebrow(Key::PersonAbout, &t))
                    .child(div().child(streamer::written(about, cx)))
            }))
            .children(self.note.clone().map(|note| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(eyebrow(Key::PersonNote, &t))
                    .child(note)
            }))
            .child(self.actions(cx));
        match &self.shape {
            Shape::Beside(beside) => self.card(*beside, member, content, window, cx),
            Shape::Panel(hide) => self.panel(Rc::clone(hide), member, content, cx),
        }
    }
}

impl ProfileCard {
    fn card(
        &self,
        anchor: Bounds<Pixels>,
        member: &Member,
        content: Div,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let t = Theme::of(cx);
        let window_size = window.viewport_size();
        let place = beside(anchor, window_size.width);
        let hide = self.hide();
        let card = popup(t)
            .id("profile-card")
            .debug_selector(|| "profile-card".into())
            .w(WIDTH)
            .max_h(window_size.height - EDGE * 2.)
            .overflow_y_scroll()
            .text_size(t.text.sm)
            .text_color(t.colors.text_normal)
            .capture_key_down(self.on_key())
            .on_mouse_down_out({
                let menu_open = Rc::clone(&self.menu_open);
                move |_, window, cx| {
                    if menu_open.get().is_none() {
                        hide(window, cx);
                    }
                }
            })
            .child(self.top(member, WIDTH, t, cx))
            .child(content)
            // Escape closes it only while the keyboard is inside.
            .focus_trap("profile-card-trap", &self.focus);
        deferred(
            anchored()
                .position_mode(AnchoredPositionMode::Window)
                .anchor(place.corner)
                .position(place.at)
                .snap_to_window_with_margin(EDGE)
                .child(div().relative().child(card).child(arrow(anchor, place, t))),
        )
        .with_priority(1)
        .into_any_element()
    }

    /// The column beside a direct message, as wide as its place.
    fn panel(&self, hide: HidePanel, member: &Member, content: Div, cx: &App) -> AnyElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let close = Button::icon(
            "profile-panel-close",
            IconName::X,
            Text::new(Key::PersonPanelClose),
        )
        .small()
        .on_click(move |window, cx| hide(window, cx));
        div()
            .debug_selector(|| "profile-panel".into())
            .track_focus(&self.focus)
            .capture_key_down(self.on_key())
            .relative()
            .size_full()
            .rounded(t.radius.lg)
            .overflow_hidden()
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .text_size(t.text.sm)
            .text_color(c.text_normal)
            .child(
                div()
                    .id("profile-panel-rows")
                    .size_full()
                    .overflow_y_scroll()
                    .child(self.top(member, PANEL_WIDTH, t, cx))
                    .child(content),
            )
            .child(
                div()
                    .debug_selector(|| "profile-panel-close".into())
                    .absolute()
                    .top(px(8.))
                    .right(px(8.))
                    .rounded(t.radius.sm)
                    .bg(c.bg_secondary)
                    .child(close),
            )
            .into_any_element()
    }
}
