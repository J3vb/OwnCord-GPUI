//! `RichTextView` (section 8): a message's parsed markup, drawn at the
//! current client's look on theme tokens.
//!
//! The parse ([`RichText`]) comes ready from the core. Drawing resolves what
//! runs refer to (members, roles, channels, timestamps) through a
//! [`Resolve`] the feature supplies, lays each block out into one string
//! with styled spans ([`lay_out`], pure and tested), and draws the spans as
//! GPUI text runs. Clicks on links, mentions, channels and spoilers come
//! back as [`RichAction`]s; this crate never opens anything itself.
//!
//! Styling follows the current client's message stylesheet (styles/app/
//! messages.css: `.mention`, `.channel-mention`, `.md-*`, `.msg-spoiler`,
//! `.msg-codeblock`). GPUI text runs have no padding or corner radius, so
//! chips are a tinted run without the 2 px side padding (G-225).

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Corners, ElementId, EntityId, FontStyle, FontWeight,
    Hsla, InteractiveElement as _, InteractiveText, IntoElement, MouseDownEvent,
    ParentElement as _, RenderImage, RenderOnce, SharedString, StatefulInteractiveElement as _,
    StrikethroughStyle, Styled as _, StyledText, Task, TextLayout, TextRun, UnderlineStyle, Window,
    canvas, div, point, prelude::FluentBuilder as _, px, relative, size,
};
use owncord_client::types::{ChannelId, Mentions, MessageId, RoleId, UserId};
use owncord_text::deep_link::{InviteCode, InviteInput, LinkHost};
use owncord_text::link::{LinkCheck, LinkDoubt, check_link, names_other_site};
use owncord_text::{
    BlockKind, HeadingLevel, LinkForm, ListMarker, MAX_BLOCKS, RichText, Run, RunKind, Style,
    TimestampStyle, is_bidi_control, is_zero_width,
};

use crate::link_stops::{PressLink, link_stops};
use crate::row_focus::{focus_ring, pressable_if, stops};
use crate::selectable::{Selectable, ends_a_selection};
use crate::span_tips::SpanTips;
use owncord_viewmodel::emoji_catalog::count_emoji;

use crate::fonts::MONO_FONT;
use crate::text::{Key, Text, UserText};
use crate::theme::{Colors, Theme};

/// What the renderer looks up. Every method answers from the live stores;
/// `None` means "does not resolve" and the run shows its fallback.
pub trait Resolve {
    /// A member's display name.
    fn user(&self, id: UserId) -> Option<SharedString>;
    /// The member an `@name` token means, among the users the server says
    /// the message mentions (`among`), and the text to show for it: the
    /// display name plus any trailing characters the token matched through.
    fn user_by_name(&self, name: &str, among: &[UserId]) -> Option<(UserId, SharedString)>;
    /// Whether `id` is the signed-in user.
    fn is_me(&self, id: UserId) -> bool;
    /// A role's name and colour.
    fn role(&self, id: RoleId) -> Option<(SharedString, Option<Hsla>)>;
    /// Whether the signed-in user holds `id`.
    fn holds_role(&self, id: RoleId) -> bool;
    /// A channel by `#name`.
    fn channel_by_name(&self, name: &str) -> Option<ChannelId>;
    /// A channel's label (`#name`, `@name` for a DM) when the reader can
    /// see it.
    fn channel_label(&self, id: ChannelId) -> Option<SharedString>;
    /// `<t:unix:style>` in the reader's time zone and region (UI-06).
    fn timestamp(&self, unix: i64, style: TimestampStyle) -> SharedString;
    /// The username of `id`, without `@`.
    fn username(&self, _id: UserId) -> Option<SharedString> {
        None
    }
    /// What a pasted invite for the server `host` reads as.
    fn invite(&self, host: Option<&LinkHost>) -> SharedString {
        match host {
            Some(host) => Text::new(Key::InviteJoinServer)
                .arg("server", host.as_str().to_owned())
                .resolve(),
            None => Text::new(Key::InviteJoin).resolve(),
        }
    }
    /// The server emoji `:shortcode:` names; `None` when it names none, or
    /// its picture will not load, and the text shows as typed.
    fn custom_emoji(&self, _shortcode: &str) -> Option<EmojiPicture> {
        None
    }
}

/// A server emoji's picture.
#[derive(Clone)]
pub enum EmojiPicture {
    /// On its way: its place is kept empty.
    Loading,
    /// Ready to draw.
    Ready(Arc<RenderImage>),
    /// One that moves: its first frame, and what gives the one on show.
    Moving(Arc<RenderImage>, EmojiFrames),
}

/// Asks for the frame of a moving emoji that the view given draws now; `None`
/// while it stands still. Who draws a frame is drawn again for the next one.
#[derive(Clone)]
pub struct EmojiFrames(pub Arc<GiveFrame>);

/// See [`EmojiFrames`].
pub type GiveFrame = dyn Fn(EntityId, &mut App) -> Option<Arc<RenderImage>> + Send + Sync;

impl EmojiPicture {
    /// What to draw now, and whether it plays; `None` while it loads. Only
    /// while drawing.
    pub(crate) fn now(&self, window: &Window, cx: &mut App) -> Option<(Arc<RenderImage>, bool)> {
        match self {
            Self::Loading => None,
            Self::Ready(image) => Some((Arc::clone(image), false)),
            Self::Moving(still, frames) => {
                let active = window.is_window_active();
                let frame = active.then(|| (frames.0)(window.current_view(), cx));
                Some(match frame.flatten() {
                    Some(frame) => (frame, true),
                    None => (Arc::clone(still), false),
                })
            }
        }
    }
}

impl std::fmt::Debug for EmojiPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Loading => "Loading",
            Self::Ready(_) => "Ready",
            Self::Moving(..) => "Moving",
        })
    }
}

impl PartialEq for EmojiPicture {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Loading, Self::Loading) => true,
            (Self::Ready(a), Self::Ready(b)) | (Self::Moving(a, _), Self::Moving(b, _)) => {
                Arc::ptr_eq(a, b)
            }
            _ => false,
        }
    }
}

/// A server emoji's side in message text, in ems (22 px at 16 px text, as
/// the current client's `.custom-emoji`).
pub const EMOJI_EMS: f32 = 1.375;

/// What holds a server emoji's place in a line: no-break spaces, so a wrap
/// never splits it, then a thin space, after which a line may break. About
/// [`EMOJI_EMS`] wide (G-469).
const EMOJI_PLACE: &str = "\u{a0}\u{a0}\u{a0}\u{a0}\u{2009}";

/// The text size of a message of nothing but emoji, and the side of its
/// server emoji.
pub const JUMBO: f32 = 48.;

/// The most emoji a message may hold to be drawn large.
const MAX_JUMBO: usize = 27;

/// What holds a server emoji's place in a large message, where the picture
/// is as wide as the text size: about 1.05 ems.
const JUMBO_PLACE: &str = "\u{a0}\u{a0}\u{a0}\u{2009}";

