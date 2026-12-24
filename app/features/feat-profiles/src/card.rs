//! A profile: banner, picture, names, what they do now, about me, the
//! viewer's note and the actions. It opens beside what was pressed, with an
//! arrow to it (UI-83), or stands as a panel beside a direct message (UI-87).
//!
//! The rows and where the card goes follow J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/profiles/userProfileDeck.ts` and
//! `Client/src/features/profiles/profilePlacement.ts`.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Anchor, AnchoredPositionMode, AnyElement, App, AppContext as _, Bounds, Context, Div, Entity,
    FocusHandle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder,
    Pixels, Point, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, WeakEntity, Window, anchored, canvas, deferred, div, point,
    prelude::FluentBuilder as _, px, size,
};
use owncord_services::{HidePanel, Person, Spot, banner_picture, moving_picture, people_chat};
use owncord_ui::components::{status_color, status_label};
use owncord_ui::dialog::popup;
use owncord_ui::kit::{FocusTrapElement as _, IconName, MenuSide, tooltip};
use owncord_ui::theme::{ThemeTokens, parse_hex};
use owncord_ui::{
    Avatar, Banner, Button, ButtonKind, Key, MenuHandler, MenuItem, OverlayHost, Text, Theme,
    UserText,
};
use owncord_viewmodel::profile::Joined;
use owncord_viewmodel::{Audience, Member, MemberList, ViewModels};

use crate::note::NoteField;
use crate::{ProfileActions, Profiles, is_me, member, talk_off};

const WIDTH: Pixels = px(320.);
/// The panel beside a direct message.
pub const PANEL_WIDTH: Pixels = px(340.);
const BANNER: Pixels = px(104.);
const PICTURE: Pixels = px(76.);
/// The picture's edge, in the card's colour.
const RIM: Pixels = px(4.);
/// Space kept to the window's edges.
const EDGE: Pixels = px(8.);
/// Space to what the card points at; the arrow lies in it.
const GAP: Pixels = px(10.);
/// How near the arrow comes to the card's corners.
const ARROW_INSET: Pixels = px(18.);
const ARROW: Pixels = px(7.);

/// How a profile is shown.
pub(crate) enum Shape {
    /// As a card beside what was pressed.
    Beside(Bounds<Pixels>),
    /// As a panel, with what hides it.
    Panel(HidePanel),
}

/// Where the card goes.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    /// The card's own corner that lies at `at`.
    corner: Anchor,
    at: Point<Pixels>,
}

