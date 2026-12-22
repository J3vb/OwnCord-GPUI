//! The main pane: channel header, the message list (`MessageList`) and the
//! composer. Pictures are drawn by `pictures`; file cards and the hover
//! toolbar arrive with their lanes.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, ElementId, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window,
    div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{
    Byline, ChannelId, ChannelKind, MessageKey, MessageRow, ReplySnippet, RowState, SessionId,
    UserId,
};
use owncord_ui::components::{
    AuthorTag, Chip, Delivery, MessageRowView, ReactionChips, ReplyLine, ReplyQuote, first_line,
};
use owncord_ui::{
    Key, LinkOpen, RenderRow, RichAction, RichText, RichTextView, Text, Theme, UserText,
    link_to_open,
};
use owncord_viewmodel::{
    Date, DayLabel, MemberList, MessageWindow, TimeLabel, ViewModels, WindowRow, clock, day_label,
    full_date_time, now_unix, time_label,
};

use super::reactors::{ChipTarget, WhoReacted};
use super::rich::{ChatResolve, NameIndex, RelativeClock};
use super::shell::ServerShell;

/// How far the text of a message that was not sent fades (UI-50).
const FAILED_OPACITY: f32 = 0.55;

/// The size of a message of nothing but emoji (the current client's
/// `.msg-text-jumbo`).
const LARGE_EMOJI: gpui::Pixels = px(48.);

fn delivery(state: &RowState) -> Delivery {
    match state {
        RowState::Delivered => Delivery::Delivered,
        RowState::Pending => Delivery::Pending,
        RowState::Failed(_) => Delivery::Failed,
    }
}

pub(crate) fn time_text(label: TimeLabel) -> SharedString {
    match label {
        TimeLabel::Today(time) => Text::new(Key::DateToday).arg("time", time).resolve(),
        TimeLabel::Yesterday(time) => Text::new(Key::DateYesterday).arg("time", time).resolve(),
        TimeLabel::Other(s) => s.into(),
    }
}

/// Spoilers the reader opened, per message; one open window's worth.
pub(crate) type Revealed = Rc<RefCell<HashMap<MessageKey, Rc<HashSet<u32>>>>>;

/// The names rows resolve; the shell swaps in a new index when they change.
pub(crate) type Names = Rc<RefCell<Rc<NameIndex>>>;

/// What the main pane's rows need besides the row: `today` names "Today"
/// and "Yesterday", `models` resolve mentions, `shell` acts on clicks.
pub(crate) struct RowContext {
    pub(crate) today: Rc<Cell<Date>>,
    /// The window the rows belong to (a reply's original is looked up here).
    pub(crate) window: Entity<MessageWindow>,
    pub(crate) models: Entity<ViewModels>,
    pub(crate) shell: WeakEntity<ServerShell>,
    pub(crate) revealed: Revealed,
    pub(crate) names: Names,
    /// The message the NEW line sits above.
    pub(crate) line: super::conversation::NewLine,
    pub(crate) clock: RelativeClock,
    pub(crate) session: SessionId,
}

/// Draws the main pane's rows.
pub(crate) fn row_renderer(ctx: RowContext) -> RenderRow {
    let ctx = Rc::new(ctx);
    Rc::new(move |r, ix, window, cx| row(r, ix, &ctx, window, cx))
}

fn day_text(label: DayLabel) -> SharedString {
    match label {
        DayLabel::Today => Text::new(Key::DayToday).resolve(),
        DayLabel::Yesterday => Text::new(Key::DayYesterday).resolve(),
        DayLabel::Other(s) => s.into(),
    }
}

fn live_quote(author: &str, text: &str) -> ReplyQuote {
    let line = first_line(text);
    ReplyQuote::Live {
        author: UserText::new(author.to_string()),
        text: (!line.trim().is_empty()).then(|| UserText::new(line.to_string())),
    }
}

/// The quote above a reply: the original's author and first line, or
/// "deleted" when it is gone or not loaded. A reply that came without the
/// server's snippet (a local echo, a replayed frame) quotes the original
/// from the open window when it is loaded there.
fn reply_quote(row: &MessageRow, window: &MessageWindow) -> Option<ReplyQuote> {
    let reply = row.reply.as_ref()?;
    Some(match &reply.snippet {
        Some(ReplySnippet::Live {
            author_name, text, ..
        }) => live_quote(author_name, text),
        Some(ReplySnippet::Deleted) => ReplyQuote::Deleted,
        None => window.row_by_id(reply.id).map_or(ReplyQuote::Deleted, |p| {
            live_quote(&p.row.author_name, &p.row.content)
        }),
    })
}