/// Whether `rich` is nothing but emoji, few enough to be drawn large, as
/// the current client's `isEmojiOnlyMessage`. `server` tells which
/// shortcodes are the server's emoji.
pub fn is_jumbo(rich: &RichText, server: impl Fn(&str) -> bool) -> bool {
    let mut n: usize = 0;
    for b in rich.blocks() {
        if b.quote_depth > 0 || b.kind != BlockKind::Paragraph {
            return false;
        }
        for run in rich.block_runs(b) {
            if run.style != Style::NONE || run.link.is_some() || run.spoiler.is_some() {
                return false;
            }
            let here = match &run.kind {
                RunKind::CustomEmoji { shortcode } => server(shortcode).then_some(1),
                RunKind::Text => count_emoji(rich.run_text(run)),
                _ => None,
            };
            let Some(here) = here else {
                return false;
            };
            n = n.saturating_add(here);
        }
    }
    (1..=MAX_JUMBO).contains(&n)
}

/// What a click on link `ix` of `rich` may do, by the link policy
/// (`owncord_text::link::check_link`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkOpen {
    /// Open this URL.
    Open(String),
    /// Ask first (UI-140).
    Confirm(Box<Leaving>),
    /// Not a link the policy opens.
    Refused,
}

/// A link that asks before it opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leaving {
    /// Where it goes.
    pub link: LinkCheck,
    /// Its text, when that is not the address.
    pub says: Option<String>,
    /// Why it deserves a second look.
    pub doubt: Option<LinkDoubt>,
}

/// The policy's answer for link `ix` of `rich`; `trusted` tells which hosts
/// the user trusts.
pub fn link_to_open(rich: &RichText, ix: u32, trusted: impl Fn(&str) -> bool) -> LinkOpen {
    let Some(link) = usize::try_from(ix).ok().and_then(|i| rich.links().get(i)) else {
        return LinkOpen::Refused;
    };
    match check_link(&link.target, link.form, trusted) {
        None => LinkOpen::Refused,
        Some(check) if check.confirm => {
            let text = (link.form == LinkForm::Masked).then(|| label(rich, ix));
            let other = text.as_ref().is_some_and(|text| {
                let plain: String = text.chars().filter(|c| !is_hidden(*c)).collect();
                let turned = text.contains(is_bidi_control);
                names_other_site(&plain, &check.host)
                    // Marks can turn the text around in the message.
                    || (turned
                        && names_other_site(&plain.chars().rev().collect::<String>(), &check.host))
            });
            let says = text.map(|text| text.replace(is_bidi_control, ""));
            let doubt = check.doubt.or(other.then_some(LinkDoubt::OtherSite));
            LinkOpen::Confirm(Box::new(Leaving {
                link: check,
                says,
                doubt,
            }))
        }
        Some(c) => LinkOpen::Open(c.url.into()),
    }
}

/// Whether `c` draws nothing itself.
fn is_hidden(c: char) -> bool {
    is_bidi_control(c) || is_zero_width(c)
}

/// The text of link `ix`, on one line.
fn label(rich: &RichText, ix: u32) -> String {
    let within = |mut link: Option<u32>| {
        while let Some(at) = link.filter(|at| *at != ix) {
            link = usize::try_from(at)
                .ok()
                .and_then(|at| rich.links().get(at)?.parent);
        }
        link.is_some()
    };
    let runs = rich.runs().iter().filter(|r| within(r.link));
    let text: String = runs.map(|r| rich.run_text(r)).collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Resolves nothing: every run shows its fallback (tests, previews).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoResolve;

impl Resolve for NoResolve {
    fn user(&self, _: UserId) -> Option<SharedString> {
        None
    }
    fn user_by_name(&self, _: &str, _: &[UserId]) -> Option<(UserId, SharedString)> {
        None
    }
    fn is_me(&self, _: UserId) -> bool {
        false
    }
    fn role(&self, _: RoleId) -> Option<(SharedString, Option<Hsla>)> {
        None
    }
    fn holds_role(&self, _: RoleId) -> bool {
        false
    }
    fn channel_by_name(&self, _: &str) -> Option<ChannelId> {
        None
    }
    fn channel_label(&self, _: ChannelId) -> Option<SharedString> {
        None
    }
    fn timestamp(&self, unix: i64, _: TimestampStyle) -> SharedString {
        unix.to_string().into()
    }
}

/// A click on a run, for the feature to act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RichAction {
    /// A link: index into [`RichText::links`]; the feature applies the link
    /// policy (`owncord_text::link`) before opening.
    Link(u32),
    /// A user mention: open the profile.
    User(UserId),
    /// A channel mention: open the channel.
    Channel(ChannelId),
    /// A pasted message link.
    Message {
        /// The channel.
        channel: ChannelId,
        /// The message.
        message: MessageId,
    },
    /// A pasted invite link.
    Invite(InviteInput),
    /// Reveal a spoiler (its id).
    Spoiler(u32),
}

/// How a span is tinted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Chip {
    /// `@user`, `@everyone`, `@here`; `me` when it pings the reader.
    Mention {
        /// It pings the reader.
        me: bool,
    },
    /// `@role`, in the role's colour.
    Role {
        /// The reader holds the role.
        me: bool,
        /// The role's colour.
        color: Option<Hsla>,
    },
    /// `#channel`.
    Channel,
    /// A pasted message link: `#channel` and "Jump".
    MessageLink,
    /// A pasted invite link: "Join" and its server.
    Invite,
    /// `<t:...>`.
    Timestamp,
    /// The muted "(edited)" after an edited message's text.
    Edited,
}

/// One styled stretch of a laid-out block.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    /// Byte range in the block's text.
    pub range: Range<usize>,
    /// Inline style.
    pub style: Style,
    /// Tint, if any.
    pub chip: Option<Chip>,
    /// Drawn as a link.
    pub link: bool,
    /// The spoiler hiding it, if any.
    pub spoiler: Option<u32>,
    /// The server emoji drawn over it.
    pub emoji: Option<EmojiPicture>,
    /// What hovering it says.
    pub title: Option<SharedString>,
    /// What a click does once any spoiler over it is open.
    pub action: Option<RichAction>,
}

impl Span {
    /// What a click does, given the spoilers open: a closed spoiler opens.
    pub fn click(&self, revealed: &HashSet<u32>) -> Option<RichAction> {
        match self.spoiler {
            Some(id) if !revealed.contains(&id) => Some(RichAction::Spoiler(id)),
            _ => self.action.clone(),
        }
    }
}

/// One block, as drawn: its text and spans.
#[derive(Debug, Clone, PartialEq)]
pub struct LaidBlock {
    /// What it is.
    pub kind: BlockKind,
    /// Quote nesting.
    pub quote_depth: u8,
    /// The displayed text.
    pub text: String,
    /// Spans covering `text` in order, without gaps.
    pub spans: Vec<Span>,
}

