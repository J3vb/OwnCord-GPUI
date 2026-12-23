//! The emoji picker (UI-27), for a reaction, or for a message box as a tab
//! of its popup ([`super::expressions`]): a search field, the category bar, the emoji
//! in an 8-column grid with a heading per category, and the hovered emoji's
//! name at the bottom. It opens from a message's + chip, the hover bar's
//! React button and the menu's Add Reaction, where the pointer was. A pick
//! reacts (or takes the viewer's reaction back) and closes the picker;
//! Shift keeps it open. For a message box a pick is typed at the caret. The arrow keys move through the
//! grid while the search field keeps the focus; Enter picks the emoji they
//! are on, else the first one shown, and Escape closes.
//! Contents as the current client's `EmojiPicker.ts`: the server's own emoji
//! follow Recent.

use owncord_ui::dialog::popup;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    Anchor, AnchoredPositionMode, AnyElement, App, AppContext as _, Context, ElementId, Entity,
    FocusHandle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    Point, Render, ScrollStrategy, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, UniformListScrollHandle, WeakEntity, Window, anchored, deferred, div,
    prelude::FluentBuilder as _, px, uniform_list,
};
use owncord_client::types::{ChannelId, MessageId, SessionId, WindowKey};
use owncord_ui::components::emoji_or_text;
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{ComposerEditor, FieldEvent, Key, Text, TextField, Theme, Toast, ToastKind};
use owncord_viewmodel::{EmojiCatalog, EmojiGroup, SkinTone, ViewModels};

use super::expressions::Expressions;
use super::messages::{EMOJI_DECODE, Names};
use super::picker_grid::{GridRow, GridRows};
use super::rich::NameIndex;
use super::shell::ServerShell;

/// Emoji per grid row.
pub(crate) const COLUMNS: usize = 8;
/// The server refuses a new emoji on a message that already has this many.
pub(crate) const MAX_DISTINCT_REACTIONS: usize = 20;
const CELL: f32 = 40.;
const WIDTH: f32 = CELL * COLUMNS as f32 + 16.;

/// A heading of the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
    Recent,
    Server,
    Group(EmojiGroup),
}

impl Section {
    fn key(self) -> Key {
        match self {
            Self::Recent => Key::EmojiRecent,
            Self::Server => Key::EmojiServer,
            Self::Group(g) => match g {
                EmojiGroup::Smileys => Key::EmojiSmileys,
                EmojiGroup::People => Key::EmojiPeople,
                EmojiGroup::Nature => Key::EmojiNature,
                EmojiGroup::Food => Key::EmojiFood,
                EmojiGroup::Travel => Key::EmojiTravel,
                EmojiGroup::Activities => Key::EmojiActivities,
                EmojiGroup::Objects => Key::EmojiObjects,
                EmojiGroup::Symbols => Key::EmojiSymbols,
                EmojiGroup::Flags => Key::EmojiFlags,
            },
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Recent => IconName::Clock,
            Self::Server => IconName::Server,
            Self::Group(g) => match g {
                EmojiGroup::Smileys => IconName::FaceSlightlySmiling,
                EmojiGroup::People => IconName::Hand,
                EmojiGroup::Nature => IconName::Leaf,
                EmojiGroup::Food => IconName::Pizza,
                EmojiGroup::Travel => IconName::Car,
                EmojiGroup::Activities => IconName::Gamepad2,
                EmojiGroup::Objects => IconName::Lightbulb,
                EmojiGroup::Symbols => IconName::Heart,
                EmojiGroup::Flags => IconName::Flag,
            },
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Recent => "recent",
            Self::Server => "server",
            Self::Group(g) => match g {
                EmojiGroup::Smileys => "smileys",
                EmojiGroup::People => "people",
                EmojiGroup::Nature => "nature",
                EmojiGroup::Food => "food",
                EmojiGroup::Travel => "travel",
                EmojiGroup::Activities => "activities",
                EmojiGroup::Objects => "objects",
                EmojiGroup::Symbols => "symbols",
                EmojiGroup::Flags => "flags",
            },
        }
    }
}