/// The reaction chips under `row`; a click toggles the viewer's reaction,
/// and the + chip (when the viewer may react) opens the picker.
fn reactions(row: &MessageRow, ix: usize, react: bool, ctx: &Rc<RowContext>) -> Option<AnyElement> {
    if row.reactions.is_empty() {
        return None;
    }
    let chips: Vec<Chip> = row
        .reactions
        .iter()
        .map(|r| Chip {
            emoji: r.emoji.to_string().into(),
            count: r.count,
            mine: r.me,
        })
        .collect();
    let view = ReactionChips::new(
        ElementId::NamedInteger("reactions".into(), ix as u64),
        chips,
    );
    let view = match row.server_id() {
        Some(message) if row.state == RowState::Delivered => {
            let (ctx, list, channel) = (Rc::clone(ctx), Arc::clone(&row.reactions), row.channel);
            let (add, tip, tip_list) = (Rc::clone(&ctx), Rc::clone(&ctx), Arc::clone(&list));
            let view = view.tooltip(Rc::new(move |chip, _, cx| {
                let names = Rc::clone(&tip.names.borrow());
                let target = tip_list.get(chip).map(|r| ChipTarget {
                    session: tip.session,
                    channel,
                    message,
                    emoji: Arc::clone(&r.emoji),
                    count: r.count,
                    mine: r.me,
                });
                match target {
                    Some(target) => WhoReacted::build(&tip.shell, names, target, cx),
                    None => WhoReacted::blank(cx),
                }
            }));
            let view = view.on_click(Rc::new(move |chip, _, cx| {
                if let Some(r) = list.get(chip) {
                    let (emoji, mine) = (r.emoji.to_string(), r.me);
                    drop(ctx.shell.update(cx, |shell, cx| {
                        shell.toggle_reaction(channel, message, emoji, mine, cx);
                    }));
                }
            }));
            if react {
                view.on_add(Rc::new(move |window, cx| {
                    drop(add.shell.update(cx, |shell, cx| {
                        shell.open_reaction_picker(channel, message, window, cx);
                    }));
                }))
            } else {
                view
            }
        }
        _ => view,
    };
    Some(view.into_any_element())
}

/// The line of a row the server wrote from its kind (D-133), `None` for a
/// message. People are named from the DM's own members, then the server's.
pub(crate) fn kind_line(
    row: &MessageRow,
    models: &Entity<ViewModels>,
    session: SessionId,
    cx: &App,
) -> Option<super::kind_row::KindLine> {
    row.kind?;
    let m = models.read(cx);
    let me = m.servers.read(cx).user(session);
    let name_of = |user: UserId| -> Option<SharedString> {
        let peer = m
            .direct
            .read(cx)
            .entry(session, row.channel)
            .and_then(|e| e.row.peers.iter().find(|p| p.id == user).cloned());
        if let Some(p) = peer {
            let name = if p.display_name.is_empty() {
                &p.username
            } else {
                &p.display_name
            };
            return Some(SharedString::from(name.to_string()));
        }
        let members = m.members.read(cx);
        (members.session() == Some(session))
            .then(|| members.members().iter().find(|x| x.user == user))
            .flatten()
            .map(|x| SharedString::from(x.name.to_string()))
    };
    let who = super::kind_row::Who {
        me,
        author: &row.author_name,
        name_of: &name_of,
    };
    use super::kind_row::{call_line, fallback_line, group_line, pin_line, welcome_line};
    Some(
        group_line(row, &who)
            .or_else(|| pin_line(row, &who))
            .or_else(|| call_line(row, &who))
            .or_else(|| welcome_line(row, &who))
            .unwrap_or_else(|| fallback_line(row)),
    )
}

