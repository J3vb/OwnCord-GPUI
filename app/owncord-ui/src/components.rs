//! Shared composite components (section 10.3): rows the features compose.
//!
//! Sizes and colours follow the current client's styles (J3vb/OwnCord
//! `Client/src/styles/app/sidebar.css` `.category`, `.channel-item`;
//! `messages.css` `.message`, `.msg-avatar`, `.msg-author`, `.msg-time`).

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Edges, Element, ElementId, Entity, FontWeight,
    GlobalElementId, Hsla, InspectorElementId, InteractiveElement as _, IntoElement, LayoutId,
    ParentElement as _, Pixels, Position, RenderOnce, SharedString, Stateful,
    StatefulInteractiveElement as _, Style, Styled as _, StyledImage as _, Window, canvas, div,
    point, prelude::FluentBuilder as _, px, size,
};

use owncord_client::types::{Byline, UserStatus};
use owncord_viewmodel::files::FileKind;

pub use crate::clean::{body_text, label_text, line_text};
use crate::fonts::MONO_FONT;
use crate::kit::IconName;
use crate::message_row::ROW_GROUP;
use crate::row_focus::{pressable_if, stops};
use crate::text::{Key, Text};
use crate::theme::{Colors, Theme, ThemeTokens};

mod channel_glyph;
mod channel_row;
mod member_row;
mod progress_line;
mod segments;
mod setting;
mod tree;
mod voice_row;

pub use channel_glyph::ChannelGlyph;
pub use channel_row::{CategoryHeader, ChannelRowView, ClickHandler};
pub use member_row::{MemberLine, MemberRowView};
pub use progress_line::ProgressLine;
pub use segments::Segments;
pub use setting::{section_card, setting_row};
pub use tree::{in_group, tree_line, under_channel};
pub use voice_row::{ParticipantMark, VoiceParticipantRow, live_badge};

/// The presence dot's colour: green online, yellow idle, red do not
/// disturb, grey otherwise (design UI-13).
pub fn status_color(status: UserStatus, c: &Colors) -> Hsla {
    c.sign(match status {
        UserStatus::Online => c.green,
        UserStatus::Idle => c.yellow,
        UserStatus::Dnd => c.red,
        UserStatus::Invisible | UserStatus::Offline => c.border_control,
    })
}

/// The name of a status.
pub const fn status_label(status: UserStatus) -> Key {
    match status {
        UserStatus::Online => Key::Online,
        UserStatus::Idle => Key::StatusIdle,
        UserStatus::Dnd => Key::StatusDnd,
        UserStatus::Invisible => Key::StatusInvisible,
        UserStatus::Offline => Key::Offline,
    }
}

/// The icon of a kind of file (UI-19).
pub fn file_icon(kind: FileKind) -> IconName {
    match kind {
        FileKind::Archive => IconName::FileArchive,
        FileKind::Document => IconName::FileText,
        FileKind::Audio => IconName::Headphones,
        FileKind::Video => IconName::FileVideoCamera,
        FileKind::Image => IconName::FileImage,
        FileKind::Code => IconName::FileCode,
        FileKind::Other => IconName::File,
    }
}

/// The label beside the name of an author who is no member: BOT for a
/// webhook, IMPORTED for a message brought over from elsewhere (D-276). One
/// piece for every place that names an author: messages, search results and
/// the line above a reply.
#[derive(IntoElement)]
pub struct AuthorTag {
    id: ElementId,
    label: Key,
    title: Key,
}

impl AuthorTag {
    /// A webhook's label. `id` must be unique in its list: hovering the
    /// label says what it means.
    pub fn webhook(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: Key::TagWebhook,
            title: Key::TagWebhookTitle,
        }
    }

    /// The label of an imported message's author; `id` as in
    /// [`AuthorTag::webhook`].
    pub fn imported(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: Key::TagImported,
            title: Key::TagImportedTitle,
        }
    }

    /// Whether this is the label of an imported message.
    pub(crate) fn is_imported(&self) -> bool {
        self.label == Key::TagImported
    }

    /// The label for `byline`, `None` for a member.
    pub fn of(byline: &Byline, id: impl Into<ElementId>) -> Option<Self> {
        match byline {
            Byline::Member => None,
            Byline::Webhook { .. } => Some(Self::webhook(id)),
            Byline::Imported { .. } => Some(Self::imported(id)),
        }
    }
}

