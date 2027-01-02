//! The people picker of the "New Direct Message" and "Add People" dialogs
//! (design UI-55): a search field, the picked people under it as chips, and
//! the list. Down goes from the field into the list, Up on the first row
//! goes back; Enter or Space picks the row.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window,
    div, prelude::FluentBuilder as _, px, uniform_list,
};
use owncord_client::types::{SessionId, UserId, UserStatus};
use owncord_services::{Spot, avatar_picture};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::play_on_hover;
use owncord_ui::scroll_bar::{Bar, barred_list};
use owncord_ui::{Avatar, AvatarPicture};
use owncord_ui::{FieldEvent, Key, Text, TextField, Theme};
use owncord_viewmodel::ViewModels;

use super::status_menu::status_name;

const ROW_H: f32 = 42.;

/// One person the picker lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Candidate {
    pub(super) user: UserId,
    pub(super) name: SharedString,
    pub(super) status: UserStatus,
    username: SharedString,
    /// Where their picture is, and its name there.
    avatar: (SessionId, Option<Arc<str>>),
}

impl Candidate {
    /// Whether a search for `query`, in lower case, finds them.
    pub(super) fn matches(&self, query: &str) -> bool {
        let hit = |name: &str| name.to_lowercase().contains(query);
        hit(&self.name) || hit(&self.username)
    }

    /// Their picture as it plays at `list`.
    pub(super) fn picture(&self, list: &'static str) -> Option<AvatarPicture> {
        let (session, avatar) = &self.avatar;
        avatar_picture(*session, avatar.as_deref()?, Spot(list, self.user.get()))
    }
}

/// The members of `session` that `skip` does not name, reachable people
/// first, then by name. Nobody while the member list belongs to another
/// session.
pub(super) fn candidates(
    m: &ViewModels,
    session: SessionId,
    skip: impl Fn(UserId) -> bool,
    cx: &App,
) -> Vec<Candidate> {
    let mut out = by_name(m, session, skip, cx);
    let away = |c: &Candidate| matches!(c.status, UserStatus::Offline | UserStatus::Invisible);
    // The sort is stable.
    out.sort_by_key(away);
    out
}

/// The same in name order, which is that of the member list.
pub(super) fn by_name(
    m: &ViewModels,
    session: SessionId,
    skip: impl Fn(UserId) -> bool,
    cx: &App,
) -> Vec<Candidate> {
    let members = m.shown_members().read(cx);
    if members.session() != Some(session) {
        return Vec::new();
    }
    members
        .members()
        .iter()
        .filter(|x| !skip(x.user))
        .map(|x| Candidate {
            user: x.user,
            name: SharedString::from(Arc::clone(&x.name)),
            status: x.status(),
            username: SharedString::from(Arc::clone(&x.row.username)),
            avatar: (session, x.row.avatar.clone()),
        })
        .collect()
}

/// Who can be picked now and at most how many.
type Source = Box<dyn Fn(&App) -> (Vec<Candidate>, usize)>;

/// The same, as last asked.
type People = (Rc<Vec<Candidate>>, usize);

/// What a dialog hears of its picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PickEvent {
    /// Someone was picked or unpicked.
    Picked,
    /// Enter in the search field.
    Submit,
}

pub(super) struct PeoplePick {
    /// The start of every element's name.
    id: &'static str,
    source: Source,
    /// Until the members or the groups change: one draw asks several times.
    people: RefCell<Option<People>>,
    search: TextField,
    /// In the order they were picked; may name someone who left since.
    picked: Vec<UserId>,
    /// A request is on its way: the picks stay as they are.
    locked: bool,
    /// The row the keyboard is on.
    at: usize,
    list_focus: FocusHandle,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<gpui::Subscription>,
}

impl EventEmitter<PickEvent> for PeoplePick {}