/// The button of the kind row `row`, `None` where the viewer cannot use it.
fn kind_button(
    offer: super::kind_row::Offer,
    row: &MessageRow,
    ix: usize,
    ctx: &RowContext,
    cx: &App,
) -> Option<AnyElement> {
    use super::kind_row::{Offer, offer_button};
    let channel = row.channel;
    let shell = ctx.shell.clone();
    let m = ctx.models.read(cx);
    match offer {
        // Not while the viewer is in this call.
        Offer::Join => m
            .voice
            .read(cx)
            .joins_on_click(ctx.session, channel, true)
            .then(|| {
                let join = Rc::new(move |_: &mut Window, cx: &mut App| {
                    shell
                        .update(cx, |s, cx| s.click_voice_channel(channel, cx))
                        .ok();
                });
                let label = Text::new(Key::CallRowJoin);
                offer_button(ix, "call-join", offer, label, Some(join), cx)
            }),
        Offer::Wave => {
            let message = row.server_id()?;
            let may_send = m.tree.read(cx).channel(channel)?.can_send == Some(true);
            if !may_send {
                return None;
            }
            let waved = ctx.shell.upgrade()?.read(cx).has_waved(message);
            let wave = (!waved).then(|| -> super::kind_row::OnClick {
                Rc::new(move |window, cx| {
                    shell
                        .update(cx, |s, cx| s.wave(channel, message, window, cx))
                        .ok();
                })
            });
            let label = Text::new(if waved { Key::Waved } else { Key::Wave });
            Some(offer_button(ix, "welcome-wave", offer, label, wave, cx))
        }
    }
}