impl RenderOnce for AuthorTag {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        div()
            .id(self.id)
            .debug_selector(|| "author-tag".into())
            .flex_none()
            .px(t.space.s1)
            .rounded(t.radius.sm)
            .bg(c.bg_tertiary)
            .text_size(t.text.xxs)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(c.text_muted)
            .tooltip(crate::kit::tooltip(Text::new(self.title).resolve()))
            .child(Text::new(self.label).resolve())
    }
}

/// A message's delivery state as the row shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// Stored.
    Delivered,
    /// Waiting for the server (dimmed).
    Pending,
    /// Failed: the row fades the body and says why under it (UI-50).
    Failed,
}

impl Delivery {
    /// The body text colour for this state.
    pub fn body_color(self, c: &crate::theme::Colors) -> Hsla {
        match self {
            Self::Delivered | Self::Failed => c.text_normal,
            Self::Pending => c.text_muted,
        }
    }
}

/// How a [`progress_ring`] is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingTone {
    /// The accent, with normal text.
    Accent,
    /// Danger, text included.
    Danger,
}

const RING: f32 = 26.;
const RING_LINE: f32 = 2.;

/// A small ring that is `fill` (0 to 1) full, clockwise from the top, with
/// `label` inside (UI-52).
pub fn progress_ring(
    fill: f32,
    label: SharedString,
    tone: RingTone,
    t: &ThemeTokens,
) -> impl IntoElement {
    let c = t.colors;
    let (line, text) = match tone {
        RingTone::Accent => (c.accent, c.text_normal),
        RingTone::Danger => (c.red, c.text_danger),
    };
    let fill = fill.clamp(0., 1.);
    let full = fill >= 1.;
    div()
        .relative()
        .flex_none()
        .size(px(RING))
        .flex()
        .items_center()
        .justify_center()
        // The ring has a fixed size, and four characters only just fit.
        .text_size(px(if label.len() > 3 { 8.5 } else { 10. }))
        .text_color(text)
        // Its own element: a border is drawn over the children.
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded_full()
                .border_2()
                .border_color(if full { line } else { c.border_strong }),
        )
        .when(!full && fill > 0., |d| {
            d.child(
                gpui::canvas(
                    |_, _, _| {},
                    move |b, (), window, _| {
                        let r = (RING - RING_LINE) / 2.;
                        let mid = b.center();
                        let turn = fill * std::f32::consts::TAU;
                        let mut p = gpui::PathBuilder::stroke(px(RING_LINE));
                        p.move_to(gpui::point(mid.x, mid.y - px(r)));
                        p.arc_to(
                            gpui::point(px(r), px(r)),
                            px(0.),
                            fill > 0.5,
                            true,
                            gpui::point(mid.x + px(r * turn.sin()), mid.y - px(r * turn.cos())),
                        );
                        if let Ok(path) = p.build() {
                            window.paint_path(path, line);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
        })
        .child(label)
}

/// Placeholder rows while a conversation's first rows load (UI-07): an
/// avatar circle and two bars per row, at the bottom like the rows to come.
/// No spinner.
#[derive(IntoElement)]
pub struct MessageSkeleton;

/// (name bar, text bar) widths of the placeholder rows, top to bottom.
const SKELETON_ROWS: [(f32, f32); 6] = [
    (90., 210.),
    (66., 164.),
    (104., 238.),
    (80., 190.),
    (70., 150.),
    (96., 226.),
];

impl RenderOnce for MessageSkeleton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let fill = t.colors.bg_active;
        let l = t.layout;
        div()
            .debug_selector(|| "message-skeleton".into())
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .justify_end()
            .children(SKELETON_ROWS.iter().map(|&(name, text)| {
                div()
                    .flex()
                    .items_center()
                    .gap(t.space.s4)
                    .pl(t.space.s4)
                    .mt(l.message_group_spacing)
                    .child(
                        div()
                            .flex_none()
                            .size(l.avatar_size)
                            .rounded_full()
                            .bg(fill),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(t.space.s2)
                            .child(div().w(px(name)).h(px(10.)).rounded_full().bg(fill))
                            .child(div().w(px(text)).h(px(10.)).rounded_full().bg(fill)),
                    )
            }))
    }
}

/// What a press on someone does; it gets where the pressed element is drawn.
pub type OnPerson = Rc<dyn Fn(Bounds<Pixels>, &mut Window, &mut App)>;

/// Calls `on_press` on a click on `el`, or Enter while it has the focus.
pub fn opens_person(el: Stateful<gpui::Div>, on_press: OnPerson) -> Stateful<gpui::Div> {
    let place = Rc::new(Cell::new(Bounds::default()));
    let drawn = Rc::clone(&place);
    el.relative()
        .cursor_pointer()
        .child(
            canvas(move |b, _, _| drawn.set(b), |_, (), _, _| {})
                .absolute()
                .inset_0(),
        )
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_press(place.get(), window, cx);
        })
}