/// Lays `rich` out for drawing: resolves every run and builds each block's
/// displayed text. Spans cover their block's text exactly, so they can be
/// handed to GPUI as text runs.
pub fn lay_out(rich: &RichText, mentions: &Mentions, r: &dyn Resolve) -> Vec<LaidBlock> {
    rich.blocks()
        .iter()
        .map(|b| {
            let mut text = String::new();
            let mut spans = Vec::new();
            for run in rich.block_runs(b) {
                let emoji = match &run.kind {
                    RunKind::CustomEmoji { shortcode } => r.custom_emoji(shortcode),
                    _ => None,
                };
                let (shown, chip, action) = match emoji {
                    Some(_) => (EMOJI_PLACE.into(), None, None),
                    None => resolve_run(rich, run, mentions, r),
                };
                if shown.is_empty() {
                    continue;
                }
                let start = text.len();
                text.push_str(&shown);
                let title = if emoji.is_some() {
                    Some(user_text(rich.run_text(run).to_owned()))
                } else {
                    tip(rich, run, &shown, action.as_ref(), r)
                };
                let action = action.or(run.link.map(RichAction::Link));
                spans.push(Span {
                    range: start..text.len(),
                    style: run.style,
                    chip,
                    link: run.link.is_some() && chip.is_none(),
                    spoiler: run.spoiler,
                    emoji,
                    title,
                    action,
                });
            }
            LaidBlock {
                kind: b.kind.clone(),
                quote_depth: b.quote_depth,
                text,
                spans,
            }
        })
        .collect()
}

/// `rich` as one line of plain words with its names resolved, spoilers
/// hidden (a DM's last message in a list).
pub fn one_line(rich: &RichText, r: &dyn Resolve) -> SharedString {
    let hidden = Text::new(Key::SpoilerHidden).resolve();
    let none = Mentions::default();
    let line = rich.one_line(&hidden, |run| {
        Some(resolve_run(rich, run, &none, r).0.to_string())
    });
    line.into()
}

fn resolve_run(
    rich: &RichText,
    run: &Run,
    m: &Mentions,
    r: &dyn Resolve,
) -> (SharedString, Option<Chip>, Option<RichAction>) {
    let raw = || SharedString::from(rich.run_text(run).to_owned());
    // As the current client (J3vb/OwnCord `Client/src/features/messaging/
    // content/contentMentions.ts`): the server's mention lists decide what
    // pings; a name nobody can resolve is plain text.
    match &run.kind {
        RunKind::UserMention(id) => match id.and_then(|id| r.user(id).map(|n| (id, n))) {
            Some((id, name)) => {
                let me = r.is_me(id) && m.users.contains(&id);
                (
                    user_text(format!("@{name}")),
                    Some(Chip::Mention { me }),
                    Some(RichAction::User(id)),
                )
            }
            None => (Text::new(Key::MentionUnknownUser).resolve(), None, None),
        },
        RunKind::RoleMention(id) => match id.and_then(|id| r.role(id).map(|n| (id, n))) {
            Some((id, (name, color))) if m.roles.contains(&id) => (
                user_text(format!("@{name}")),
                Some(Chip::Role {
                    me: r.holds_role(id),
                    color,
                }),
                None,
            ),
            // The server dropped this ping: it reads as the text it is.
            Some((_, (name, _))) => (user_text(format!("@{name}")), None, None),
            None => (Text::new(Key::MentionDeletedRole).resolve(), None, None),
        },
        RunKind::NameMention(name) => match r.user_by_name(name, &m.users) {
            Some((id, shown)) => (
                shown,
                Some(Chip::Mention { me: r.is_me(id) }),
                Some(RichAction::User(id)),
            ),
            None => (raw(), None, None),
        },
        RunKind::Everyone if m.everyone => (raw(), Some(Chip::Mention { me: true }), None),
        RunKind::Here if m.here => (raw(), Some(Chip::Mention { me: true }), None),
        RunKind::ChannelName(name) => match r.channel_by_name(name) {
            Some(id) => (
                r.channel_label(id).unwrap_or_else(raw),
                Some(Chip::Channel),
                Some(RichAction::Channel(id)),
            ),
            None => (raw(), None, None),
        },
        RunKind::MessageLink { channel, message } => match r.channel_label(*channel) {
            Some(label) => (
                Text::new(Key::MessageLinkJump)
                    .arg("channel", label)
                    .resolve(),
                Some(Chip::MessageLink),
                Some(RichAction::Message {
                    channel: *channel,
                    message: *message,
                }),
            ),
            // A channel the reader cannot see reads as the link it was.
            None => (raw(), None, None),
        },
        RunKind::InviteLink { code, host } => {
            let host = host.as_deref().map(LinkHost::new);
            match (InviteCode::new(&code.to_ascii_lowercase()), host) {
                (Some(code), host) if host != Some(None) => {
                    let host = host.flatten();
                    (
                        user_text(r.invite(host.as_ref()).to_string()),
                        Some(Chip::Invite),
                        Some(RichAction::Invite(InviteInput {
                            code,
                            host,
                            cert: None,
                        })),
                    )
                }
                // No server takes such a link: it reads as its text.
                _ => (raw(), None, None),
            }
        }
        RunKind::Timestamp { unix, style } => {
            (r.timestamp(*unix, *style), Some(Chip::Timestamp), None)
        }
        // A shortcode that names no server emoji shows its text.
        _ => (raw(), None, None),
    }
}

/// What hovering a run says, where that is more than the run shows: the
/// address behind a link's words, a member's username, the full date.
fn tip(
    rich: &RichText,
    run: &Run,
    shown: &str,
    action: Option<&RichAction>,
    r: &dyn Resolve,
) -> Option<SharedString> {
    let link = run.link.and_then(|ix| rich.links().get(ix as usize));
    if let Some(link) = link.filter(|l| l.form == LinkForm::Masked) {
        return Some(user_text(link.target.to_string()));
    }
    let to = |key, id| {
        r.channel_label(id)
            .map(|label| Text::new(key).arg("channel", label).resolve())
    };
    match (&run.kind, action) {
        (RunKind::Timestamp { unix, .. }, _) => {
            Some(r.timestamp(*unix, TimestampStyle::LongDateTime))
        }
        (_, Some(RichAction::User(id))) => r
            .username(*id)
            .map(|name| user_text(format!("@{name}")))
            .filter(|name| **name != *shown),
        (_, Some(RichAction::Channel(id))) => to(Key::ChannelGoTo, *id),
        (_, Some(RichAction::Message { channel, .. })) => to(Key::MessageJumpIn, *channel),
        _ => None,
    }
}

fn user_text(s: String) -> SharedString {
    UserText::new(s).0
}

/// What a click on a run does.
pub type OnAction = Rc<dyn Fn(RichAction, &mut Window, &mut App)>;

/// Hears what a mouse press in a body lands on ([`RichTextView::on_press`]).
pub type OnPress = Rc<dyn Fn(&RichAction, &MouseDownEvent, &mut App)>;

/// A message body.
#[derive(IntoElement)]
pub struct RichTextView {
    id: ElementId,
    blocks: Rc<[LaidBlock]>,
    revealed: Rc<HashSet<u32>>,
    color: Option<Hsla>,
    order: Option<u64>,
    on_action: Option<OnAction>,
    on_press: Option<OnPress>,
    jumbo: bool,
    /// Whether Tab stops at the links.
    stops: bool,
}

impl RichTextView {
    /// `markup` drawn as a message body that does nothing: a sample.
    pub fn sample(id: impl Into<ElementId>, markup: &str) -> Self {
        let rich = owncord_text::parse(markup);
        Self::new(id, &rich, &Mentions::default(), &NoResolve)
    }