/// What the grid shows: the emoji and their rows.
#[derive(Debug, Default)]
struct Grid {
    cells: Vec<SharedString>,
    rows: GridRows<Section>,
}

impl Grid {
    /// The sections with headings, or the hits of `query` without any. The
    /// server's emoji are `:shortcode:` cells.
    fn build(query: &str, recent: &[Arc<str>], server: &[Arc<str>], tone: SkinTone) -> Self {
        let catalog = EmojiCatalog::get();
        let mut g = Self::default();
        let server = server
            .iter()
            .map(|code| SharedString::from(format!(":{code}:")));
        if !query.trim().is_empty() {
            let q = query.trim().to_lowercase();
            let hits: Vec<SharedString> = server
                .filter(|cell| cell.contains(&q))
                .chain(
                    (catalog.search(query).into_iter())
                        .map(|e| SharedString::new_static(tone.apply(e.ch))),
                )
                .collect();
            g.push(None, hits);
            return g;
        }
        if !recent.is_empty() {
            let list = recent
                .iter()
                .map(|e| SharedString::from(e.clone()))
                .collect();
            g.push(Some(Section::Recent), list);
        }
        g.push(Some(Section::Server), server.collect());
        for (group, list) in catalog.groups() {
            let cells = list
                .iter()
                .map(|e| SharedString::new_static(tone.apply(e.ch)))
                .collect();
            g.push(Some(Section::Group(group)), cells);
        }
        g
    }

    fn push(&mut self, heading: Option<Section>, cells: Vec<SharedString>) {
        self.rows.push(heading, cells.len(), COLUMNS);
        self.cells.extend(cells);
    }

    fn heading_row(&self, section: Section) -> Option<usize> {
        (self.rows.rows.iter()).position(|r| *r == GridRow::Heading(section))
    }
}

/// What a pick is for.
#[derive(Clone)]
pub(crate) enum Target {
    /// A reaction to a message, picked where the pointer was.
    Message(ChannelId, MessageId, Point<Pixels>),
    /// Text for a message box of a sign-in.
    Field(ComposerEditor, SessionId),
    /// Text for the custom status line, which shows no server's own emoji.
    Status(TextField, Point<Pixels>),
    /// Something else of a sign-in (an answer of a poll) takes the emoji,
    /// picked where the pointer was.
    Pick(OnPick, SessionId, Point<Pixels>),
}

/// Takes the emoji picked.
pub(crate) type OnPick = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// The open picker.
pub struct ReactionPicker {
    shell: WeakEntity<ServerShell>,
    models: Entity<ViewModels>,
    names: Names,
    target: Target,
    search: TextField,
    grid: Rc<Grid>,
    hovered: Option<SharedString>,
    /// The emoji the arrow keys are on.
    active: Option<usize>,
    /// The list of skin tones is open.
    tones: bool,
    scroll: UniformListScrollHandle,
    _subs: Vec<Subscription>,
}

/// The open picker as the shell keeps it: the view and what had focus
/// before it.
pub(crate) struct OpenPicker {
    pub(super) view: Entity<ReactionPicker>,
    /// The view's search: a pick closes the picker from the view's own
    /// update.
    pub(super) search: TextField,
    /// The popup of a message box around it.
    pub(super) popup: Option<Entity<Expressions>>,
    pub(super) back: Option<FocusHandle>,
}

impl ReactionPicker {
    /// Opens a picker for `target`, its search field focused.
    pub(crate) fn open(
        shell: WeakEntity<ServerShell>,
        models: Entity<ViewModels>,
        names: Names,
        target: Target,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let search = TextField::new(Text::new(Key::EmojiSearch), false, window, cx);
        let picker = cx.new(|cx| {
            let typing = search.subscribe(window, cx, |this: &mut Self, ev, window, cx| match ev {
                FieldEvent::Changed => this.rebuild(true, cx),
                FieldEvent::Submit => {
                    let at = this.active.unwrap_or(0);
                    if let Some(emoji) = this.grid.cells.get(at).cloned() {
                        this.pick(emoji, false, window, cx);
                    }
                }
            });
            let mut subs = vec![typing];
            if let Some(tick) = owncord_services::Pictures::tick(cx) {
                subs.push(cx.observe(&tick, |_, _, cx| cx.notify()));
            }
            let mut p = Self {
                shell,
                models,
                names,
                target,
                search: search.clone(),
                grid: Rc::default(),
                hovered: None,
                active: None,
                tones: false,
                scroll: UniformListScrollHandle::new(),
                _subs: subs,
            };
            p.rebuild(true, cx);
            p
        });
        search.focus(window, cx);
        picker
    }