/// A small heading in capitals, over a group or in a bar
/// (`.deck-eyebrow`).
pub fn eyebrow(text: &str, t: &crate::theme::ThemeTokens) -> gpui::Div {
    div()
        .flex_none()
        .text_size(t.text.xxs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .child(text.to_uppercase())
}

/// A key as the current client writes it (`.kbd` in J3vb/OwnCord's
/// `Client/src/styles/app/settings.css`): mono letters in a bordered box. A
/// smaller place overrides its padding, size and ink.
pub fn key_chip(text: impl Into<SharedString>, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    let c = t.colors;
    div()
        .flex_none()
        .px(px(8.))
        .py(px(4.))
        .font_family(MONO_FONT)
        .rounded(t.radius.sm)
        .border_1()
        .border_color(c.border)
        .bg(c.bg_tertiary)
        .text_size(t.text.xs)
        .text_color(c.text_normal)
        .child(text.into())
}

/// A section label, drawn in capitals (`ONLINE — 3`).
pub fn section_label(text: SharedString, cx: &App) -> impl IntoElement + use<> {
    let t = Theme::of(cx);
    div()
        .px(t.space.s4)
        .pt(t.space.s4)
        .pb(t.space.s1)
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_faint)
        .child(text.to_uppercase())
}

/// One reaction under a message.
#[derive(Clone)]
pub struct Chip {
    /// The emoji (a Unicode emoji or a custom `:shortcode:`).
    pub emoji: SharedString,
    /// The picture of a custom emoji; without one the text shows.
    pub picture: Option<crate::EmojiPicture>,
    /// How many reacted.
    pub count: u32,
    /// The viewer is one of them.
    pub mine: bool,
}

/// An emoji in a box of `side`: its picture (an empty box while it loads),
/// or `text` when it has none.
pub fn emoji_or_text(
    picture: Option<crate::EmojiPicture>,
    text: SharedString,
    side: gpui::Pixels,
) -> AnyElement {
    match picture {
        None => text.into_any_element(),
        Some(picture) => EmojiBox { picture, side }.into_any_element(),
    }
}

/// A server emoji of its own, outside a text.
#[derive(IntoElement)]
struct EmojiBox {
    picture: crate::EmojiPicture,
    side: gpui::Pixels,
}

impl RenderOnce for EmojiBox {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some((image, moves)) = self.picture.now(window, cx) else {
            return div().flex_none().size(self.side).into_any_element();
        };
        div()
            .debug_selector(|| "emoji-picture".into())
            .flex_none()
            .size(self.side)
            .child(
                gpui::img(image)
                    .when(moves, |d| d.debug_selector(|| "emoji-moving".into()))
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain),
            )
            .into_any_element()
    }
}

/// Called with the index of the chip clicked.
pub type OnChip = std::rc::Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Builds the hover tooltip of the chip at the index.
pub type ChipTooltip = std::rc::Rc<dyn Fn(usize, &mut Window, &mut App) -> gpui::AnyView>;

