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
use std::time::Duration;

use gpui::{
    AnyElement, App, ClipboardItem, ElementId, FontStyle, FontWeight, Hsla,
    InteractiveElement as _, InteractiveText, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StatefulInteractiveElement as _, StrikethroughStyle, Styled as _, StyledText,
    Task, TextLayout, TextRun, UnderlineStyle, Window, div, prelude::FluentBuilder as _, px,
    relative,
};
use owncord_client::types::{ChannelId, Mentions, MessageId, RoleId, UserId};
use owncord_text::{
    BlockKind, HeadingLevel, LinkForm, ListMarker, RichText, Run, RunKind, Style, TimestampStyle,
};

use crate::selectable::{Selectable, ends_a_selection};
use crate::span_tips::SpanTips;
use crate::text::{Key, Text, UserText};
use crate::theme::{MONO_FONT, Theme};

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
}

/// What a click on link `ix` of `rich` may do, by the link policy
/// (`owncord_text::link::check_link`). No host is trusted yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkOpen {
    /// Open this URL.
    Open(String),
    /// Ask first, showing `host`; the ask is a later screen, so the click
    /// does nothing until then.
    Confirm {
        /// The URL to open once the user agrees.
        url: String,
        /// The host as it should be shown.
        host: String,
    },
    /// Not a link the policy opens.
    Refused,
}