    /// The body of `rich`. `id` must be unique among the visible bodies.
    pub fn new(
        id: impl Into<ElementId>,
        rich: &RichText,
        mentions: &Mentions,
        resolve: &dyn Resolve,
    ) -> Self {
        Self {
            id: id.into(),
            blocks: lay_out(rich, mentions, resolve).into(),
            revealed: Rc::default(),
            color: None,
            order: None,
            on_action: None,
            on_press: None,
            jumbo: false,
            stops: stops(),
        }
    }

    /// Draws a message of nothing but emoji large ([`is_jumbo`]). Before
    /// [`Self::edited`].
    pub fn jumbo(mut self, jumbo: bool) -> Self {
        if jumbo {
            self.jumbo = true;
            self.blocks = with_jumbo(&self.blocks).into();
        }
        self
    }

    /// Ends the body with a muted `label` ("(edited)"): after the last
    /// line when that is plain text outside a quote, else on a line of its
    /// own, as the current client places it. Hovering it shows `title`.
    pub fn edited(mut self, label: impl Into<SharedString>, title: Option<SharedString>) -> Self {
        self.blocks = with_edited(&self.blocks, &label.into(), title, self.jumbo).into();
        self
    }

    /// The spoilers revealed so far.
    pub fn revealed(mut self, revealed: Rc<HashSet<u32>>) -> Self {
        self.revealed = revealed;
        self
    }

    /// The body text colour (a pending or failed echo is muted or red).
    pub fn text_color(mut self, color: Hsla) -> Self {
        self.color = Some(color);
        self
    }

    /// Lets the mouse select the text, also across bodies: `order` is this
    /// one's place among them. The id must then stay the body's own while
    /// rows come and go around it.
    pub fn selectable(mut self, order: u64) -> Self {
        self.order = Some(order);
        self
    }

    /// What a click on a link, mention, channel or spoiler does.
    pub fn on_action(mut self, f: impl Fn(RichAction, &mut Window, &mut App) + 'static) -> Self {
        self.on_action = Some(Rc::new(f));
        self
    }

    /// Hears each mouse press (any button) on something a click acts on,
    /// before the elements around the body do.
    pub fn on_press(
        mut self,
        f: impl Fn(&RichAction, &MouseDownEvent, &mut App) + 'static,
    ) -> Self {
        self.on_press = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for RichTextView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ctx = Ctx {
            id: self.id.clone(),
            revealed: self.revealed,
            color: self.color,
            order: self.order,
            on_action: self.on_action,
            on_press: self.on_press,
            jumbo: self.jumbo,
            stops: self.stops,
        };
        let blocks = self.blocks;
        div()
            .flex()
            .flex_col()
            .children(quoted(&ctx, &blocks, 0, 0, window, cx))
    }
}

struct Ctx {
    id: ElementId,
    revealed: Rc<HashSet<u32>>,
    color: Option<Hsla>,
    order: Option<u64>,
    on_action: Option<OnAction>,
    on_press: Option<OnPress>,
    jumbo: bool,
    /// Whether Tab stops at the links.
    stops: bool,
}

/// The block orders one body can use: one for each block it may have.
pub const BLOCK_ORDERS: u64 = (MAX_BLOCKS as u64).next_power_of_two();

/// The text the mouse selected, when all of it is in the body drawn with
/// [`RichTextView::selectable`]`(order)`.
pub fn selected_in(order: u64, window: &mut Window, cx: &mut App) -> Option<String> {
    let first = order.saturating_mul(BLOCK_ORDERS);
    let blocks = first..first.saturating_add(BLOCK_ORDERS);
    crate::selectable::selected_in(&blocks, window, cx)
}

/// How much of the text's colour the ground of code, the bar over a closed
/// spoiler and that bar under the mouse have. The colours of the theme's
/// surfaces are too near the chat's, in Midnight the same.
const CODE_GROUND: f32 = 0.1;
const SPOILER_BAR: f32 = 0.24;
const SPOILER_HOVER: f32 = 0.4;

/// How long a code block's button says "Copied!".
const COPIED_FOR: Duration = Duration::from_secs(2);

impl Ctx {
    /// `child`, which draws block `b` (the `ix`th) with `layout`, with its
    /// tooltips and as a part of what the mouse can select.
    fn finish(
        &self,
        ix: usize,
        b: &LaidBlock,
        layout: TextLayout,
        child: impl IntoElement,
        tips: Vec<(Range<usize>, SharedString)>,
        cx: &App,
    ) -> AnyElement {
        let child = if tips.is_empty() {
            child.into_any_element()
        } else {
            let id = ElementId::NamedChild(
                std::sync::Arc::new(self.id.clone()),
                format!("tips-{ix}").into(),
            );
            SpanTips::new(id, layout.clone(), tips, child).into_any_element()
        };
        let Some(order) = self.order else {
            return child;
        };
        // A server emoji's place copies as what was typed.
        let copied = b
            .spans
            .iter()
            .filter(|s| s.emoji.is_some())
            .filter_map(|s| Some((s.range.clone(), s.title.clone()?)))
            .collect();
        let block = u64::try_from(ix).map_or(BLOCK_ORDERS, |ix| ix.min(BLOCK_ORDERS - 1));
        Selectable::new(
            ElementId::NamedChild(
                std::sync::Arc::new(self.id.clone()),
                format!("select-{ix}").into(),
            ),
            order.saturating_mul(BLOCK_ORDERS).saturating_add(block),
            b.text.clone(),
            layout,
            Theme::of(cx).colors.selection(),
            child,
        )
        .copied_as(copied)
        .into_any_element()
    }
}

/// Draws `blocks` (all at `depth` or deeper): a run of deeper blocks goes in
/// one quote bar (`.md-quote`), nested once more for depth 2.
fn quoted(
    ctx: &Ctx,
    blocks: &[LaidBlock],
    first: usize,
    depth: u8,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    let t = *Theme::of(cx);
    let mut out = Vec::new();
    let mut i = 0;
    while i < blocks.len() {
        if blocks[i].quote_depth > depth {
            let end = blocks[i..]
                .iter()
                .position(|b| b.quote_depth <= depth)
                .map_or(blocks.len(), |n| i + n);
            let inner = quoted(ctx, &blocks[i..end], first + i, depth + 1, window, cx);
            out.push(
                div()
                    .my(px(2.))
                    .pl(px(12.))
                    .pr(px(8.))
                    .border_l_4()
                    .border_color(t.colors.border_strong)
                    .rounded(t.radius.sm)
                    .flex()
                    .flex_col()
                    .children(inner)
                    .into_any_element(),
            );
            i = end;
        } else {
            out.push(block(ctx, &blocks[i], first + i, window, cx));
            i += 1;
        }
    }
    out
}