/// The reaction chips under a message (UI-27): emoji and count, the
/// viewer's own outlined in the accent with a tinted fill. A click toggles
/// the viewer's reaction.
#[derive(IntoElement)]
pub struct ReactionChips {
    id: ElementId,
    chips: Vec<Chip>,
    on_click: Option<OnChip>,
    on_add: Option<OnPress>,
    /// Why the + chip does nothing now.
    add_off: Option<SharedString>,
    dimmed: bool,
    tooltip: Option<ChipTooltip>,
    /// Whether Tab stops at the chips.
    stops: bool,
}

impl ReactionChips {
    /// The chips of one message; `id` must be unique in the list.
    pub fn new(id: impl Into<ElementId>, chips: Vec<Chip>) -> Self {
        Self {
            id: id.into(),
            chips,
            on_click: None,
            on_add: None,
            add_off: None,
            dimmed: false,
            tooltip: None,
            stops: stops(),
        }
    }

    /// Hovering a chip shows the view `f` builds (who reacted).
    #[must_use]
    pub fn tooltip(mut self, f: ChipTooltip) -> Self {
        self.tooltip = Some(f);
        self
    }

    /// Clicks toggle the viewer's reaction; without it the chips only show.
    #[must_use]
    pub fn on_click(mut self, f: OnChip) -> Self {
        self.on_click = Some(f);
        self
    }

    /// Greys the chips out: the viewer may not react now.
    #[must_use]
    pub fn dimmed(mut self) -> Self {
        self.dimmed = true;
        self
    }

    /// Adds the + chip greyed out, with `why` as its tooltip.
    #[must_use]
    pub fn add_off(mut self, why: SharedString) -> Self {
        self.add_off = Some(why);
        self
    }

    /// Adds the + chip after the others ("Add reaction"), which calls `f`.
    #[must_use]
    pub fn on_add(mut self, f: OnPress) -> Self {
        self.on_add = Some(f);
        self
    }
}

impl RenderOnce for ReactionChips {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        let mut tint = c.accent;
        tint.a = 0.15;
        let (dimmed, stops) = (self.dimmed, self.stops);
        let add_id = ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), "add".into());
        let add_chip = move || {
            div()
                .debug_selector(|| "reaction-add".into())
                .id(add_id)
                .h(px(24.))
                .px(t.space.s2)
                .flex()
                .items_center()
                .rounded(t.radius.md)
                .border_1()
                .border_color(gpui::transparent_black())
                .bg(c.bg_secondary)
                .text_color(c.text_muted)
                .child(crate::kit::icon(IconName::FaceSlightlySmilingPlus).size(px(16.)))
        };
        let add = match (self.add_off, self.on_add) {
            (Some(why), _) => Some(
                add_chip()
                    .opacity(LOCKED_OPACITY)
                    .tooltip(crate::kit::tooltip(why)),
            ),
            (None, Some(f)) => Some(
                pressable_if(self.stops, add_chip(), cx)
                    .cursor_pointer()
                    .hover(move |s| s.border_color(c.border_strong).text_color(c.text_normal))
                    .tooltip(crate::kit::tooltip(
                        Text::new(Key::MenuAddReaction).resolve(),
                    ))
                    .on_click(move |_, window, cx| f(window, cx)),
            ),
            (None, None) => None,
        };
        div()
            .flex()
            .flex_wrap()
            .gap(t.space.s1)
            .mt(t.space.s1)
            .children(self.chips.into_iter().enumerate().map(|(ix, chip)| {
                let chip_el = div()
                    .debug_selector(move || format!("reaction-chip-{ix}"))
                    .id(ElementId::NamedChild(
                        std::sync::Arc::new(self.id.clone()),
                        ix.to_string().into(),
                    ))
                    .h(px(24.))
                    .px(t.space.s2)
                    .flex()
                    .items_center()
                    .gap(t.space.s1)
                    .rounded(t.radius.md)
                    .border_1()
                    .text_size(t.text.sm)
                    .when(dimmed, |d| d.opacity(LOCKED_OPACITY))
                    .map(|d| {
                        if chip.mine {
                            d.border_color(c.accent).bg(tint).text_color(c.accent_text)
                        } else {
                            d.border_color(gpui::transparent_black())
                                .bg(c.bg_secondary)
                                .text_color(c.text_muted)
                        }
                    })
                    .child(emoji_or_text(
                        chip.picture,
                        label_text(&chip.emoji),
                        px(18.),
                    ))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(chip.count.to_string()),
                    );
                let chip_el = match &self.tooltip {
                    Some(f) => {
                        let f = std::rc::Rc::clone(f);
                        chip_el.tooltip(move |window, cx| f(ix, window, cx))
                    }
                    None => chip_el,
                };
                match &self.on_click {
                    Some(f) => {
                        let f = std::rc::Rc::clone(f);
                        pressable_if(stops, chip_el, cx)
                            .cursor_pointer()
                            .hover(move |s| s.border_color(c.border_strong))
                            .on_click(move |_, window, cx| f(ix, window, cx))
                    }
                    None => chip_el,
                }
            }))
            .children(add)
    }
}