/// The policy's answer for link `ix` of `rich`.
pub fn link_to_open(rich: &RichText, ix: u32) -> LinkOpen {
    let Some(link) = usize::try_from(ix).ok().and_then(|i| rich.links().get(i)) else {
        return LinkOpen::Refused;
    };
    match owncord_text::link::check_link(&link.target, link.form, |_| false) {
        None => LinkOpen::Refused,
        Some(c) if c.confirm => LinkOpen::Confirm {
            url: c.url.into(),
            host: c.display_host,
        },
        Some(c) => LinkOpen::Open(c.url.into()),
    }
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
    Invite {
        /// The invite code.
        code: SharedString,
        /// The server it names, if any.
        host: Option<SharedString>,
    },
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
    /// What a click does once any spoiler over it is open.
    pub action: Option<RichAction>,
    /// What hovering it says.
    pub tip: Option<SharedString>,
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
                let (shown, chip, action) = resolve_run(rich, run, mentions, r);
                let tip = tip(rich, run, &shown, action.as_ref(), r);
                if shown.is_empty() {
                    continue;
                }
                let start = text.len();
                text.push_str(&shown);
                let action = action.or(run.link.map(RichAction::Link));
                spans.push(Span {
                    range: start..text.len(),
                    style: run.style,
                    chip,
                    link: run.link.is_some() && chip.is_none(),
                    spoiler: run.spoiler,
                    action,
                    tip,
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
        RunKind::InviteLink { code, host } => (
            raw(),
            None,
            Some(RichAction::Invite {
                code: SharedString::from(code.to_string()),
                host: host.as_ref().map(|h| SharedString::from(h.to_string())),
            }),
        ),
        RunKind::Timestamp { unix, style } => {
            (r.timestamp(*unix, *style), Some(Chip::Timestamp), None)
        }
        // Custom emoji resolve against the emoji store with images (phase
        // 2); unresolved, a shortcode shows its text.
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

/// A message body.
#[derive(IntoElement)]
pub struct RichTextView {
    id: ElementId,
    blocks: Rc<[LaidBlock]>,
    revealed: Rc<HashSet<u32>>,
    color: Option<Hsla>,
    order: Option<u64>,
    on_action: Option<OnAction>,
}

impl RichTextView {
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
        }
    }

    /// Ends the body with a muted `label` ("(edited)"): after the last
    /// line when that is plain text outside a quote, else on a line of its
    /// own, as the current client places it.
    pub fn edited(mut self, label: impl Into<SharedString>) -> Self {
        self.blocks = with_edited(&self.blocks, &label.into()).into();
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
}

impl RenderOnce for RichTextView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ctx = Ctx {
            id: self.id.clone(),
            revealed: self.revealed,
            color: self.color,
            order: self.order,
            on_action: self.on_action,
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
}

/// The block orders one body can use; blocks past them share the last.
const BLOCK_ORDERS: u64 = 256;

/// How long a code block's button says "Copied!".
const COPIED_FOR: Duration = Duration::from_secs(2);

impl Ctx {
    /// `child`, which draws `text` of block `ix` with `layout`, with its
    /// tooltips and as a part of what the mouse can select.
    fn finish(
        &self,
        ix: usize,
        text: &str,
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
        let block = u64::try_from(ix).map_or(BLOCK_ORDERS, |ix| ix.min(BLOCK_ORDERS - 1));
        Selectable::new(
            ElementId::NamedChild(
                std::sync::Arc::new(self.id.clone()),
                format!("select-{ix}").into(),
            ),
            order.saturating_mul(BLOCK_ORDERS).saturating_add(block),
            text.to_owned(),
            layout,
            Theme::of(cx).colors.accent.opacity(0.35),
            child,
        )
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
    let base = t.text.lg;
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
        _ => div()
            .child(inline(ctx, b, ix, window, cx))
            .into_any_element(),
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
    // The click whose "Copied!" still shows.
    let copied = window.use_keyed_state(child_id("code-copied"), cx, |_, _| None::<Task<()>>);
    let label = if copied.read(cx).is_some() {
        Key::CodeCopied
    } else {
        Key::CodeCopy
    };
    let code = StyledText::new(b.text.clone());
    let layout = code.layout().clone();
    let code = ctx.finish(ix, &b.text, layout, code, Vec::new(), cx);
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
                .bg(c.bg_tertiary)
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
                    .text_color(c.text_micro)
                    .child(UserText::new(lang.to_uppercase()).0),
            )
        })
        .child(
            div()
                .id(ElementId::NamedChild(
                    std::sync::Arc::new(ctx.id.clone()),
                    format!("code-copy-{ix}").into(),
                ))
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
                .invisible()
                .group_hover(group, |s| s.visible())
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

/// A block's text as styled runs, with its clickable spans.
fn inline(ctx: &Ctx, b: &LaidBlock, ix: usize, window: &mut Window, cx: &mut App) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let style = window.text_style();
    let normal = ctx.color.unwrap_or(c.text_normal);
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
            let (mut color, mut background) = match s.chip {
                Some(Chip::Mention { me: true }) => {
                    font.weight = FontWeight::SEMIBOLD;
                    (c.yellow, Some(c.yellow.opacity(0.28)))
                }
                Some(Chip::Mention { me: false }) => (c.text_link, Some(c.accent.opacity(0.3))),
                Some(Chip::Channel) => (c.text_link, Some(c.accent.opacity(0.26))),
                Some(Chip::MessageLink) => (c.text_link, Some(c.accent.opacity(0.18))),
                Some(Chip::Role { me, color }) => {
                    let role = color.unwrap_or(if me { c.yellow } else { c.text_link });
                    let bg = if me {
                        c.yellow.opacity(0.28)
                    } else {
                        color.unwrap_or(c.accent).opacity(0.25)
                    };
                    (mix(role, c.text_normal, 0.65), Some(bg))
                }
                Some(Chip::Timestamp) => (normal, Some(c.modifier_hover)),
                Some(Chip::Edited) => (c.text_muted, None),
                None if s.link => (c.text_link, None),
                None if s.style.contains(Style::CODE) => (normal, Some(c.bg_tertiary)),
                None => (normal, None),
            };
            if let Some(id) = s.spoiler {
                if ctx.revealed.contains(&id) {
                    background = Some(c.text_normal.opacity(0.1));
                } else {
                    color = gpui::transparent_black();
                    background = Some(c.bg_tertiary);
                }
            }
            TextRun {
                len: s.range.len(),
                font,
                color,
                background_color: background,
                underline: s.style.contains(Style::UNDERLINE).then(|| UnderlineStyle {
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
    let tips: Vec<(Range<usize>, SharedString)> = b
        .spans
        .iter()
        // A covered spoiler keeps what it hides.
        .filter(|s| s.spoiler.is_none_or(|id| ctx.revealed.contains(&id)))
        .filter_map(|s| Some((s.range.clone(), s.tip.clone()?)))
        .collect();
    let clickable: Vec<(Range<usize>, RichAction)> = b
        .spans
        .iter()
        .filter_map(|s| s.click(&ctx.revealed).map(|a| (s.range.clone(), a)))
        .collect();
    let Some(on_action) = ctx.on_action.clone().filter(|_| !clickable.is_empty()) else {
        return ctx.finish(ix, &b.text, layout, text, tips, cx);
    };
    let (ranges, actions): (Vec<_>, Vec<_>) = clickable.into_iter().unzip();
    let selectable = ctx.order.is_some();
    let text = InteractiveText::new(
        ElementId::NamedChild(
            std::sync::Arc::new(ctx.id.clone()),
            format!("text-{ix}").into(),
        ),
        text,
    )
    .on_click(ranges, move |i, window, cx| {
        if selectable && ends_a_selection(window, cx) {
            return;
        }
        if let Some(a) = actions.get(i) {
            on_action(a.clone(), window, cx);
        }
    });
    ctx.finish(ix, &b.text, layout, text, tips, cx)
}

/// `blocks` with `label` appended as an [`Chip::Edited`] span.
pub fn with_edited(blocks: &[LaidBlock], label: &str) -> Vec<LaidBlock> {
    let mut out = blocks.to_vec();
    let span = |range: Range<usize>| Span {
        range,
        style: Style::NONE,
        chip: Some(Chip::Edited),
        link: false,
        spoiler: None,
        action: None,
        tip: None,
    };
    let inline = out.last_mut().filter(|b| {
        b.quote_depth == 0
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

    struct Members;

    impl Resolve for Members {
        fn user(&self, id: UserId) -> Option<SharedString> {
            (id.get() == 1).then(|| "Owl".into())
        }
        fn user_by_name(&self, name: &str, among: &[UserId]) -> Option<(UserId, SharedString)> {
            let one = UserId::new(1).unwrap_or_else(|| unreachable!());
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
            (name == "general").then(|| ChannelId::new(5).unwrap_or_else(|| unreachable!()))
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
        UserId::new(n).unwrap_or_else(|| unreachable!())
    }

    fn pinged(users: &[i64], roles: &[i64]) -> Mentions {
        Mentions {
            users: users.iter().map(|&n| uid(n)).collect(),
            roles: roles
                .iter()
                .map(|&n| RoleId::new(n).unwrap_or_else(|| unreachable!()))
                .collect(),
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
        let after = with_edited(&lay("- one\n- two"), "(edited)");
        let last = after.last().unwrap();
        assert_eq!(last.text, "two (edited)", "the last list item");
        assert!(spans_cover(last));
        assert_eq!(last.spans.last().unwrap().chip, Some(Chip::Edited));
        for text in ["> quoted", "```\ncode\n```", ""] {
            let before = lay(text);
            let after = with_edited(&before, "(edited)");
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
                RichAction::Channel(ChannelId::new(5).unwrap_or_else(|| unreachable!())),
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
                .map(|s| s.tip.as_ref().map(ToString::to_string))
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