impl PeoplePick {
    pub(super) fn new(
        id: &'static str,
        models: &Entity<ViewModels>,
        source: impl Fn(&App) -> (Vec<Candidate>, usize) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let search = TextField::new(Text::new(Key::PickerSearch), false, window, cx);
        cx.new(|cx| {
            let typing = search.subscribe(window, cx, |this: &mut Self, ev, _, cx| match ev {
                FieldEvent::Changed => {
                    this.at = 0;
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
                FieldEvent::Submit => cx.emit(PickEvent::Submit),
            });
            // Who is online and who is in the group move under the picker.
            let (members, direct) = {
                let m = models.read(cx);
                (m.shown_members().clone(), m.direct.clone())
            };
            Self {
                id,
                source: Box::new(source),
                people: RefCell::new(None),
                search,
                picked: Vec::new(),
                locked: false,
                at: 0,
                list_focus: cx.focus_handle().tab_stop(true),
                scroll: UniformListScrollHandle::new(),
                _subscriptions: vec![
                    typing,
                    cx.observe(&members, |this: &mut Self, _, cx| this.forget(cx)),
                    cx.observe(&direct, |this: &mut Self, _, cx| this.forget(cx)),
                ],
            }
        })
    }

    /// The search field, to give it the focus.
    pub(super) fn search(&self) -> TextField {
        self.search.clone()
    }

    fn focus_search(&self, window: &mut Window, cx: &mut App) {
        self.search.focus(window, cx);
    }

    pub(super) fn set_locked(&mut self, locked: bool, cx: &mut Context<Self>) {
        self.locked = locked;
        cx.notify();
    }

    fn people(&self, cx: &App) -> People {
        let mut kept = self.people.borrow_mut();
        let (people, max) = kept.get_or_insert_with(|| {
            let (people, max) = (self.source)(cx);
            (Rc::new(people), max)
        });
        (Rc::clone(people), *max)
    }

    fn forget(&mut self, cx: &mut Context<Self>) {
        self.people.take();
        cx.notify();
    }

    /// The people the search shows, by nickname or username.
    pub(super) fn listed(&self, cx: &App) -> Rc<Vec<Candidate>> {
        self.found(self.people(cx).0, cx)
    }

    fn found(&self, people: Rc<Vec<Candidate>>, cx: &App) -> Rc<Vec<Candidate>> {
        let query = self.search.value(cx).trim().to_lowercase();
        if query.is_empty() {
            return people;
        }
        let found = people.iter().filter(|p| p.matches(&query));
        Rc::new(found.cloned().collect())
    }

    /// The picks that can still be picked. Whoever left the server or joined
    /// the group meanwhile holds no slot.
    pub(super) fn picked(&self, cx: &App) -> Vec<UserId> {
        self.chosen(&self.people(cx).0)
            .into_iter()
            .map(|p| p.user)
            .collect()
    }

    fn chosen(&self, people: &[Candidate]) -> Vec<Candidate> {
        self.picked
            .iter()
            .filter_map(|u| people.iter().find(|p| p.user == *u).cloned())
            .collect()
    }

    fn toggle(&mut self, user: UserId, cx: &mut Context<Self>) {
        if self.locked {
            return;
        }
        let (people, max) = self.people(cx);
        self.picked.retain(|u| people.iter().any(|p| p.user == *u));
        if let Some(at) = self.picked.iter().position(|u| *u == user) {
            self.picked.remove(at);
        } else if self.picked.len() < max && people.iter().any(|p| p.user == user) {
            self.picked.push(user);
        } else {
            return;
        }
        cx.emit(PickEvent::Picked);
        cx.notify();
    }

    /// Down in the field: the keyboard goes to the first row.
    fn search_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.modified() || k.key != "down" || self.listed(cx).is_empty() {
            return;
        }
        window.focus(&self.list_focus, cx);
        self.go(0, cx);
        cx.stop_propagation();
    }