/// How an action looks while it cannot be used.
const LOCKED_OPACITY: f32 = 0.5;

type BuildBar = Box<dyn FnOnce(&mut App) -> Option<HoverBar>>;

/// Covers a message row and builds its [`HoverBar`] when the pointer is
/// inside, or while the bar's own menu is open (its state would be lost with
/// the bar, and the menu would close). The row redraws when its hover
/// changes, so the bar is there in the same frame.
pub(crate) struct HoverSlot {
    id: ElementId,
    build: Option<BuildBar>,
    shown: bool,
}

impl HoverSlot {
    pub(crate) fn new(
        id: ElementId,
        build: impl FnOnce(&mut App) -> Option<HoverBar> + 'static,
    ) -> Self {
        Self {
            id,
            build: Some(Box::new(build)),
            shown: false,
        }
    }

    /// Shows the bar without the pointer.
    pub(crate) fn shown(mut self, shown: bool) -> Self {
        self.shown = shown;
        self
    }
}

impl Element for HoverSlot {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            position: Position::Absolute,
            inset: Edges::all(px(0.).into()),
            ..Style::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let menu_open = window.with_optional_element_state::<Rc<Cell<bool>>, _>(id, |state, _| {
            let state = state.flatten().unwrap_or_default();
            (Rc::clone(&state), Some(state))
        });
        if !self.shown && !menu_open.get() && !bounds.contains(&window.mouse_position()) {
            return None;
        }
        let mut bar = self.build.take().and_then(|build| build(cx))?;
        bar.menu_open = menu_open;
        let mut el = div()
            .when(!self.shown, |d| {
                d.invisible().group_hover(ROW_GROUP, |s| s.visible())
            })
            .child(bar)
            .into_any_element();
        let size = el.layout_as_root(
            size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
            window,
            cx,
        );
        let right = Theme::of(cx).space.s4;
        let origin = bounds.top_right() - point(size.width + right, px(16.));
        el.prepaint_at(origin, window, cx);
        Some(el)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        bar: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(bar) = bar {
            bar.paint(window, cx);
        }
    }
}

/// A hover bar button's handler.
type OnPress = std::rc::Rc<dyn Fn(&mut Window, &mut App)>;

/// One button of a [`HoverBar`].
pub struct HoverButton {
    id: ElementId,
    look: HoverLook,
    on_click: OnPress,
    /// Why it does nothing now.
    locked: Option<SharedString>,
}

enum HoverLook {
    Emoji(SharedString, Option<crate::EmojiPicture>, Text),
    Icon(IconName, Text),
}

impl HoverButton {
    /// A quick reaction with `emoji` (`picture` when it is a server emoji),
    /// named `label` in its tooltip.
    pub fn emoji(
        id: impl Into<ElementId>,
        emoji: SharedString,
        picture: Option<crate::EmojiPicture>,
        label: Text,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            look: HoverLook::Emoji(emoji, picture, label),
            on_click: std::rc::Rc::new(on_click),
            locked: None,
        }
    }

    /// An icon button named `label`.
    pub fn icon(
        id: impl Into<ElementId>,
        icon: IconName,
        label: Text,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            look: HoverLook::Icon(icon, label),
            on_click: std::rc::Rc::new(on_click),
            locked: None,
        }
    }

    /// Greys it out with `why` as its tooltip, while there is a reason.
    #[must_use]
    pub fn locked(mut self, why: Option<SharedString>) -> Self {
        self.locked = why;
        self
    }
}