    /// The message it reacts to.
    pub fn message(&self) -> Option<MessageId> {
        match self.target {
            Target::Message(_, m, _) => Some(m),
            Target::Field(..) | Target::Status(..) | Target::Pick(..) => None,
        }
    }

    /// Where the search is typed.
    pub(super) fn search(&self) -> &TextField {
        &self.search
    }

    /// Whether the names are those of the target's server: the message box
    /// of a direct message may be another server's.
    fn own_server(&self, names: &NameIndex) -> bool {
        match self.target {
            Target::Message(..) => true,
            Target::Field(_, session) | Target::Pick(_, session, _) => {
                names.session() == Some(session)
            }
            Target::Status(..) => false,
        }
    }

    /// The emoji shown, in order (tests).
    pub fn shown(&self) -> Vec<SharedString> {
        self.grid.cells.clone()
    }

    /// The emoji the arrow keys are on (tests).
    pub fn active(&self) -> Option<usize> {
        self.active
    }

    /// The headings shown, in order (tests).
    pub fn headings(&self) -> Vec<&'static str> {
        (self.grid.rows.rows.iter())
            .filter_map(|r| match r {
                GridRow::Heading(s) => Some(s.id()),
                GridRow::Cells(_) => None,
            })
            .collect()
    }

    fn tone(&self, cx: &App) -> SkinTone {
        self.models.read(cx).recent_emoji.read(cx).tone()
    }

    /// Chooses the skin tone of every emoji that has one; the search field
    /// gets the focus back.
    fn set_tone(&mut self, tone: SkinTone, window: &mut Window, cx: &mut Context<Self>) {
        self.tones = false;
        let recent = self.models.read(cx).recent_emoji.clone();
        recent.update(cx, |r, cx| {
            if r.set_tone(tone) {
                cx.notify();
            }
        });
        self.search.focus(window, cx);
        self.hovered = None;
        self.rebuild(false, cx);
    }

    /// Closes the list of skin tones. Returns whether it was open.
    fn close_tones(&mut self, cx: &mut Context<Self>) -> bool {
        let open = std::mem::take(&mut self.tones);
        if open {
            cx.notify();
        }
        open
    }

    /// The hand beside the search field, and under it the tones while they
    /// are open (UI-77).
    fn tone_button(&self, cx: &Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let now = self.tone(cx);
        let hand = |tone: SkinTone| div().text_size(px(20.)).child(tone.hand());
        let list = self.tones.then(|| {
            div()
                .debug_selector(|| "skin-tones".into())
                .absolute()
                .top(px(38.))
                .right_0()
                .occlude()
                .flex()
                .flex_col()
                .p(t.space.s1)
                .rounded(t.radius.md)
                .bg(c.bg_tertiary)
                .border_1()
                .border_color(c.border_strong)
                .shadow_lg()
                .children(SkinTone::ALL.into_iter().enumerate().map(|(ix, tone)| {
                    div()
                        .id(ElementId::NamedInteger("skin-tone".into(), ix as u64))
                        .debug_selector(move || format!("skin-tone-{ix}"))
                        .size(px(36.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(t.radius.sm)
                        .cursor_pointer()
                        .border_1()
                        .border_color(if tone == now {
                            c.accent
                        } else {
                            gpui::transparent_black()
                        })
                        .when(tone == now, |d| d.bg(c.bg_active))
                        .hover(move |d| d.bg(c.bg_hover))
                        .child(hand(tone))
                        .on_click(cx.listener(move |p, _, window, cx| {
                            p.set_tone(tone, window, cx);
                        }))
                }))
        });
        div()
            .relative()
            .flex_none()
            .child(
                div()
                    .id("skin-tone-button")
                    .debug_selector(|| "skin-tone-button".into())
                    .size(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(t.radius.sm)
                    .border_1()
                    .border_color(if self.tones { c.accent } else { c.border })
                    .cursor_pointer()
                    .hover(move |d| d.bg(c.bg_hover))
                    .tooltip(tooltip(Text::new(Key::EmojiSkinTone).resolve()))
                    .child(hand(now))
                    .on_click(cx.listener(|p, _, _, cx| {
                        p.tones = !p.tones;
                        cx.notify();
                    })),
            )
            .children(list.map(|l| deferred(l).with_priority(3)))
            .into_any_element()
    }

    /// The recent emoji this server has.
    fn recent(&self, names: &NameIndex, cx: &App) -> Vec<Arc<str>> {
        let models = self.models.read(cx);
        let own = self.own_server(names);
        (models.recent_emoji.read(cx).list().iter())
            .filter(|e| names.has_emoji(e) && (own || !e.starts_with(':')))
            .cloned()
            .collect()
    }

    /// The server's own emoji that can be picked.
    fn server<'a>(&self, names: &'a NameIndex) -> &'a [Arc<str>] {
        if self.own_server(names) {
            names.server_emoji()
        } else {
            &[]
        }
    }

    /// Builds the grid again (a new search, or a new Recent row); `to_top`
    /// scrolls back to the start, else the grid stays where it is.
    fn rebuild(&mut self, to_top: bool, cx: &mut Context<Self>) {
        let query = self.search.value(cx);
        let names = Rc::clone(&self.names.borrow());
        let recent = self.recent(&names, cx);
        self.grid = Rc::new(Grid::build(
            &query,
            &recent,
            self.server(&names),
            self.tone(cx),
        ));
        self.active = None;
        if to_top {
            self.hovered = None;
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    /// An arrow key while the search field has the focus. Returns whether
    /// it moved through the grid.
    pub(super) fn key(&mut self, key: &str, window: &Window, cx: &mut Context<Self>) -> bool {
        if !self.search.is_focused(window, cx) || self.search.is_composing(cx) {
            return false;
        }
        let Some(to) = self.grid.rows.step(self.active, key) else {
            return false;
        };
        self.active = to.map(|(n, _)| n);
        self.hovered = None;
        // Back in the field: the heading over the first row shows again.
        let row = to.map_or(0, |(_, row)| row);
        self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        cx.notify();
        true
    }

    /// A category button: back to the whole set, at that heading.
    fn jump(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if !self.search.value(cx).is_empty() {
            // Clearing the field rebuilds the grid through its change event.
            self.search.set_value("", window, cx);
            self.rebuild(true, cx);
        }
        if let Some(row) = self.grid.heading_row(section) {
            self.scroll.scroll_to_item(row, ScrollStrategy::Top);
        }
        cx.notify();
    }

    /// Reacts with `emoji` (or takes the viewer's reaction back), or types
    /// it, and closes, unless `keep_open`.
    fn pick(
        &mut self,
        emoji: SharedString,
        keep_open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let emoji = emoji.to_string();
        self.models.update(cx, |m, cx| {
            m.recent_emoji.update(cx, |r, cx| {
                r.used(&emoji);
                cx.notify();
            });
        });
        let (channel, message) = match self.target.clone() {
            Target::Message(c, m, _) => (c, m),
            Target::Pick(take, ..) => {
                drop(self.shell.update(cx, |s, cx| {
                    s.close_reaction_picker(window, cx);
                }));
                take(emoji, window, cx);
                return;
            }
            Target::Field(field, _) => {
                field.end_composition(window, cx);
                field.insert(&emoji, window, cx);
                if keep_open {
                    self.rebuild(false, cx);
                } else {
                    drop(self.shell.update(cx, |s, cx| {
                        s.close_reaction_picker(window, cx);
                    }));
                    field.focus(window, cx);
                }
                return;
            }
            Target::Status(field, _) => {
                field.insert(&emoji, window, cx);
                if keep_open {
                    self.rebuild(false, cx);
                } else {
                    drop(self.shell.update(cx, |s, cx| {
                        s.close_reaction_picker(window, cx);
                    }));
                    field.focus(window, cx);
                }
                return;
            }
        };
        let row = self.models.update(cx, |m, cx| {
            let w = m.window(WindowKey(channel), cx);
            w.read(cx).row_by_id(message).map(|r| r.row.clone())
        });
        let mine = row
            .as_ref()
            .and_then(|r| r.reactions.iter().find(|x| *x.emoji == *emoji))
            .map(|x| x.me);
        let full = row
            .as_ref()
            .is_some_and(|r| r.reactions.len() >= MAX_DISTINCT_REACTIONS);
        let send = row.is_some() && (mine.is_some() || !full);
        if keep_open {
            // The pick joins the Recent row at once.
            self.rebuild(false, cx);
        }
        drop(self.shell.update(cx, |s, cx| {
            if send {
                s.toggle_reaction(channel, message, emoji, mine == Some(true), cx);
            } else if full {
                Toast::new(ToastKind::Error, Text::new(Key::ReactionLimit)).show(cx);
            }
            if !keep_open {
                s.close_reaction_picker(window, cx);
            }
        }));
    }

    fn hover(&mut self, emoji: SharedString, on: bool, cx: &mut Context<Self>) {
        if on {
            self.hovered = Some(emoji);
            self.active = None;
        } else if self.hovered.as_ref() == Some(&emoji) {
            self.hovered = None;
        }
        cx.notify();
    }
}

/// An emoji of the grid: a Unicode emoji as text, a server emoji as its
/// picture in a box of `side`, or its shortcode when that did not load.
fn cell(emoji: &SharedString, side: Pixels, names: &NameIndex, scale: f32, cx: &App) -> AnyElement {
    let picture = names.picture_of(emoji, EMOJI_DECODE, scale, cx);
    if picture.is_none() && emoji.len() > 2 && emoji.starts_with(':') {
        return div()
            .max_w(side)
            .truncate()
            .text_size(Theme::of(cx).text.xxs)
            .child(emoji.clone())
            .into_any_element();
    }
    emoji_or_text(picture, emoji.clone(), side)
}

impl Render for ReactionPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let me = cx.entity().downgrade();
        let names = Rc::clone(&self.names.borrow());
        let scale = window.scale_factor();
        let has_recent = !self.recent(&names, cx).is_empty();
        let has_server = !self.server(&names).is_empty();
        let sections = has_recent
            .then_some(Section::Recent)
            .into_iter()
            .chain(has_server.then_some(Section::Server))
            .chain(EmojiCatalog::get().groups().map(|(g, _)| Section::Group(g)));
        let bar = div()
            .flex()
            .gap(px(2.))
            .px(t.space.s2)
            .py(t.space.s1)
            .border_b_1()
            .border_color(c.border)
            .children(sections.map(|s| {
                let name = Text::new(s.key()).resolve();
                div()
                    .id(ElementId::Name(format!("emoji-cat-{}", s.id()).into()))
                    .debug_selector(move || format!("emoji-cat-{}", s.id()))
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(t.radius.sm)
                    .cursor_pointer()
                    .text_color(c.text_muted)
                    .hover(move |d| d.bg(c.bg_hover).text_color(c.text_normal))
                    .tooltip(tooltip(name))
                    .child(icon(s.icon()).size(px(18.)))
                    .on_click(cx.listener(move |this, _, window, cx| this.jump(s, window, cx)))
            }));

        let grid = Rc::clone(&self.grid);
        let (hovered, active) = (self.hovered.clone(), self.active);
        let rows = grid.rows.rows.len();
        let list = if rows == 0 {
            div()
                .debug_selector(|| "emoji-empty".into())
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(c.text_muted)
                .child(Text::new(Key::EmojiEmpty).resolve())
                .into_any_element()
        } else {
            let me = me.clone();
            let names = Rc::clone(&names);
            uniform_list("emoji-grid", rows, move |range, _window, cx| {
                let t = *Theme::of(cx);
                let c = t.colors;
                range
                    .map(|ix| match &grid.rows.rows[ix] {
                        GridRow::Heading(s) => div()
                            .h(px(CELL))
                            .px(t.space.s1)
                            .flex()
                            .items_end()
                            .pb(t.space.s1)
                            .text_size(t.text.xs)
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.text_muted)
                            .child(Text::new(s.key()).resolve().to_uppercase())
                            .into_any_element(),
                        GridRow::Cells(r) => div()
                            .h(px(CELL))
                            .flex()
                            .children(r.clone().map(|n| {
                                let emoji = grid.cells[n].clone();
                                let (me_h, me_c) = (me.clone(), me.clone());
                                let (e_h, e_c) = (emoji.clone(), emoji.clone());
                                div()
                                    .id(ElementId::NamedInteger("emoji".into(), n as u64))
                                    .debug_selector(move || format!("emoji-{n}"))
                                    .size(px(CELL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(t.radius.sm)
                                    .cursor_pointer()
                                    .text_size(px(24.))
                                    .hover(move |d| d.bg(c.bg_hover))
                                    .when(active == Some(n), |d| {
                                        d.bg(c.bg_hover).border_2().border_color(c.accent)
                                    })
                                    .on_hover(move |on, _, cx| {
                                        drop(
                                            me_h.update(cx, |p, cx| p.hover(e_h.clone(), *on, cx)),
                                        );
                                    })
                                    .on_click(move |ev, window, cx| {
                                        let keep = ev.modifiers().shift;
                                        drop(me_c.update(cx, |p, cx| {
                                            p.pick(e_c.clone(), keep, window, cx);
                                        }));
                                    })
                                    .overflow_hidden()
                                    .child(cell(&emoji, px(28.), &names, scale, cx))
                            }))
                            .into_any_element(),
                    })
                    .collect::<Vec<_>>()
            })
            .track_scroll(&self.scroll)
            .flex_1()
            .px(t.space.s2)
            .into_any_element()
        };

        let preview = hovered.or_else(|| self.grid.cells.get(active.unwrap_or(0)).cloned());
        let preview_name = preview.as_ref().map(|e| match EmojiCatalog::get().find(e) {
            Some(entry) => SharedString::from(format!(":{}:", entry.name())),
            None => e.clone(),
        });
        let preview = preview.map(|e| cell(&e, px(24.), &names, scale, cx));
        let footer = div()
            .debug_selector(|| "emoji-preview".into())
            .h(px(40.))
            .px(t.space.s3)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .border_t_1()
            .border_color(c.border)
            .text_size(t.text.sm)
            .text_color(c.text_normal)
            .when_some(preview, |d, e| d.child(div().text_size(px(22.)).child(e)))
            .when_some(preview_name, |d, n| d.child(n));

        let panel = div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .p(t.space.s2)
                    .flex()
                    .items_center()
                    .gap(t.space.s2)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.search.render("emoji-search".into())),
                    )
                    .child(self.tone_button(cx)),
            )
            .child(bar)
            .child(list)
            .child(footer);
        let corner = match self.target {
            Target::Message(_, _, at) | Target::Pick(_, _, at) => (Anchor::TopLeft, at),
            Target::Status(_, at) => (Anchor::BottomLeft, at),
            Target::Field(..) => {
                return panel
                    .debug_selector(|| "emoji-picker".into())
                    .into_any_element();
            }
        };
        picker_frame("emoji-picker", &self.shell, corner, 420., panel, cx).into_any_element()
    }
}