    fn list_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.modified() {
            return;
        }
        let list = self.listed(cx);
        let last = list.len().saturating_sub(1);
        let at = self.at.min(last);
        match k.key.as_str() {
            "up" if at == 0 => self.focus_search(window, cx),
            "up" => self.go(at - 1, cx),
            "down" => self.go((at + 1).min(last), cx),
            "home" => self.go(0, cx),
            "end" => self.go(last, cx),
            // A held key would pick and unpick in turns.
            "enter" | "space" if ev.is_held => {}
            "enter" | "space" => {
                if let Some(p) = list.get(at) {
                    self.toggle(p.user, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn go(&mut self, at: usize, cx: &mut Context<Self>) {
        self.at = at;
        self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn chips(&self, chosen: &[Candidate], cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let id = self.id;
        let chips = chosen.iter().map(|p| {
            let (user, n) = (p.user, p.user.get());
            owncord_ui::pressable(div().id(SharedString::from(format!("{id}-chip-{n}"))), cx)
                .debug_selector(move || format!("{id}-chip-{n}"))
                .max_w_full()
                .h(px(26.))
                .pl(t.space.s3)
                .pr(t.space.s2)
                .flex()
                .items_center()
                .gap(t.space.s1)
                .rounded_full()
                .bg(c.bg_active)
                .cursor_pointer()
                .hover(move |s| s.bg(c.bg_hover))
                .text_size(t.text.sm)
                .text_color(c.header_primary)
                .tooltip(owncord_ui::kit::tooltip(
                    Text::new(Key::PickerRemoveChip)
                        .arg("name", p.name.clone())
                        .resolve(),
                ))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.toggle(user, cx);
                    this.focus_search(window, cx);
                }))
                .child(div().min_w_0().truncate().child(p.name.clone()))
                .child(
                    div()
                        .flex_none()
                        .text_color(c.text_muted)
                        .child(icon(IconName::X).size(px(13.))),
                )
        });
        div()
            .mt(t.space.s2)
            .flex()
            .flex_wrap()
            .gap(t.space.s2)
            .children(chips)
            .into_any_element()
    }

    fn row(
        &self,
        i: usize,
        p: &Candidate,
        on: bool,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (id, user) = (self.id, p.user);
        let picture = p.picture(id);
        play_on_hover(div().id((id, i)), &picture)
            .debug_selector(move || format!("{id}-pick-{i}"))
            .flex_none()
            .w_full()
            .h(px(ROW_H))
            .px(t.space.s2)
            .flex()
            .items_center()
            .gap(t.space.s3)
            .rounded(t.radius.sm)
            .border_2()
            .border_color(if focused {
                c.focus_ring
            } else {
                gpui::transparent_black()
            })
            .cursor_pointer()
            .when(on, |d| d.bg(c.bg_active))
            .hover(move |s| s.bg(c.bg_hover))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.toggle(user, cx);
                // Typing goes on after a click, and Enter confirms.
                this.focus_search(window, cx);
            }))
            .child(
                Avatar::new(p.name.clone(), px(28.))
                    .picture(picture)
                    .status(p.status, c.bg_primary),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(t.text.md)
                    .text_color(c.header_primary)
                    .child(p.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(t.text.xs)
                    .text_color(if p.status == UserStatus::Online {
                        c.text_positive
                    } else {
                        c.text_muted
                    })
                    .child(status_name(p.status)),
            )
            .child(
                div()
                    .flex_none()
                    .size(px(18.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(t.radius.sm)
                    .border_1()
                    .border_color(if on { c.accent } else { c.border_control })
                    .when(on, |d| {
                        d.debug_selector(move || format!("{id}-picked-{i}"))
                            .bg(c.accent)
                            .text_color(c.on_accent)
                            .font_weight(FontWeight::BOLD)
                            .child(icon(IconName::Check).size(px(13.)))
                    }),
            )
            .into_any_element()
    }
}

impl Render for PeoplePick {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let id = self.id;
        let people = self.people(cx).0;
        let chosen = self.chosen(&people);
        let list = self.found(people, cx);
        let at = self
            .list_focus
            .is_focused(window)
            .then(|| self.at.min(list.len().saturating_sub(1)));
        let picked: Vec<UserId> = chosen.iter().map(|p| p.user).collect();
        let count = list.len();
        #[expect(clippy::cast_precision_loss, reason = "a member count")]
        let height = count as f32 * ROW_H;
        // In a low window the list gives way, not the buttons under it.
        let room = f32::from(owncord_ui::room(window).height) - 440.;
        div()
            .child(
                div()
                    .debug_selector(move || format!("{id}-search"))
                    .capture_key_down(cx.listener(Self::search_key))
                    .child(
                        self.search
                            .render_search(SharedString::from(format!("{id}-search")).into(), cx),
                    ),
            )
            .when(!chosen.is_empty(), |d| d.child(self.chips(&chosen, cx)))
            .child(
                div()
                    .id(SharedString::from(format!("{id}-list")))
                    .debug_selector(move || format!("{id}-list"))
                    .track_focus(&self.list_focus)
                    .on_key_down(cx.listener(Self::list_key))
                    .mt(t.space.s2)
                    .h(px(height.clamp(ROW_H, room.clamp(2. * ROW_H, 300.))))
                    .map(|d| {
                        if count == 0 {
                            d.child(
                                div()
                                    .debug_selector(move || format!("{id}-empty"))
                                    .p(t.space.s3)
                                    .text_size(t.text.md)
                                    .text_color(t.colors.text_muted)
                                    .child(Text::new(Key::PickerNoMatches).resolve()),
                            )
                        } else {
                            let rows = uniform_list(
                                SharedString::from(format!("{id}-rows")),
                                count,
                                cx.processor(move |this, range: Range<usize>, _, cx| {
                                    range
                                        .filter_map(|i| {
                                            let p = list.get(i)?;
                                            let on = picked.contains(&p.user);
                                            Some(this.row(i, p, on, at == Some(i), cx))
                                        })
                                        .collect()
                                }),
                            )
                            .track_scroll(&self.scroll);
                            d.child(barred_list(rows, &self.scroll, Bar::List))
                        }
                    }),
            )
    }
}