/// The floating bar over a hovered message (UI-25): quick reactions and
/// action icons, then More, which opens the message menu.
#[derive(IntoElement)]
pub struct HoverBar {
    buttons: Vec<HoverButton>,
    more: Option<(ElementId, MenuSource)>,
    mark: Option<Entity<crate::MenuMark>>,
    menu_open: Rc<Cell<bool>>,
}

/// Builds the message menu when it opens.
pub type MenuSource = std::rc::Rc<dyn Fn(&App) -> Vec<crate::kit::MenuItem>>;

impl HoverBar {
    /// A bar of `buttons`.
    pub fn new(buttons: Vec<HoverButton>) -> Self {
        Self {
            buttons,
            more: None,
            mark: None,
            menu_open: Rc::default(),
        }
    }

    /// Ends the bar with More, opening the menu `items` builds.
    #[must_use]
    pub fn more(mut self, id: impl Into<ElementId>, items: MenuSource) -> Self {
        self.more = Some((id.into(), items));
        self
    }

    /// Has More's menu in `mark` while it is open.
    #[must_use]
    pub fn mark(mut self, mark: Entity<crate::MenuMark>) -> Self {
        self.mark = Some(mark);
        self
    }
}

impl RenderOnce for HoverBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        // The keyboard has the menu of the message, which holds all of these.
        crate::with_stops(false, || self.bar(cx))
    }
}

impl HoverBar {
    fn bar(self, cx: &mut App) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        let c = t.colors;
        let (menu_open, mark) = (self.menu_open, self.mark);
        div()
            .debug_selector(|| "hover-bar".into())
            // A press on the bar is not a click on the row.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .flex()
            .items_center()
            .gap(px(2.))
            .p(px(2.))
            .rounded(t.radius.md)
            .bg(c.bg_secondary)
            .border_1()
            .border_color(c.border)
            .shadow_md()
            .children(self.buttons.into_iter().map(|b| {
                let f = b.on_click;
                let selector = format!("hover-{}", b.id);
                if let Some(why) = b.locked {
                    let inside = match b.look {
                        HoverLook::Emoji(emoji, picture, _) => {
                            emoji_or_text(picture, emoji, px(20.))
                        }
                        HoverLook::Icon(name, _) => crate::kit::icon(name)
                            .size(px(16.))
                            .text_color(c.interactive_muted)
                            .into_any_element(),
                    };
                    return div()
                        .debug_selector(move || selector.clone())
                        .id(b.id)
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(t.text.lg)
                        .opacity(LOCKED_OPACITY)
                        .tooltip(crate::kit::tooltip(why))
                        .child(inside)
                        .into_any_element();
                }
                match b.look {
                    HoverLook::Emoji(emoji, picture, label) => div()
                        .debug_selector(move || selector.clone())
                        .id(b.id)
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(t.radius.sm)
                        .cursor_pointer()
                        .text_size(t.text.lg)
                        .hover(move |s| s.bg(c.modifier_hover))
                        .tooltip(crate::kit::tooltip(label.resolve()))
                        .on_click(move |_, window, cx| f(window, cx))
                        .child(emoji_or_text(picture, emoji, px(20.)))
                        .into_any_element(),
                    HoverLook::Icon(icon, label) => div()
                        .debug_selector(move || selector.clone())
                        .child(
                            crate::kit::Button::icon(b.id, icon, label)
                                .small()
                                .on_click(move |window, cx| f(window, cx)),
                        )
                        .into_any_element(),
                }
            }))
            .when_some(self.more, |d, (id, items)| {
                d.child(
                    div().debug_selector(|| "hover-more".into()).child(
                        crate::kit::Button::icon(
                            id,
                            IconName::Ellipsis,
                            Text::new(Key::ActionMore),
                        )
                        .small()
                        .with_menu_from_tracked(
                            move |cx| items(cx),
                            mark,
                            move |open| menu_open.set(open),
                        ),
                    ),
                )
            })
    }
}
