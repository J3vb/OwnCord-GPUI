//! Who posted the files of the media window (UI-98): a button with the name,
//! and under it the members with a search over them. The keyboard stays in
//! the search; Up and Down move along the rows and Enter takes one.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, UniformListScrollHandle, Window,
    div, prelude::FluentBuilder as _, px, uniform_list,
};
use owncord_client::types::{SessionId, UserId};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::scroll_bar::{Bar, barred_list};
use owncord_ui::{
    Avatar, Button, ButtonKind, FieldEvent, Key, Text, TextField, Theme, UserText, play_on_hover,
};
use owncord_viewmodel::ViewModels;

use super::super::people_pick::{Candidate, by_name};

const WIDTH: f32 = 248.;
const ROW_H: f32 = 32.;
/// The least and the most rows on screen.
const ROWS: (f32, f32) = (3., 9.);
/// What a window keeps for all but the rows, px.
const AROUND: f32 = 340.;

/// Somebody was picked, or everybody (`None`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Picked(pub(super) Option<UserId>);

pub(super) struct PostedBy {
    models: Entity<ViewModels>,
    session: SessionId,
    picked: Option<UserId>,
    open: bool,
    search: TextField,
    /// While the list is open: whom the search finds, and "Anyone" (`None`)
    /// first while nothing is typed.
    rows: Rc<[Option<Candidate>]>,
    /// The row Enter takes.
    at: usize,
    scroll: UniformListScrollHandle,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<Picked> for PostedBy {}

impl PostedBy {
    pub(super) fn new(
        models: Entity<ViewModels>,
        session: SessionId,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let search = TextField::new(Text::new(Key::MediaFindPerson), false, window, cx);
        let members = models.read(cx).shown_members().clone();
        cx.new(|cx| Self {
            models,
            session,
            picked: None,
            open: false,
            rows: Rc::default(),
            at: 0,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: [
                search.subscribe(window, cx, |this: &mut Self, event, _, cx| match event {
                    FieldEvent::Changed => {
                        this.list(cx);
                        this.go(0, ScrollStrategy::Top, cx);
                    }
                    FieldEvent::Submit => this.pick(this.at, cx),
                }),
                cx.observe(&members, Self::members_changed),
            ],
            search,
        })
    }

    /// Whether the list of people is open.
    pub(super) fn choosing(&self) -> bool {
        self.open
    }

    /// Reads the rows again.
    fn list(&mut self, cx: &App) {
        let query = self.search.value(cx).trim().to_lowercase();
        let people = by_name(self.models.read(cx), self.session, |_| false, cx).into_iter();
        self.rows = if query.is_empty() {
            std::iter::once(None).chain(people.map(Some)).collect()
        } else {
            people.filter(|p| p.matches(&query)).map(Some).collect()
        };
    }

    /// The same person stays under the keyboard while others come and go.
    fn members_changed(
        &mut self,
        _: Entity<owncord_viewmodel::MemberList>,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        if !self.open {
            return;
        }
        let user = |row: &Option<Candidate>| row.as_ref().map(|p| p.user);
        let on = self.rows.get(self.at).map(user);
        self.list(cx);
        let now = self.rows.iter().position(|row| Some(user(row)) == on);
        self.at = now.unwrap_or(self.at.min(self.rows.len().saturating_sub(1)));
    }

    fn set_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open = open;
        if !open {
            self.rows = Rc::default();
            cx.notify();
            return;
        }
        self.search.set_value("", window, cx);
        self.search.focus(window, cx);
        self.list(cx);
        let picked = |row: &Option<Candidate>| row.as_ref().map(|p| p.user) == self.picked;
        let at = self.rows.iter().position(picked).unwrap_or_default();
        self.go(at, ScrollStrategy::Center, cx);
    }

    fn go(&mut self, at: usize, how: ScrollStrategy, cx: &mut Context<Self>) {
        self.at = at;
        self.scroll.scroll_to_item(at, how);
        cx.notify();
    }

    fn pick(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(at) else {
            return;
        };
        self.picked = row.as_ref().map(|p| p.user);
        self.open = false;
        self.rows = Rc::default();
        cx.emit(Picked(self.picked));
        cx.notify();
    }