fn block(ctx: &Ctx, b: &LaidBlock, ix: usize, window: &mut Window, cx: &mut App) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    // As large as the text around it: the compact look has smaller text.
    let base = window.text_style().font_size.to_pixels(window.rem_size());
    match &b.kind {
        BlockKind::Heading(level) => {
            let scale = match level {
                HeadingLevel::H1 => 1.5,
                HeadingLevel::H2 => 1.25,
                HeadingLevel::H3 => 1.1,
            };
            div()
                .mt(px(8.))
                .mb(px(4.))
                .text_size(base * scale)
                .line_height(relative(1.3))
                .font_weight(FontWeight::BOLD)
                .text_color(c.header_primary)
                .child(inline(ctx, b, ix, window, cx))
                .into_any_element()
        }
        BlockKind::Subtext => div()
            .text_size(base * 0.8125)
            .line_height(relative(1.3))
            .text_color(c.text_muted)
            .child(inline(ctx, b, ix, window, cx))
            .into_any_element(),
        BlockKind::ListItem { marker, level } => {
            let marker: SharedString = match (marker, level) {
                (ListMarker::Number(n), _) => format!("{n}.").into(),
                (ListMarker::Bullet, 0) => "\u{2022}".into(),
                (ListMarker::Bullet, _) => "\u{25e6}".into(),
            };
            div()
                .my(px(1.))
                .pl(px(if *level == 0 { 4. } else { 24. }))
                .flex()
                .gap(px(6.))
                .child(
                    div()
                        .flex_none()
                        .min_w(px(12.))
                        .text_color(c.text_muted)
                        .child(marker),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(inline(ctx, b, ix, window, cx)),
                )
                .into_any_element()
        }
        BlockKind::CodeBlock { language } => {
            code_block(ctx, b, ix, language.as_deref(), window, cx)
        }
        _ => {
            let large = ctx.jumbo && !b.spans.iter().any(|s| s.chip == Some(Chip::Edited));
            div()
                .when(large, |d| {
                    d.debug_selector(|| "jumbo".into())
                        .text_size(px(JUMBO))
                        .line_height(relative(1.15))
                })
                .child(inline(ctx, b, ix, window, cx))
                .into_any_element()
        }
    }
}

fn code_block(
    ctx: &Ctx,
    b: &LaidBlock,
    ix: usize,
    language: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let group: SharedString = format!("code-{ix}").into();
    let copy_text = b.text.clone();
    let child_id = |name: &str| {
        ElementId::NamedChild(
            std::sync::Arc::new(ctx.id.clone()),
            format!("{name}-{ix}").into(),
        )
    };
    let ring = focus_ring(cx);
    // The click whose "Copied!" still shows.
    let copied = window.use_keyed_state(child_id("code-copied"), cx, |_, _| None::<Task<()>>);
    let label = if copied.read(cx).is_some() {
        Key::CodeCopied
    } else {
        Key::CodeCopy
    };
    let code = StyledText::new(b.text.clone());
    let layout = code.layout().clone();
    let code = ctx.finish(ix, b, layout, code, Vec::new(), cx);
    div()
        .id(ElementId::NamedChild(
            std::sync::Arc::new(ctx.id.clone()),
            format!("code-{ix}").into(),
        ))
        .group(group.clone())
        .relative()
        .mt(px(4.))
        .child(
            div()
                .id(ElementId::NamedChild(
                    std::sync::Arc::new(ctx.id.clone()),
                    format!("code-body-{ix}").into(),
                ))
                .bg(c.text_normal.opacity(CODE_GROUND))
                .border_1()
                .border_color(c.border)
                .rounded(t.radius.md)
                .p(px(12.))
                .when(language.is_some(), |d| d.pt(px(20.)))
                .font_family(MONO_FONT)
                .text_size(t.text.sm)
                .line_height(relative(1.5))
                .whitespace_nowrap()
                .overflow_x_scroll()
                .restrict_scroll_to_axis()
                .child(code),
        )
        .when_some(language, |d, lang| {
            d.child(
                div()
                    .absolute()
                    .top(px(4.))
                    .left(px(10.))
                    .font_family(MONO_FONT)
                    .text_size(t.text.xxs)
                    .text_color(c.text_muted)
                    .child(UserText::new(lang.to_uppercase()).0),
            )
        })
        .child(
            pressable_if(ctx.stops, div().id(child_id("code-copy")), cx)
                .absolute()
                .top(px(4.))
                .right(px(4.))
                .px(px(8.))
                .py(px(2.))
                .text_size(t.text.xs)
                .bg(c.bg_tertiary)
                .border_1()
                .border_color(c.border)
                .rounded(t.radius.sm)
                .text_color(c.text_muted)
                // Not invisible, which Tab would pass by.
                .opacity(0.)
                .group_hover(group, |s| s.opacity(1.))
                .focus_visible(move |s| s.opacity(1.).shadow(ring))
                .hover(|s| s.bg(c.bg_hover).text_color(c.text_normal))
                .cursor_pointer()
                .debug_selector(move || {
                    if label == Key::CodeCopied {
                        "code-copied"
                    } else {
                        "code-copy"
                    }
                    .into()
                })
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                    copied.update(cx, |copied, cx| {
                        *copied = Some(cx.spawn(async |this, cx| {
                            cx.background_executor().timer(COPIED_FOR).await;
                            let _ = this.update(cx, |copied, cx| {
                                *copied = None;
                                cx.notify();
                            });
                        }));
                        cx.notify();
                    });
                })
                .child(Text::new(label).resolve()),
        )
        .into_any_element()
}

/// The colours of the words and the ground of `chip` in a text of the colour
/// `normal`.
pub(crate) fn chip_colors(chip: Chip, normal: Hsla, cx: &App) -> (Hsla, Option<Hsla>) {
    let c = Theme::of(cx).colors;
    let boxed = |ink, tint, most| {
        let (ink, ground) = c.chip(ink, tint, most);
        (ink, Some(ground))
    };
    match chip {
        Chip::Mention { me: true } => boxed(c.text_warning, c.yellow, 0.28),
        Chip::Mention { me: false } => boxed(c.text_link, c.accent, 0.3),
        Chip::Channel => boxed(c.text_link, c.accent, 0.26),
        Chip::MessageLink | Chip::Invite => boxed(c.text_link, c.accent, 0.18),
        Chip::Role { me, color } => {
            let color = Theme::name_color(color, cx);
            let role = color.unwrap_or(if me { c.text_warning } else { c.text_link });
            let (tint, most) = if me {
                (c.yellow, 0.28)
            } else {
                (color.unwrap_or(c.accent), 0.25)
            };
            boxed(mix(role, c.text_normal, 0.65), tint, most)
        }
        Chip::Timestamp => (normal, Some(c.modifier_hover)),
        Chip::Edited => (c.text_muted, None),
    }
}

/// The bar over a closed spoiler, lighter while the mouse is on it.
pub(crate) fn spoiler_bar(hovered: bool, c: &Colors) -> Hsla {
    let share = if hovered { SPOILER_HOVER } else { SPOILER_BAR };
    c.text_normal.opacity(share)
}