fn row(
    r: &WindowRow,
    ix: usize,
    ctx: &Rc<RowContext>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let today = ctx.today.get();
    let new_line = ctx.line.get().is_some() && ctx.line.get() == r.row.server_id();
    // Under the NEW line a message names its author again.
    let starts_group = r.starts_group || new_line;
    let time = match (starts_group, r.local_time) {
        (true, Some(local)) => time_text(time_label(local, today)),
        (false, Some(local)) => clock(local).into(),
        (_, None) => SharedString::default(),
    };
    let day = r
        .local_time
        .filter(|_| r.starts_day)
        .map(|local| day_text(day_label(local.date(), today)));
    if let Some(line) = kind_line(&r.row, &ctx.models, ctx.session, cx) {
        // The pins panel is the main channel's; a DM popup's row has no link.
        let main = ctx.models.read(cx).navigator.read(cx).main_channel() == Some(r.row.channel);
        let shell = ctx.shell.clone();
        let open_pins = main.then(|| -> super::kind_row::OpenPins {
            Rc::new(move |_, cx| {
                shell.update(cx, |s, cx| s.open_pins(cx)).ok();
            })
        });
        let button = line
            .offer
            .and_then(|offer| kind_button(offer, &r.row, ix, ctx, cx));
        return super::kind_row::kind_row(ix, line, time, (day, new_line), open_pins, button, cx);
    }
    let key = r.row.key;
    let revealed = ctx.revealed.borrow().get(&key).cloned().unwrap_or_default();
    let color = delivery(&r.row.state).body_color(&Theme::of(cx).colors);
    let body = {
        let index = Rc::clone(&ctx.names.borrow());
        let resolve = ChatResolve::new(&index, ctx.models.read(cx).tz(), now_unix());
        let view = RichTextView::new("message-body", &r.row.rich, &r.row.mentions, &resolve);
        if let Some(wait) = resolve.soonest.get() {
            ctx.clock.redraw_in(wait, window.current_view(), cx);
        }
        if r.row.edited_at.is_some() && !r.only_emoji {
            view.edited(Text::new(Key::MessageEdited).resolve())
        } else {
            view
        }
    };
    let on_ctx = Rc::clone(ctx);
    let rich = Arc::clone(&r.row.rich);
    let body = body
        .revealed(revealed)
        .text_color(color)
        .selectable(place_in_text(key, ix))
        .on_action(move |action, window, cx| on_action(&on_ctx, key, &rich, action, window, cx));
    let flash = r
        .row
        .server_id()
        .is_some_and(|id| ctx.window.read(cx).highlight() == Some(id));
    let yellow = Theme::of(cx).colors.yellow;
    let gates = ctx
        .shell
        .upgrade()
        .map(|s| s.read(cx).affordances_for(&r.row, cx))
        .unwrap_or_default();
    let toolbar = {
        let (row, ctx) = (Arc::clone(&r.row), Rc::clone(ctx));
        move |cx: &mut App| {
            let recent = &ctx.models.read(cx).recent_emoji;
            let quick = recent
                .read(cx)
                .quick(super::message_actions::QUICK_REACTIONS);
            super::message_actions::hover_bar(&row, ix, gates, &ctx.shell, &quick)
        }
    };
    let menu = {
        let (row, shell) = (Arc::clone(&r.row), ctx.shell.clone());
        move |_: &App| super::message_actions::menu_items(&row, gates, &shell)
    };
    let opener = || {
        super::viewer::Opener::new(
            ctx.shell.clone(),
            ctx.models.clone(),
            ctx.window.clone(),
            ctx.session,
            key,
        )
    };
    let pictures =
        super::pictures::blocks(ctx.session, ix, &r.row.attachments, &opener, window, cx);
    let files = super::files::cards(ctx.session, ix, &r.row.attachments, cx);
    let link_cards = ctx.models.read(cx).link_cards(ctx.session);
    let (models, session) = (&ctx.models, ctx.session);
    let server = |cx: &App| {
        (models.read(cx).servers.read(cx))
            .entry(session)
            .map(|e| Arc::clone(&e.key))
    };
    let links = super::links::embeds(
        ctx.session,
        server,
        ix,
        &r.row,
        link_cards,
        &ctx.shell,
        &opener,
        window,
        cx,
    );
    let editing = ctx
        .shell
        .upgrade()
        .and_then(|s| super::message_actions::edit_view(s.read(cx), &r.row, &ctx.shell, cx));
    let body = match editing {
        Some(field) => field,
        None if r.only_emoji => div()
            .debug_selector(|| "large-emoji".into())
            .text_size(LARGE_EMOJI)
            .line_height(gpui::relative(1.15))
            .child(body)
            .when(r.row.edited_at.is_some(), |d| {
                let t = Theme::of(cx);
                d.child(
                    div()
                        .text_size(t.text.xxs)
                        .text_color(t.colors.text_muted)
                        .child(Text::new(Key::MessageEdited).resolve()),
                )
            })
            .into_any_element(),
        None => body.into_any_element(),
    };
    let failed = super::failed_send::failed_line(&r.row, ix, ctx.session, &ctx.shell, cx);
    let body = div()
        .debug_selector(move || format!("message-body-{ix}"))
        .flex()
        .flex_col()
        .when(failed.is_some(), |d| d.opacity(FAILED_OPACITY))
        .child(body)
        .when_some(pictures, ParentElement::child)
        .when_some(files, ParentElement::child)
        .when_some(links, ParentElement::child)
        .when_some(
            super::thread_panel::thread_chip(&r.row, ix, ctx.session, &ctx.models, cx),
            ParentElement::child,
        );
    let (author, username) = author_names(&r.row, &ctx.names.borrow());
    // No per-row spacing that depends on the row's place: the list caches
    // each row's height, so the list itself carries the bottom padding. The
    // jump flash draws over the row and never changes its size.
    let el = div()
        .id(row_element(key))
        .debug_selector(move || format!("message-row-{ix}"))
        .when(flash, |d| {
            d.relative().bg(yellow.opacity(0.12)).child(
                div()
                    .debug_selector(|| "jump-flash".into())
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.))
                    .bg(yellow),
            )
        })
        .child(
            MessageRowView::new(UserText::new(author), body, time, starts_group)
                .day(day)
                .new_line(new_line)
                .when_some(username, |v, name| {
                    v.author_tip("author-name", UserText::new(format!("@{name}")))
                })
                .tag(AuthorTag::of(&r.row.byline, ("author-tag", ix)))
                .highlight(ctx.names.borrow().mentions_viewer(&r.row.mentions))
                .reply(
                    reply_quote(&r.row, ctx.window.read(cx))
                        .map(|q| ReplyLine::new(q).into_any_element()),
                )
                .toolbar(
                    ElementId::NamedInteger("message-actions".into(), ix as u64),
                    toolbar,
                )
                .footer(failed.or_else(|| reactions(&r.row, ix, gates.react, ctx)))
                .when_some(r.local_time, |v, local| {
                    v.time_detail(
                        ElementId::NamedInteger("message-time".into(), ix as u64),
                        full_date_time(local).into(),
                    )
                }),
        );
    owncord_ui::kit::context_menu(el, menu).into_any_element()
}

/// The author's name and username. A member's name is the one they have
/// now; who is no member any more keeps the one the message came with.
fn author_names(row: &MessageRow, names: &NameIndex) -> (String, Option<SharedString>) {
    let member = (row.byline == Byline::Member).then_some(row.author);
    (
        member
            .and_then(|id| names.member_name(id))
            .map_or_else(|| row.author_name.to_string(), |n| n.to_string()),
        member.and_then(|id| names.username(id)),
    )
}