    fn key(&mut self, ev: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        // The arrows belong to an input method while it composes.
        if k.modifiers.modified() || self.search.is_composing(cx) {
            return;
        }
        let at = match k.key.as_str() {
            "up" => self.at.saturating_sub(1),
            "down" => (self.at + 1).min(self.rows.len().saturating_sub(1)),
            _ => return,
        };
        self.go(at, ScrollStrategy::Nearest, cx);
        cx.stop_propagation();
    }

    fn row(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let person = self.rows.get(at)?.as_ref();
        let picture = person.and_then(|p| p.picture("media-from"));
        let name = match person {
            Some(p) => UserText::new(p.name.clone()).0,
            None => Text::new(Key::MediaAnyone).resolve(),
        };
        let face = match person {
            Some(p) => Avatar::new(p.name.clone(), px(20.))
                .picture(picture.clone())
                .into_any_element(),
            None => div()
                .flex_none()
                .size(px(20.))
                .rounded_full()
                .border_1()
                .border_dashed()
                .border_color(c.text_muted)
                .into_any_element(),
        };
        let row = play_on_hover(div().id(("media-from-row", at)), &picture)
            .debug_selector(move || format!("media-from-{at}"))
            .w_full()
            .h(px(ROW_H))
            .px(t.space.s2)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .rounded(t.radius.sm)
            .cursor_pointer()
            .when(at == self.at, |d| d.bg(c.bg_active))
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(move |this, _, _, cx| this.pick(at, cx)))
            .child(face)
            .child(div().flex_1().min_w_0().truncate().child(name))
            .when(person.map(|p| p.user) == self.picked, |d| {
                d.child(
                    icon(IconName::Check)
                        .flex_none()
                        .size(px(14.))
                        .text_color(c.accent_text),
                )
            });
        Some(row.into_any_element())
    }

    /// The search and the rows in view.
    fn panel(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let count = self.rows.len();
        let room = (f32::from(window.viewport_size().height) - AROUND) / ROW_H;
        let most = room.floor().clamp(ROWS.0, ROWS.1);
        #[expect(clippy::cast_precision_loss, reason = "a member count")]
        let height = ROW_H * (count as f32).min(most);
        let rows = if count == 0 {
            div()
                .debug_selector(|| "media-from-none".into())
                .p(t.space.s2)
                .text_color(c.text_muted)
                .child(Text::new(Key::PickerNoMatches).resolve())
        } else {
            let rows = cx.processor(|this: &mut Self, range: Range<usize>, _, cx| {
                range.filter_map(|at| this.row(at, cx)).collect()
            });
            let list = uniform_list("media-from-rows", count, rows).track_scroll(&self.scroll);
            let list = barred_list(list, &self.scroll, Bar::List);
            div().h(px(height)).child(list)
        };
        div()
            .debug_selector(|| "media-from-list".into())
            .w(px(WIDTH))
            .flex()
            .flex_col()
            .gap(px(6.))
            .text_size(t.text.sm)
            .text_color(c.text_normal)
            .capture_key_down(cx.listener(Self::key))
            .child(self.search.render_search("media-from-search".into(), cx))
            .child(rows)
            .into_any_element()
    }

    /// The name on the button; empty for somebody who left.
    fn shown(&self, cx: &App) -> SharedString {
        let Some(user) = self.picked else {
            return Text::new(Key::MediaAnyone).resolve();
        };
        let members = self.models.read(cx).shown_members().read(cx);
        let here = members.session() == Some(self.session);
        let member = members.member(user).filter(|_| here);
        member.map_or_else(SharedString::default, |m| Arc::clone(&m.name).into())
    }
}

impl Render for PostedBy {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (me, panel) = (cx.weak_entity(), cx.weak_entity());
        let name = UserText::new(self.shown(cx));
        let button = Button::user("media-from", ButtonKind::Secondary, name)
            .small()
            .caret()
            .with_popover(
                self.open,
                move |open, window, cx| {
                    me.update(cx, |this, cx| this.set_open(open, window, cx))
                        .ok();
                },
                move |window, cx| {
                    let panel = panel.update(cx, |this, cx| this.panel(window, cx));
                    div().children(panel.ok())
                },
            );
        div().debug_selector(|| "media-from".into()).child(button)
    }
}