/// A block's text as styled runs, with its clickable spans.
fn inline(ctx: &Ctx, b: &LaidBlock, ix: usize, window: &mut Window, cx: &mut App) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let style = window.text_style();
    let normal = ctx.color.unwrap_or(c.text_normal);
    let id = ElementId::NamedChild(
        std::sync::Arc::new(ctx.id.clone()),
        format!("text-{ix}").into(),
    );
    // The closed spoilers, and the one the mouse is on.
    let closed: Vec<(Range<usize>, u32)> = b
        .spans
        .iter()
        .filter_map(|s| Some((s.range.clone(), s.spoiler?)))
        .filter(|(_, id)| !ctx.revealed.contains(id))
        .collect();
    let hover =
        (!closed.is_empty()).then(|| window.use_keyed_state(id.clone(), cx, |_, _| None::<u32>));
    let hovered = hover.as_ref().and_then(|h| *h.read(cx));
    let runs: Vec<TextRun> = b
        .spans
        .iter()
        .map(|s| {
            let mut font = style.font();
            if s.style.contains(Style::STRONG) {
                font.weight = FontWeight::BOLD;
            } else if s.chip.is_some_and(|c| c != Chip::Edited) {
                font.weight = FontWeight::MEDIUM;
            }
            if s.style.contains(Style::EM) {
                font.style = FontStyle::Italic;
            }
            if s.style.contains(Style::CODE) {
                font.family = MONO_FONT.into();
            }
            if s.chip == Some(Chip::Mention { me: true }) {
                font.weight = FontWeight::SEMIBOLD;
            }
            let (mut color, mut background) = match s.chip {
                Some(chip) => chip_colors(chip, normal, cx),
                None if s.link => (c.text_link, None),
                None if s.style.contains(Style::CODE) => {
                    (normal, Some(c.text_normal.opacity(CODE_GROUND)))
                }
                None => (normal, None),
            };
            if let Some(id) = s.spoiler {
                if ctx.revealed.contains(&id) {
                    background = Some(c.text_normal.opacity(0.1));
                } else {
                    color = gpui::transparent_black();
                    background = Some(spoiler_bar(hovered == Some(id), &c));
                }
            }
            TextRun {
                len: s.range.len(),
                font,
                color,
                background_color: background,
                underline: (s.style.contains(Style::UNDERLINE)
                    || (s.link && t.adjust.underline_links))
                    .then(|| UnderlineStyle {
                        thickness: px(1.),
                        color: Some(color),
                        wavy: false,
                    }),
                strikethrough: s.style.contains(Style::STRIKE).then(|| StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(color),
                }),
            }
        })
        .collect();
    let text = StyledText::new(b.text.clone()).with_runs(runs);
    let layout = text.layout().clone();
    let emoji = emoji_layer(ctx, b, layout.clone());
    let clickable: Vec<(Range<usize>, RichAction)> = b
        .spans
        .iter()
        .filter_map(|s| s.click(&ctx.revealed).map(|a| (s.range.clone(), a)))
        .collect();
    // What hovering a part says; a closed spoiler does not tell what it hides.
    let titles: Vec<(Range<usize>, SharedString)> = b
        .spans
        .iter()
        .filter(|s| s.spoiler.is_none_or(|id| ctx.revealed.contains(&id)))
        .filter_map(|s| Some((s.range.clone(), s.title.clone()?)))
        .collect();
    let Some(on_action) = ctx.on_action.clone().filter(|_| !clickable.is_empty()) else {
        let text = with_layers(text, emoji.into_iter().collect());
        return ctx.finish(ix, b, layout, text, titles, cx);
    };
    let press = ctx.on_press.clone().map(|f| (f, clickable.clone()));
    let mut layers: Vec<AnyElement> = emoji.into_iter().collect();
    if ctx.stops {
        let (ranges, actions): (Vec<_>, Vec<_>) = whole_links(&clickable).into_iter().unzip();
        let on_action = Rc::clone(&on_action);
        let press: PressLink = Rc::new(move |n, window, cx| {
            if let Some(a) = actions.get(n) {
                on_action(a.clone(), window, cx);
            }
        });
        layers.extend(link_stops(&id, &ranges, &layout, &press, window, cx));
    }
    let (ranges, actions): (Vec<_>, Vec<_>) = clickable.into_iter().unzip();
    let selectable = ctx.order.is_some();
    let text = InteractiveText::new(id, text).on_click(ranges, move |i, window, cx| {
        if selectable && ends_a_selection(window, cx) {
            return;
        }
        if let Some(a) = actions.get(i) {
            on_action(a.clone(), window, cx);
        }
    });
    let text = match hover {
        None => text,
        Some(hover) => text.on_hover(move |at, _, _, cx| {
            let on = at.and_then(|at| closed.iter().find(|(range, _)| range.contains(&at)));
            let on = on.map(|(_, id)| *id);
            if *hover.read(cx) != on {
                hover.update(cx, |h, cx| {
                    *h = on;
                    cx.notify();
                });
            }
        }),
    };
    let Some((on_press, targets)) = press else {
        return ctx.finish(ix, b, layout, with_layers(text, layers), titles, cx);
    };
    let pressed = layout.clone();
    let text = div()
        .on_any_mouse_down(move |ev, _, cx| {
            let Ok(at) = pressed.index_for_position(ev.position) else {
                return;
            };
            if let Some((_, a)) = targets.iter().find(|(range, _)| range.contains(&at)) {
                on_press(a, ev, cx);
            }
        })
        .child(text);
    ctx.finish(ix, b, layout, with_layers(text, layers), titles, cx)
}

/// What can be clicked, one entry for each thing: a link with bold words in
/// it is several spans.
fn whole_links(clickable: &[(Range<usize>, RichAction)]) -> Vec<(Range<usize>, RichAction)> {
    let mut out: Vec<(Range<usize>, RichAction)> = Vec::new();
    for (range, action) in clickable {
        match out.last_mut() {
            Some((last, a)) if last.end == range.start && a == action => last.end = range.end,
            _ => out.push((range.clone(), action.clone())),
        }
    }
    out
}

/// `text` with what is drawn over it: the emoji pictures, the rings of links.
fn with_layers(text: impl IntoElement, layers: Vec<AnyElement>) -> AnyElement {
    if layers.is_empty() {
        return text.into_any_element();
    }
    (div().relative().child(text).children(layers)).into_any_element()
}

/// The server emoji of `b`, painted where the laid-out text keeps their
/// places; `None` when there is none to paint. A closed spoiler hides its
/// emoji.
fn emoji_layer(ctx: &Ctx, b: &LaidBlock, layout: TextLayout) -> Option<AnyElement> {
    let ems = if ctx.jumbo { 1. } else { EMOJI_EMS };
    let pictures: Vec<(Range<usize>, EmojiPicture)> = b
        .spans
        .iter()
        .filter(|s| s.spoiler.is_none_or(|id| ctx.revealed.contains(&id)))
        .filter_map(|s| match &s.emoji {
            Some(EmojiPicture::Loading) | None => None,
            Some(picture) => Some((s.range.clone(), picture.clone())),
        })
        .collect();
    if pictures.is_empty() {
        return None;
    }
    let layer = canvas(
        |_, _, _| (),
        move |_, (), window, cx| {
            // The element's own text size: a heading's emoji are larger.
            let side = window.text_style().font_size.to_pixels(window.rem_size()) * ems;
            for (range, picture) in pictures {
                let Some((image, _)) = picture.now(window, cx) else {
                    continue;
                };
                let (Some(from), Some(to)) = (
                    layout.position_for_index(range.start),
                    layout.position_for_index(range.end),
                ) else {
                    continue;
                };
                // A line that wraps right after it ends on the next one.
                let width = if to.y == from.y { to.x - from.x } else { side };
                let side = side.min(width);
                let origin = point(
                    from.x + (width - side) / 2.,
                    from.y + (layout.line_height() - side) / 2.,
                );
                let place = Bounds::new(origin, size(side, side));
                let bounds = contain(place, &image);
                drop(window.paint_image(place, bounds, Corners::default(), image, 0, false));
            }
        },
    )
    .size_full();
    Some(
        div()
            .debug_selector(|| "emoji-layer".into())
            .absolute()
            .inset_0()
            .child(layer)
            .into_any_element(),
    )
}