/// Beside `anchor` in a window `width` wide: to its right when the card fits
/// there, else to its left, else on the side with more room.
fn beside(anchor: Bounds<Pixels>, width: Pixels) -> Place {
    let fits_right = anchor.right() + GAP + WIDTH <= width - EDGE;
    let fits_left = anchor.left() - GAP - WIDTH >= EDGE;
    let roomier = width - anchor.right() >= anchor.left();
    if fits_right || (!fits_left && roomier) {
        Place {
            corner: Anchor::TopLeft,
            at: point(anchor.right() + GAP, anchor.top()),
        }
    } else {
        Place {
            corner: Anchor::TopRight,
            at: point(anchor.left() - GAP, anchor.top()),
        }
    }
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
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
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
        let _subscriptions = ViewModels::follow(&models, Audience::Everything, view, cx);
        Self {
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

    pub(crate) fn closed(&mut self, cx: &mut Context<Self>) {
        if let Some(note) = &self.note {
            note.update(cx, NoteField::closed);
        }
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

    /// `button` opens the menu `items` builds; nothing when that is empty
    /// now, and in the panel (UI-121).
    fn menu(
        &self,
        id: &'static str,
        button: Button,
        items: impl Fn(&App) -> Vec<MenuItem> + 'static,
        cx: &App,
    ) -> Option<AnyElement> {
        let open = Rc::clone(&self.menu_open);
        let closed = move |open: &Cell<_>| {
            if open.get() == Some(id) {
                open.set(None);
            }
        };
        if matches!(self.shape, Shape::Panel(_)) {
            return None;
        }
        if items(cx).is_empty() {
            // Its menu went with it.
            closed(&open);
            return None;
        }
        let toggled = move |on, _: &mut Window, _: &mut App| {
            if on {
                open.set(Some(id));
            } else {
                closed(&open);
            }
        };
        let button = button.with_menu_at(MenuSide::Below, items, toggled);
        let named = div().debug_selector(move || id.into());
        Some(named.child(button).into_any_element())
    }

    /// The roles they have, and the menu that changes them.
    fn roles(
        &self,
        member: &Member,
        list: &MemberList,
        t: &ThemeTokens,
        cx: &App,
    ) -> Option<AnyElement> {
        let chips = role_chips(member, list, t);
        let (actions, person) = (Rc::clone(&self.actions), self.person);
        let label = Text::new(Key::PersonChangeRoles);
        let button = Button::icon("profile-roles-button", IconName::Plus, label);
        let change = self.menu(
            "profile-roles",
            button,
            move |cx| actions.roles(person, cx),
            cx,
        );
        (!chips.is_empty() || change.is_some()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .children(chips)
                .children(change)
                .into_any_element()
        })
    }

    /// Reporting and moderating them; the card closes for the window.
    fn more(&self, cx: &App) -> Option<AnyElement> {
        let (actions, person) = (Rc::clone(&self.actions), self.person);
        let (layer, overlay) = (self.layer.clone(), self.overlay.clone());
        let close: MenuHandler =
            Rc::new(move |window, cx| drop(layer.update(cx, |l, cx| l.close(window, cx))));
        let items = move |cx: &App| {
            let items = actions.moderate(person, &overlay, cx).into_iter();
            items.map(|i| i.after(&close)).collect()
        };
        let label = Text::new(Key::PersonMore);
        let button = Button::icon("profile-more-button", IconName::Ellipsis, label);
        self.menu("profile-more", button, items, cx)
    }

    fn rows(&self, member: &Member, list: &MemberList, t: &ThemeTokens, cx: &App) -> Div {
        let c = t.colors;
        let m = self.models.read(cx);
        let muted = |text: SharedString| div().text_color(c.text_muted).child(text);
        let row = |id: &'static str, label: Key, value: AnyElement| {
            div()
                .debug_selector(move || id.into())
                .flex()
                .items_start()
                .child(
                    eyebrow(label, t)
                        .w(px(72.))
                        .flex_none()
                        .line_height(px(20.)),
                )
                .child(div().flex_1().min_w_0().line_height(px(20.)).child(value))
        };
        let joined = (member.row.created_at.as_deref())
            .and_then(|at| Joined::of(at, m.times.read(cx), m.tz()))
            .map(|j| {
                let ago = format!("\u{00B7} {}", age(&j).resolve());
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(4.))
                    .child(SharedString::from(j.date))
                    .child(muted(ago.into()))
                    .into_any_element()
            });
        let room = m.tree_of(self.person.session, cx).and_then(|tree| {
            let channel = *tree.voice_places().get(&member.user)?;
            Some(tree.channel(channel)?.name.to_string())
        });
        let voice = room.map_or_else(
            || muted(Text::new(Key::PersonNoVoice).resolve()),
            |room| div().truncate().child(UserText::new(room).0),
        );
        let p = &member.presence;
        let playing = match (&p.activity, &p.listening) {
            (Some(game), _) => {
                let since = playing_for(game.started_at_ms, unix_ms()).resolve();
                div()
                    .flex()
                    .gap_x(px(4.))
                    .child(
                        div()
                            .truncate()
                            .child(UserText::new(game.name.to_string()).0),
                    )
                    .child(muted(format!("\u{00B7} {since}").into()).flex_none())
            }
            (None, Some(song)) => {
                let song = UserText::new(song.title.to_string()).0;
                let text = Text::new(Key::MemberListening).arg("song", song);
                div().truncate().child(text.resolve())
            }
            (None, None) => muted(Text::new(Key::PersonNoGame).resolve()),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(
                self.roles(member, list, t, cx)
                    .map(|roles| row("profile-role", Key::PersonRole, roles)),
            )
            .children(joined.map(|at| row("profile-joined", Key::PersonJoined, at)))
            .child(row(
                "profile-voice",
                Key::PersonVoice,
                voice.into_any_element(),
            ))
            .child(row(
                "profile-playing",
                Key::PersonPlaying,
                playing.into_any_element(),
            ))
    }

    /// The buttons under a profile: what the viewer can do with this person.
    fn actions(&self, cx: &App) -> Div {
        let m = self.models.read(cx);
        let row = div().flex().items_center().gap(px(6.));
        let shown = |id: &'static str, why: Option<Key>, button: Button| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .when_some(why, |d, why| d.tooltip(tooltip(Text::new(why).resolve())))
                .child(button.disabled(why.is_some()))
        };
        if is_me(m, self.person, cx) {
            let edit = Button::new(
                "profile-edit-button",
                ButtonKind::Secondary,
                Text::new(Key::EditProfile),
            )
            .leading_icon(IconName::Pencil)
            .on_click(self.on(|l, _, window, cx| l.edit_own(window, cx)));
            return row.child(shown("profile-edit", None, edit));
        }
        let blocked = (m.blocks.read(cx)).is_blocked(self.person.session, self.person.user);
        let block = Text::new(if blocked {
            Key::PersonUnblock
        } else {
            Key::PersonBlock
        });
        // Beside the direct message itself, writing and calling are there.
        if matches!(self.shape, Shape::Panel(_)) {
            let block = Button::new("profile-block-button", ButtonKind::Secondary, block)
                .leading_icon(IconName::Ban)
                .on_click(self.on(Profiles::toggle_block));
            return row.child(shown("profile-block", None, block));
        }
        let off = talk_off(m, self.person, cx);
        let mention_off = people_chat(cx)
            .is_none_or(|chat| !chat.can_mention(self.person, cx))
            .then_some(Key::PersonMentionOff);
        row.child(shown(
            "profile-message",
            off,
            Button::new(
                "profile-message-button",
                ButtonKind::Primary,
                Text::new(Key::PersonMessage),
            )
            .leading_icon(IconName::Send)
            .on_click(self.on(Profiles::message)),
        ))
        .child(shown(
            "profile-call",
            off,
            Button::new(
                "profile-call-button",
                ButtonKind::Secondary,
                Text::new(Key::PersonCall),
            )
            .leading_icon(IconName::Phone)
            .on_click(self.on(Profiles::call)),
        ))
        .child(div().flex_1())
        .child(shown(
            "profile-mention",
            mention_off,
            Button::icon(
                "profile-mention-button",
                IconName::AtSign,
                Text::new(Key::PersonMention),
            )
            .on_click(self.on(Profiles::mention)),
        ))
        .child(shown(
            "profile-block",
            None,
            Button::icon("profile-block-button", IconName::Ban, block)
                .on_click(self.on(Profiles::toggle_block)),
        ))
    }
}