/// The element of a row. By message and not by place: what its elements
/// keep between frames (a text's selection) stays with the message when
/// rows come and go around it.
fn row_element(key: MessageKey) -> ElementId {
    match key {
        MessageKey::Server(id) => {
            ElementId::NamedInteger("message-row".into(), id.get().unsigned_abs())
        }
        MessageKey::Local(id) => ElementId::Name(format!("message-row-{id}").into()),
    }
}

/// A row's place among the texts a selection covers: messages by id, then
/// the echoes that have none yet by row.
fn place_in_text(key: MessageKey, ix: usize) -> u64 {
    const ECHOES: u64 = 1 << 54;
    match key {
        MessageKey::Server(id) => id.get().unsigned_abs().min(ECHOES),
        MessageKey::Local(_) => ECHOES + ix as u64 + 1,
    }
}

fn on_action(
    ctx: &RowContext,
    key: MessageKey,
    rich: &RichText,
    action: RichAction,
    window: &mut Window,
    cx: &mut App,
) {
    match action {
        RichAction::Spoiler(id) => {
            let mut map = ctx.revealed.borrow_mut();
            let set = map.entry(key).or_default();
            if !set.contains(&id) {
                Rc::make_mut(set).insert(id);
                window.refresh();
            }
        }
        RichAction::Link(ix) => match link_to_open(rich, ix) {
            LinkOpen::Open(url) => cx.open_url(&url),
            // The ask before leaving for an untrusted host is a later
            // screen; until then such a link stays shut.
            LinkOpen::Confirm { .. } | LinkOpen::Refused => {}
        },
        RichAction::Channel(channel) | RichAction::Message { channel, .. } => {
            // The jump to the message itself comes with history jumps.
            drop(
                ctx.shell
                    .update(cx, |shell, cx| shell.select_channel(channel, cx)),
            );
        }
        // Profiles and invites are screens of later lanes.
        RichAction::User(_) | RichAction::Invite { .. } => {}
    }
}

/// The typing line for `users`, names from `members`; `None` when nobody
/// types. Wording as the current client's `typing.*` strings.
pub(crate) fn typing_text(users: &[UserId], members: &MemberList) -> Option<SharedString> {
    let name = |u: &UserId| -> SharedString {
        members.members().iter().find(|m| m.user == *u).map_or_else(
            || Text::new(Key::TypingSomeone).resolve(),
            |m| m.name.to_string().into(),
        )
    };
    let text = match users {
        [] => return None,
        [a] => Text::new(Key::TypingOne).arg("name", name(a)),
        [a, b] => Text::new(Key::TypingTwo)
            .arg("first", name(a))
            .arg("second", name(b)),
        [a, b, c] => Text::new(Key::TypingThree)
            .arg("first", name(a))
            .arg("second", name(b))
            .arg("third", name(c)),
        _ => Text::new(Key::TypingMany),
    };
    Some(text.resolve())
}

/// Which conversation a typing line follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypingPane {
    /// The main pane's channel.
    Main,
    /// The DM popup's conversation.
    Dm,
}

/// One step of the typing dots, and the steps of a round (1.4 s, as in the
/// current client).
const DOT_STEP: std::time::Duration = std::time::Duration::from_millis(100);
const DOT_STEPS: usize = 14;

/// How far up dot `dot` of three is at `step`: up and down again over the
/// first 60 % of a round, each dot 0.2 s after the one before it.
fn dot_lift(step: usize, dot: usize) -> f32 {
    const LIFTS: [f32; 8] = [0., 0.25, 0.5, 0.75, 1., 0.75, 0.5, 0.25];
    let at = (step + DOT_STEPS - 2 * dot) % DOT_STEPS;
    LIFTS.get(at).copied().unwrap_or(0.)
}