/// `image` as large as fits in `place`, centred, its shape kept.
fn contain(place: Bounds<gpui::Pixels>, image: &RenderImage) -> Bounds<gpui::Pixels> {
    let natural = image.size(0);
    let (w, h) = (
        natural.width.0.max(1) as f32,
        natural.height.0.max(1) as f32,
    );
    let scale = (f32::from(place.size.width) / w).min(f32::from(place.size.height) / h);
    let drawn = size(px(w * scale), px(h * scale));
    Bounds::new(
        point(
            place.origin.x + (place.size.width - drawn.width) / 2.,
            place.origin.y + (place.size.height - drawn.height) / 2.,
        ),
        drawn,
    )
}

/// `blocks` with the narrower place of a large server emoji.
fn with_jumbo(blocks: &[LaidBlock]) -> Vec<LaidBlock> {
    let mut out = blocks.to_vec();
    for b in &mut out {
        let mut text = String::new();
        for s in &mut b.spans {
            let start = text.len();
            text.push_str(match s.emoji {
                Some(_) => JUMBO_PLACE,
                None => b.text.get(s.range.clone()).unwrap_or_default(),
            });
            s.range = start..text.len();
        }
        b.text = text;
    }
    out
}

/// `blocks` with `label` appended as an [`Chip::Edited`] span, on a line of
/// its own when `own_line`; hovering it shows `title`.
pub fn with_edited(
    blocks: &[LaidBlock],
    label: &str,
    title: Option<SharedString>,
    own_line: bool,
) -> Vec<LaidBlock> {
    let mut out = blocks.to_vec();
    let span = |range: Range<usize>| Span {
        range,
        style: Style::NONE,
        chip: Some(Chip::Edited),
        link: false,
        spoiler: None,
        emoji: None,
        title: title.clone(),
        action: None,
    };
    let inline = out.last_mut().filter(|b| {
        !own_line
            && b.quote_depth == 0
            && !b.text.is_empty()
            && matches!(
                b.kind,
                BlockKind::Paragraph | BlockKind::ListItem { .. } | BlockKind::Subtext
            )
    });
    if let Some(b) = inline {
        let start = b.text.len();
        b.text.push(' ');
        b.text.push_str(label);
        b.spans.push(span(start..b.text.len()));
    } else {
        out.push(LaidBlock {
            kind: BlockKind::Paragraph,
            quote_depth: 0,
            text: label.to_owned(),
            spans: vec![span(0..label.len())],
        });
    }
    out
}