fn eyebrow(label: Key, t: &ThemeTokens) -> Div {
    div()
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .child(Text::new(label).resolve())
}

fn age(j: &Joined) -> Text {
    let (years, months) = (j.years.to_string(), j.months.to_string());
    match (j.years, j.months) {
        (0, 0) => Text::new(Key::PersonAgeNew),
        (0, _) => Text::new(Key::PersonAgeMonths).arg("months", months),
        (_, 0) => Text::new(Key::PersonAgeYears).arg("years", years),
        _ => Text::new(Key::PersonAge)
            .arg("years", years)
            .arg("months", months),
    }
}

/// The roles of `member`, the highest first.
fn role_chips(member: &Member, list: &MemberList, t: &ThemeTokens) -> Vec<Div> {
    let c = t.colors;
    let mut roles: Vec<_> = (list.roles().iter())
        .filter(|r| !r.is_default && member.row.role_ids.contains(&r.id))
        .collect();
    roles.sort_by_key(|r| std::cmp::Reverse(r.position));
    roles
        .iter()
        .map(|r| {
            let color = r.color.as_deref().and_then(parse_hex);
            div()
                .max_w_full()
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(t.radius.sm)
                .bg(c.bg_tertiary)
                .child(
                    div()
                        .flex_none()
                        .size(px(9.))
                        .rounded_full()
                        .bg(color.unwrap_or(c.text_muted)),
                )
                .child(div().truncate().child(UserText::new(r.name.to_string()).0))
        })
        .collect()
}