/// The line above the composer naming who types in the open channel. Its
/// own view, so a typing change redraws only this line.
pub struct TypingLine {
    models: Entity<ViewModels>,
    pane: TypingPane,
    /// Which step of [`DOT_STEPS`] the dots are at.
    step: usize,
    /// Moves the dots, while someone types and the window is in use.
    moving: Option<gpui::Task<()>>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl TypingLine {
    /// The line over `models`, following `pane`'s conversation.
    pub fn new(models: Entity<ViewModels>, pane: TypingPane, cx: &mut Context<Self>) -> Self {
        let m = models.read(cx);
        let (activity, members, navigator, tree) = (
            m.activity.clone(),
            m.members.clone(),
            m.navigator.clone(),
            m.tree.clone(),
        );
        let subs = vec![
            cx.observe(&activity, |_, _, cx| cx.notify()),
            cx.observe(&members, |_, _, cx| cx.notify()),
            cx.observe(&navigator, |_, _, cx| cx.notify()),
            cx.observe(&tree, |_, _, cx| cx.notify()),
        ];
        Self {
            models,
            pane,
            step: 0,
            moving: None,
            _subscriptions: subs,
        }
    }

    /// The dots move in ten steps a second and not with every frame: each
    /// step draws the window again.
    fn keep_moving(&mut self, on: bool, cx: &mut Context<Self>) {
        if !on {
            self.moving = None;
        } else if self.moving.is_none() {
            self.moving = Some(cx.spawn(async |this, cx| {
                loop {
                    cx.background_executor().timer(DOT_STEP).await;
                    let next = this.update(cx, |line, cx| {
                        line.step = (line.step + 1) % DOT_STEPS;
                        cx.notify();
                    });
                    if next.is_err() {
                        return;
                    }
                }
            }));
        }
    }

    /// Three dots that rise and light up one after the other.
    fn dots(&self, still: bool, color: gpui::Hsla) -> impl IntoElement + use<> {
        let step = self.step;
        div()
            .debug_selector(|| "typing-dots".into())
            .flex()
            .flex_none()
            .gap(px(3.))
            .children((0..3).map(move |dot| {
                let up = if still { 0. } else { dot_lift(step, dot) };
                div()
                    .relative()
                    .top(px(-3. * up))
                    .size(px(4.))
                    .rounded_full()
                    .bg(color.opacity(if still { 1. } else { 0.3 + 0.7 * up }))
            }))
    }

    /// The text drawn now, `None` when nobody types.
    pub fn text(&self, cx: &App) -> Option<SharedString> {
        let m = self.models.read(cx);
        let nav = m.navigator.read(cx);
        let channel = match self.pane {
            TypingPane::Main => nav.main_channel(),
            TypingPane::Dm => nav.open_dm(),
        };
        let (session, channel) = (nav.session()?, channel?);
        // The members are those of the tree's session; another session's
        // typists would get the wrong names.
        if m.tree.read(cx).session() != Some(session) {
            return None;
        }
        typing_text(
            m.activity.read(cx).typing(session, channel),
            m.members.read(cx),
        )
    }
}

impl gpui::Render for TypingLine {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let text = self.text(cx);
        let still = cx.reduce_motion() || !window.is_window_active();
        self.keep_moving(text.is_some() && !still, cx);
        let dots = self.dots(still, t.colors.text_muted);
        div()
            .debug_selector(|| "typing-line".into())
            .flex_none()
            .h(px(20.))
            .px(t.space.s4)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .text_size(t.text.sm)
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.colors.text_muted)
            .when_some(text, |d, text| {
                d.child(dots).child(div().min_w_0().truncate().child(text))
            })
    }
}

/// What an empty channel shows (UI-07): the channel icon in a circle,
/// "Welcome to #name" and the start line.
pub(crate) fn start_view(
    models: Entity<ViewModels>,
    channel: ChannelId,
) -> impl Fn(&mut Window, &mut App) -> AnyElement + 'static {
    move |_, cx| {
        let t = *Theme::of(cx);
        let c = t.colors;
        let m = models.read(cx);
        let dm = m
            .navigator
            .read(cx)
            .session()
            .and_then(|session| super::dm_data::dm_title(m, session, channel, cx));
        let is_dm = dm.is_some();
        let name = dm.map_or_else(
            || {
                m.tree
                    .read(cx)
                    .channel(channel)
                    .map(|ch| ch.name.to_string())
                    .unwrap_or_default()
            },
            |title| title.to_string(),
        );
        div()
            .debug_selector(|| "channel-start".into())
            .px(t.space.s4)
            .flex()
            .flex_col()
            .gap(t.space.s2)
            .child(
                div()
                    .size(px(64.))
                    .rounded_full()
                    .bg(c.bg_active)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(t.text.display)
                    .text_color(c.header_primary)
                    .child(if is_dm { "@" } else { "#" }),
            )
            .child(
                div()
                    .mt(t.space.s2)
                    .font_weight(FontWeight::BOLD)
                    .text_size(t.text.xxl)
                    .text_color(c.header_primary)
                    .child(if is_dm {
                        SharedString::from(name.clone())
                    } else {
                        Text::new(Key::ChannelWelcome)
                            .arg("channel", name.clone())
                            .resolve()
                    }),
            )
            .child(
                div()
                    .text_size(t.text.md)
                    .text_color(c.text_muted)
                    .child(if is_dm {
                        Text::new(Key::DmStart).arg("name", name).resolve()
                    } else {
                        Text::new(Key::ChannelWelcomeHint).resolve()
                    }),
            )
            .into_any_element()
    }
}