/// The popup of a picker, `height` high with `corner` at a window point, over
/// everything but a dialog. A press outside closes it.
pub(super) fn picker_frame(
    id: &'static str,
    shell: &WeakEntity<ServerShell>,
    corner: (Anchor, Point<Pixels>),
    height: f32,
    panel: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    let shell = shell.clone();
    deferred(
        anchored()
            .position_mode(AnchoredPositionMode::Window)
            .anchor(corner.0)
            .position(corner.1)
            .snap_to_window_with_margin(px(8.))
            .child(
                popup(Theme::of(cx))
                    .id(id)
                    .debug_selector(move || id.into())
                    .w(px(WIDTH))
                    .h(px(height))
                    .on_mouse_down_out(move |ev, window, cx| {
                        shell
                            .update(cx, |s, cx| {
                                let tab = s.expressions().map(|p| p.read(cx).tab());
                                s.close_reaction_picker(window, cx);
                                s.picker_shut_at = Some((ev.position, tab));
                            })
                            .ok();
                    })
                    .child(panel),
            ),
    )
    .with_priority(2)
}

impl ServerShell {
    /// Opens the reaction picker for `message` where the pointer is,
    /// closing any other.
    pub fn open_reaction_picker(
        &mut self,
        channel: ChannelId,
        message: MessageId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = window.mouse_position();
        self.open_alone(Target::Message(channel, message, at), window, cx);
    }