/// `color-mix(in srgb, a p, b)`.
fn mix(a: Hsla, b: Hsla, p: f32) -> Hsla {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    let l = |x: f32, y: f32| x * p + y * (1. - p);
    gpui::Rgba {
        r: l(a.r, b.r),
        g: l(a.g, b.g),
        b: l(a.b, b.b),
        a: l(a.a, b.a),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The question gets the link's whole text on one line, whatever its
    /// styles, and says when that names another site.
    #[test]
    fn a_named_link_asks_with_its_text() {
        let ask = |text: &str| match link_to_open(&owncord_text::parse(text), 0, |_| false) {
            LinkOpen::Confirm(l) => Some((l.says, l.doubt)),
            _ => None,
        };
        assert_eq!(
            ask("see [the **new** docs](https://a.example/) here"),
            Some((Some("the new docs".to_owned()), None))
        );
        assert_eq!(
            ask("[bank.com](https://a.example/)"),
            Some((Some("bank.com".to_owned()), Some(LinkDoubt::OtherSite)))
        );
        // Characters that do not show do not hide a name.
        for (text, says) in [
            ("[\u{202e}moc.knab](https://a.example/)", "moc.knab"),
            ("[b\u{200b}ank.com](https://a.example/)", "b\u{200b}ank.com"),
        ] {
            let doubt = Some(LinkDoubt::OtherSite);
            assert_eq!(ask(text), Some((Some(says.to_owned()), doubt)));
        }
        assert_eq!(
            ask("https://me@a.example/"),
            Some((None, Some(LinkDoubt::UserName)))
        );
        assert_eq!(ask("https://a.example/"), None);
        let trusted = owncord_text::parse("[docs](https://a.example/)");
        assert_eq!(
            link_to_open(&trusted, 0, |host| host == "a.example"),
            LinkOpen::Open("https://a.example/".to_owned())
        );
    }

    /// `:wave:` is a server emoji whose picture is on its way.
    struct Emoji;

    impl Resolve for Emoji {
        fn user(&self, id: UserId) -> Option<SharedString> {
            NoResolve.user(id)
        }
        fn user_by_name(&self, name: &str, among: &[UserId]) -> Option<(UserId, SharedString)> {
            NoResolve.user_by_name(name, among)
        }
        fn is_me(&self, _: UserId) -> bool {
            false
        }
        fn role(&self, _: RoleId) -> Option<(SharedString, Option<Hsla>)> {
            None
        }
        fn holds_role(&self, _: RoleId) -> bool {
            false
        }
        fn channel_by_name(&self, _: &str) -> Option<ChannelId> {
            None
        }
        fn channel_label(&self, _: ChannelId) -> Option<SharedString> {
            None
        }
        fn timestamp(&self, unix: i64, style: TimestampStyle) -> SharedString {
            NoResolve.timestamp(unix, style)
        }
        fn custom_emoji(&self, shortcode: &str) -> Option<EmojiPicture> {
            (shortcode == "wave").then_some(EmojiPicture::Loading)
        }
    }

    #[test]
    fn a_server_emoji_keeps_a_place_and_an_unknown_one_stays_text() {
        let rich = owncord_text::parse("hi :wave: :nosuch:");
        let blocks = lay_out(&rich, &Mentions::default(), &Emoji);
        assert_eq!(blocks[0].text, format!("hi {EMOJI_PLACE} :nosuch:"));
        let drawn: Vec<&Span> = blocks[0]
            .spans
            .iter()
            .filter(|s| s.emoji.is_some())
            .collect();
        assert_eq!(drawn.len(), 1);
        assert_eq!(
            blocks[0].text.get(drawn[0].range.clone()),
            Some(EMOJI_PLACE)
        );
        assert_eq!(drawn[0].action, None);
    }

    struct Members;

    impl Resolve for Members {
        fn user(&self, id: UserId) -> Option<SharedString> {
            (id.get() == 1).then(|| "Owl".into())
        }
        fn user_by_name(&self, name: &str, among: &[UserId]) -> Option<(UserId, SharedString)> {
            let one = UserId::new(1).unwrap();
            (name == "owl" && among.contains(&one)).then(|| (one, "@Owl".into()))
        }
        fn is_me(&self, id: UserId) -> bool {
            id.get() == 1
        }
        fn role(&self, id: RoleId) -> Option<(SharedString, Option<Hsla>)> {
            (id.get() == 3).then(|| ("mods".into(), None))
        }
        fn holds_role(&self, id: RoleId) -> bool {
            id.get() == 3
        }
        fn channel_by_name(&self, name: &str) -> Option<ChannelId> {
            (name == "general").then(|| ChannelId::new(5).unwrap())
        }
        fn channel_label(&self, id: ChannelId) -> Option<SharedString> {
            (id.get() == 5).then(|| "#general".into())
        }
        fn timestamp(&self, _: i64, _: TimestampStyle) -> SharedString {
            "Today at 18:00".into()
        }
    }

    fn spans_cover(b: &LaidBlock) -> bool {
        let mut at = 0;
        b.spans.iter().all(|s| {
            let ok = s.range.start == at && b.text.is_char_boundary(s.range.end);
            at = s.range.end;
            ok
        }) && at == b.text.len()
    }

    fn uid(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    fn pinged(users: &[i64], roles: &[i64]) -> Mentions {
        Mentions {
            users: users.iter().map(|&n| uid(n)).collect(),
            roles: roles.iter().map(|&n| RoleId::new(n).unwrap()).collect(),
            ..Mentions::default()
        }
    }

    /// Resolved runs change length (`<@1>` becomes `@Owl`, a timestamp its
    /// text); the spans still cover the block exactly, and clicks map to the
    /// right targets. A name nobody can resolve is plain text.
    /// "(edited)" follows the last plain line, and gets a line of its own
    /// after a quote, a code block or an empty body; spans stay exact.
    #[test]
    fn the_edited_mark_follows_the_last_plain_line() {
        let lay =
            |text: &str| lay_out(&owncord_text::parse(text), &Mentions::default(), &NoResolve);
        let after = with_edited(&lay("- one\n- two"), "(edited)", None, false);
        let last = after.last().unwrap();
        assert_eq!(last.text, "two (edited)", "the last list item");
        assert!(spans_cover(last));
        assert_eq!(last.spans.last().unwrap().chip, Some(Chip::Edited));
        for text in ["> quoted", "```\ncode\n```", ""] {
            let before = lay(text);
            let after = with_edited(&before, "(edited)", None, false);
            assert_eq!(after.len(), before.len() + 1, "{text:?}");
            assert_eq!(after.last().unwrap().text, "(edited)");
            assert_eq!(after.last().unwrap().quote_depth, 0);
        }
    }

    #[test]
    fn resolved_runs_keep_the_spans_exact() {
        let rich =
            owncord_text::parse("hi <@1> and <@99> in #general at <t:0:t> **bold** ||x|| @owl");
        let blocks = lay_out(&rich, &pinged(&[1], &[]), &Members);
        let b = &blocks[0];
        assert!(spans_cover(b), "{b:?}");
        assert!(
            b.text
                .starts_with("hi @Owl and @unknown-user in #general at Today at 18:00 ")
        );
        let none = HashSet::new();
        let actions: Vec<_> = b.spans.iter().filter_map(|s| s.click(&none)).collect();
        assert_eq!(
            actions,
            vec![
                RichAction::User(uid(1)),
                RichAction::Channel(ChannelId::new(5).unwrap()),
                RichAction::Spoiler(0),
                RichAction::User(uid(1)),
            ]
        );
        assert!(
            b.spans
                .iter()
                .any(|s| s.chip == Some(Chip::Mention { me: true }))
        );
    }

    /// A pasted invite reads as what it does; one no server would take stays
    /// the text it is.
    #[test]
    fn an_invite_link_is_a_chip() {
        let shown = |text: &str| {
            let rich = owncord_text::parse(text);
            let b = lay_out(&rich, &Mentions::default(), &Members).remove(0);
            let action = b.spans.iter().find_map(|s| s.action.clone());
            (b.text, action)
        };
        let (text, action) = shown("owncord://invite/ABC123?host=chat.example");
        assert_eq!(text, "Join chat.example");
        let Some(RichAction::Invite(invite)) = action else {
            panic!("{action:?}");
        };
        assert_eq!(invite.code.as_str(), "abc123");
        assert_eq!(shown("owncord://invite/abc123").0, "Join with an invite");
        let odd = format!("owncord://invite/abc123?host={}", "a".repeat(600));
        assert!(matches!(shown(&odd), (text, None) if text == odd));
    }

    /// Only the server's lists ping: a `<@me>`, `<@&role>` or `@name` it did
    /// not list draws without the reader's highlight, and an unlisted role
    /// is plain text.
    #[test]
    fn only_the_mentions_the_server_listed_ping() {
        let rich = owncord_text::parse("<@1> <@&3> @owl");
        let chips = |m: &Mentions| -> Vec<_> {
            lay_out(&rich, m, &Members)[0]
                .spans
                .iter()
                .map(|s| s.chip)
                .collect()
        };
        assert_eq!(
            chips(&Mentions::default()),
            vec![Some(Chip::Mention { me: false }), None, None, None, None]
        );
        assert_eq!(
            chips(&pinged(&[1], &[3])),
            vec![
                Some(Chip::Mention { me: true }),
                None,
                Some(Chip::Role {
                    me: true,
                    color: None
                }),
                None,
                Some(Chip::Mention { me: true }),
            ]
        );
    }

    /// A link inside a spoiler opens once the spoiler is open.
    #[test]
    fn hovering_says_what_the_run_does_not_show() {
        let tips = |text: &str, users: &[i64]| -> Vec<Option<String>> {
            lay_out(&owncord_text::parse(text), &pinged(users, &[]), &Members)
                .iter()
                .flat_map(|b| &b.spans)
                .map(|s| s.title.as_ref().map(ToString::to_string))
                .collect()
        };
        assert_eq!(
            tips("[docs](https://example.com/x)", &[]),
            [Some("https://example.com/x".to_owned())]
        );
        assert_eq!(tips("https://example.com/x", &[]), [None]);
    }

    #[test]
    fn a_link_in_a_spoiler_opens_after_the_reveal() {
        let rich = owncord_text::parse("||[a](https://a.example)||");
        let span = lay_out(&rich, &Mentions::default(), &NoResolve)[0].spans[0].clone();
        assert_eq!(span.click(&HashSet::new()), Some(RichAction::Spoiler(0)));
        assert_eq!(span.click(&HashSet::from([0])), Some(RichAction::Link(0)));
    }

    /// A message link names a channel the reader can see, or stays the text
    /// it was.
    #[test]
    fn a_message_link_needs_a_visible_channel() {
        let rich = owncord_text::parse("owncord://message/5/9 owncord://message/6/9");
        let b = &lay_out(&rich, &Mentions::default(), &Members)[0];
        assert!(spans_cover(b), "{b:?}");
        assert!(b.text.starts_with("#general › Jump "), "{}", b.text);
        assert!(b.text.ends_with("owncord://message/6/9"));
        let none = HashSet::new();
        assert_eq!(b.spans.iter().filter_map(|s| s.click(&none)).count(), 1);
    }

    /// `@everyone` is a mention only when the server honoured it.
    #[test]
    fn everyone_is_a_mention_only_when_honoured() {
        let rich = owncord_text::parse("@everyone look");
        let chip = |m: &Mentions| lay_out(&rich, m, &NoResolve)[0].spans[0].chip;
        assert_eq!(chip(&Mentions::default()), None);
        let honoured = Mentions {
            everyone: true,
            ..Mentions::default()
        };
        assert_eq!(chip(&honoured), Some(Chip::Mention { me: true }));
    }
}