/// The main pane card.
pub fn main_pane(
    shell: &ServerShell,
    _window: &mut Window,
    cx: &mut Context<ServerShell>,
) -> impl IntoElement + use<> {
    let t = *Theme::of(cx);
    let c = t.colors;
    let channel = shell
        .open_channel()
        .and_then(|id| shell.models.read(cx).tree.read(cx).channel(id).cloned());
    // A DM moved to the main pane is no channel of the tree: it shows the
    // conversation's title with an "@".
    let dm = shell.open_dm_title(cx);
    let kind = match &dm {
        Some(_) => None,
        None => Some(channel.as_ref().map_or(ChannelKind::Text, |ch| ch.kind)),
    };
    let (name, topic): (SharedString, Option<SharedString>) = match (&dm, channel) {
        (Some(title), _) => (title.clone(), None),
        (None, Some(ch)) => (
            ch.name.to_string().into(),
            ch.topic
                .as_ref()
                .filter(|t| !t.is_empty())
                .map(|t| t.to_string().into()),
        ),
        (None, None) => (SharedString::default(), None),
    };
    // Offline, what is shown stays readable but dimmed (UI-07).
    let offline = super::offline::is_offline(&shell.models, cx);
    let messages = div()
        .flex_1()
        .min_h_0()
        .when(offline, |d| d.opacity(0.6))
        .when_some(shell.open.as_ref(), |d, open| d.child(open.pane.clone()));
    div()
        .debug_selector(|| "main-pane".into())
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(t.radius.lg)
        .bg(c.bg_primary)
        .border_1()
        .border_color(c.border)
        .overflow_hidden()
        .child(shell.offline.clone())
        .child(
            div()
                .h(t.layout.header_height)
                .flex_none()
                .px(t.space.s4)
                .flex()
                .items_center()
                .gap(t.space.s2)
                .border_b_1()
                .border_color(c.border)
                .child(
                    div()
                        .flex_none()
                        .text_color(c.channel_icon)
                        .text_size(t.text.xl)
                        .map(|d| match kind {
                            // Voice, announcement and forum channels have
                            // their own.
                            Some(kind) if kind != ChannelKind::Text => d.child(
                                owncord_ui::kit::icon(super::autocomplete::kind_label(kind).0)
                                    .size(px(20.)),
                            ),
                            Some(_) => d.child("#"),
                            None => d.child("@"),
                        }),
                )
                .child(
                    div()
                        .debug_selector(|| "main-title".into())
                        .font_weight(FontWeight::BOLD)
                        .text_size(t.text.lg)
                        .text_color(c.header_primary)
                        .child(name),
                )
                .when_some(topic, |d, topic| {
                    d.child(div().w(px(1.)).h(px(24.)).mx(t.space.s2).bg(c.border))
                        .child(
                            div()
                                .id("channel-topic")
                                .debug_selector(|| "channel-topic".into())
                                .truncate()
                                .text_size(t.text.md)
                                .text_color(c.text_muted)
                                .tooltip(owncord_ui::kit::tooltip(topic.clone()))
                                .child(topic),
                        )
                }),
        )
        .child(messages)
        .child(shell.typing.clone())
        .child(
            div()
                .debug_selector(|| "composer".into())
                .relative()
                .flex_none()
                .px(t.space.s4)
                .pb(t.space.s4)
                .children(super::message_actions::reply_bar(shell, cx))
                .children(shell.posting.line(&shell.composer, cx))
                .children(shell.ring.read(cx).bar(&shell.ring, cx))
                .child(
                    shell
                        .composer
                        .render_with("composer".into(), shell.ring.clone().into_any_element()),
                )
                .children(super::autocomplete::autocomplete_list(shell, cx)),
        )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use owncord_client::types::{
        Delta, DeltaKind, MemberRow, PresenceRow, Rev, SessionId, UserId, UserStatus,
    };
    use owncord_viewmodel::MemberList;

    use super::typing_text;

    fn u(n: i64) -> UserId {
        UserId::new(n).unwrap()
    }

    fn list(names: &[&str]) -> MemberList {
        let members: Vec<_> = names
            .iter()
            .zip(1..)
            .map(|(name, n)| {
                (
                    Arc::new(MemberRow::new(u(n), name)),
                    Arc::new(PresenceRow::new(UserStatus::Online)),
                )
            })
            .collect();
        let mut l = MemberList::new();
        l.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev(1),
            kind: DeltaKind::MembersSnapshot {
                members: members.into(),
            },
        });
        l
    }

    /// A rename shows on what the member sent before; a webhook and someone
    /// who left keep the name they posted under.
    #[test]
    fn a_row_shows_the_name_its_author_has_now() {
        let names = super::NameIndex::for_tests(None, &[(1, "New name")]);
        let row = |author: i64, byline| {
            let mut row = owncord_viewmodel::fixtures::messages(1, 1)[0]
                .as_ref()
                .clone();
            row.author = UserId::new(author).unwrap();
            row.author_name = Arc::from("Old name");
            row.byline = byline;
            super::author_names(&row, &names).0
        };
        use owncord_client::types::Byline;
        assert_eq!(row(1, Byline::Member), "New name");
        assert_eq!(row(2, Byline::Member), "Old name");
        assert_eq!(row(1, Byline::Webhook { avatar_id: None }), "Old name");
    }

    #[test]
    fn the_typing_dots_rise_one_after_the_other() {
        let top = |dot| {
            (0..super::DOT_STEPS)
                .max_by(|a, b| super::dot_lift(*a, dot).total_cmp(&super::dot_lift(*b, dot)))
        };
        assert_eq!([top(0), top(1), top(2)], [Some(4), Some(6), Some(8)]);
        assert!(super::dot_lift(10, 0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_reply_without_a_snippet_quotes_its_loaded_original() {
        use owncord_client::types::{ReplyRef, WindowKey};
        use owncord_ui::components::ReplyQuote;
        use owncord_viewmodel::{MessageWindow, TimeZone, fixtures};

        let rows = fixtures::messages(fixtures::GENERAL, 3);
        let key = WindowKey(owncord_client::types::ChannelId::new(fixtures::GENERAL).unwrap());
        let mut w = MessageWindow::new(key, TimeZone::UTC);
        w.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev(1),
            kind: DeltaKind::MessagesAppended {
                window: key,
                rows: rows[..2].to_vec(),
            },
        });
        let mut reply = (*rows[2]).clone();
        let quote = |reply: &owncord_client::types::MessageRow| match super::reply_quote(reply, &w)
        {
            Some(ReplyQuote::Live { author, .. }) => Some(author.0.to_string()),
            Some(ReplyQuote::Deleted) => Some("deleted".into()),
            None => None,
        };
        assert_eq!(quote(&reply), None, "not a reply");
        reply.reply = Some(Arc::new(ReplyRef {
            id: rows[0].server_id().unwrap(),
            snippet: None,
        }));
        assert_eq!(quote(&reply).as_deref(), Some(&*rows[0].author_name));
        // An original that is not loaded reads as deleted.
        reply.reply = Some(Arc::new(ReplyRef {
            id: owncord_client::types::MessageId::new(999_999).unwrap(),
            snippet: None,
        }));
        assert_eq!(quote(&reply).as_deref(), Some("deleted"));
    }

    #[test]
    fn the_typing_line_names_up_to_three_people() {
        let l = list(&["ada", "bo", "cy", "di"]);
        let t = |users: &[UserId]| typing_text(users, &l).map(|s| s.to_string());
        assert_eq!(t(&[]), None);
        assert_eq!(t(&[u(1)]).as_deref(), Some("ada is typing..."));
        assert_eq!(
            t(&[u(1), u(2)]).as_deref(),
            Some("ada and bo are typing...")
        );
        assert_eq!(
            t(&[u(1), u(2), u(3)]).as_deref(),
            Some("ada, bo, and cy are typing...")
        );
        assert_eq!(
            t(&[u(1), u(2), u(3), u(4)]).as_deref(),
            Some("Several people are typing...")
        );
        // A typist the member list does not hold yet.
        assert_eq!(t(&[u(9)]).as_deref(), Some("Someone is typing..."));
    }
}