    /// Opens the picker for the custom status line, above the button that was
    /// pressed. A press on the button while it is open has closed it already,
    /// and does not open it again.
    pub(super) fn open_status_emoji(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.own_status.field.clone();
        let mut at = window.mouse_position();
        if self.picker_shut_at.take().is_some_and(|(p, _)| p == at) {
            field.focus(window, cx);
            return;
        }
        at.y -= px(20.);
        self.open_alone(Target::Status(field, at), window, cx);
    }

    /// Opens the picker for what `pick` fills, where the pointer is. A press
    /// on what opened it closes it.
    pub(crate) fn open_picker_here(
        &mut self,
        pick: OnPick,
        session: SessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = window.mouse_position();
        if (self.picker_shut_at.take()).is_none_or(|(p, _)| p != at) {
            self.open_alone(Target::Pick(pick, session, at), window, cx);
        }
    }

    /// Opens the picker without the popup of a message box around it.
    fn open_alone(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let back = window.focused(cx);
        let view = ReactionPicker::open(
            cx.entity().downgrade(),
            self.models.clone(),
            Rc::clone(&self.names),
            target,
            window,
            cx,
        );
        let search = view.read(cx).search.clone();
        self.reaction_picker = Some(OpenPicker {
            view,
            search,
            popup: None,
            back,
        });
        cx.notify();
    }