/// The arrow from the card's edge to the middle of `anchor`; it learns where
/// the card is when it is drawn.
fn arrow(anchor: Bounds<Pixels>, place: Place, t: &ThemeTokens) -> impl IntoElement + use<> {
    let (fill, line) = (t.colors.bg_secondary, t.colors.border);
    canvas(
        |_, _, _| {},
        move |card, (), window, _| {
            let low = (card.bottom() - ARROW_INSET).max(card.top() + ARROW_INSET);
            let y = anchor.center().y.clamp(card.top() + ARROW_INSET, low);
            let (x, out) = match place.corner {
                Anchor::TopLeft => (card.left() + px(1.), -ARROW),
                _ => (card.right() - px(1.), ARROW),
            };
            let corners = [point(x, y - ARROW), point(x + out, y), point(x, y + ARROW)];
            let mut shape = PathBuilder::fill();
            let mut edge = PathBuilder::stroke(px(1.));
            for (i, corner) in corners.into_iter().enumerate() {
                if i == 0 {
                    shape.move_to(corner);
                    edge.move_to(corner);
                } else {
                    shape.line_to(corner);
                    edge.line_to(corner);
                }
            }
            if let (Ok(shape), Ok(edge)) = (shape.build(), edge.build()) {
                window.paint_path(shape, fill);
                window.paint_path(edge, line);
            }
        },
    )
    .absolute()
    .inset_0()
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
                            .text_size(px(17.))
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
                    .child(words(status))
            }))
            .child(self.rows(member, list, &t, cx))
            .children(about.filter(filled).map(|about| {
                div()
                    .debug_selector(|| "profile-about".into())
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(eyebrow(Key::PersonAbout, &t))
                    .child(div().child(words(about)))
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

/// The status in words, with its dot.
fn status_line(member: &Member, t: &ThemeTokens) -> Div {
    let status = member.status();
    div()
        .debug_selector(|| "profile-status".into())
        .pt(px(4.))
        .flex()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .flex_none()
                .size(px(8.))
                .rounded_full()
                .bg(status_color(status, &t.colors)),
        )
        .child(Text::new(status_label(status)).resolve())
}

fn unix_ms() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |t| i64::try_from(t.as_millis()).unwrap_or(i64::MAX))
}

/// How long a game runs. The clocks of two computers differ, so a start in
/// the future counts as just now.
fn playing_for(started_at_ms: i64, now_ms: i64) -> Text {
    let minutes = now_ms.saturating_sub(started_at_ms) / 60_000;
    let (hours, rest) = (minutes / 60, minutes % 60);
    match (hours, rest) {
        _ if minutes < 1 => Text::new(Key::GameJustStarted),
        (0, _) => Text::new(Key::GameForMinutes).arg("count", minutes.to_string()),
        (_, 0) => Text::new(Key::GameForHours).arg("hours", hours.to_string()),
        _ => Text::new(Key::GameForHoursMinutes)
            .arg("hours", hours.to_string())
            .arg("minutes", rest.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_game_says_how_long_it_runs() {
        let after = |minutes: i64| playing_for(1_000, 1_000 + minutes * 60_000).resolve();
        assert_eq!(after(-5), "just started");
        assert_eq!(after(0), "just started");
        assert_eq!(after(23), "for 23 min");
        assert_eq!(after(120), "for 2 h");
        assert_eq!(after(121), "for 2 h 1 min");
    }

    /// The card stands beside what it is about, never over it, unless the
    /// window is too narrow for both.
    #[test]
    fn the_card_goes_where_it_fits() {
        let row = |x: f32, w: f32| Bounds::new(point(px(x), px(40.)), size(px(w), px(30.)));
        let place = |x, w, width: f32| {
            let p = beside(row(x, w), px(width));
            (p.corner, f32::from(p.at.x))
        };
        assert_eq!(place(300., 100., 1280.), (Anchor::TopLeft, 410.));
        // The member list, at the right edge.
        assert_eq!(place(1040., 230., 1280.), (Anchor::TopRight, 1030.));
        // Neither side: the roomier one.
        assert_eq!(place(200., 50., 500.), (Anchor::TopLeft, 260.));
        assert_eq!(place(280., 50., 500.), (Anchor::TopRight, 270.));
    }
}