    /// Whether a press at `at` is the picker's: it is open, or this press
    /// just closed it.
    pub(crate) fn picker_takes_press(&self, at: Point<Pixels>) -> bool {
        self.reaction_picker.is_some() || self.picker_shut_at.is_some_and(|(p, _)| p == at)
    }

    /// Closes the reaction picker, giving focus back to what had it
    /// before. Returns whether it was open.
    pub fn close_reaction_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = self.reaction_picker.take() else {
            return false;
        };
        // Only while the picker still holds focus: a click elsewhere keeps
        // its own target.
        let focused = match &open.popup {
            Some(popup) => popup.read(cx).has_focus(window, cx),
            None => open.search.is_focused(window, cx),
        };
        if let Some(back) = open.back.filter(|_| focused) {
            back.focus(window, cx);
        }
        cx.notify();
        true
    }

    /// A key while a picker has the focus. Returns whether it was used.
    pub(super) fn reaction_picker_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(open) = &self.reaction_picker else {
            return false;
        };
        match open.popup.clone() {
            Some(popup) => popup.update(cx, |p, cx| p.key(key, window, cx)),
            None => (open.view.clone()).update(cx, |p, cx| p.key(key, window, cx)),
        }
    }

    /// Closes the picker's list of skin tones. Returns whether it was open.
    pub(crate) fn close_skin_tones(&mut self, cx: &mut Context<Self>) -> bool {
        (self.reaction_picker.as_ref())
            .is_some_and(|open| open.view.clone().update(cx, |p, cx| p.close_tones(cx)))
    }

    /// The open picker, or the popup of a message box around it, to draw.
    pub(super) fn picker_view(&self) -> Option<gpui::AnyView> {
        let open = self.reaction_picker.as_ref()?;
        Some(match &open.popup {
            Some(popup) => popup.clone().into(),
            None => open.view.clone().into(),
        })
    }

    /// The open emoji picker (tests).
    pub fn reaction_picker(&self) -> Option<&Entity<ReactionPicker>> {
        self.reaction_picker.as_ref().map(|o| &o.view)
    }
}
