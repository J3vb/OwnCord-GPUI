//! The main pane: channel header, the message list (`MessageList`) and the
//! composer. Pictures are drawn by `pictures`, file cards by `files` and the
//! hover toolbar by `message_actions`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, ElementId, Entity, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ParentElement, SharedString,
    StatefulInteractiveElement as _, Styled as _, TimedTransformation, Transformation, WeakEntity,
    Window, div, point, prelude::FluentBuilder as _, px, svg,
};
use owncord_client::types::{
    Byline, ChannelId, MessageAction, MessageKey, MessageRow, ReplySnippet, RowState, SessionId,
    UserId, is_sticker_text,
};
use owncord_services::{Person, Spot, open_profile, opens_profile};
use owncord_ui::components::{AuthorTag, ChannelGlyph, Chip, Delivery, ReactionChips};
use owncord_ui::message_row::{DAY_SEPARATOR, MessageRowView, ReplyLine, ReplyQuote, RowLook};
use owncord_ui::{AvatarPicture, play_on_hover};
use owncord_ui::{
    JUMBO, Key, RenderRow, RichAction, RichText, RichTextView, Text, Theme, UserText, is_jumbo,
    time_text,
};
use owncord_viewmodel::{
    Date, DayLabel, Fold, MainContent, MemberList, MessageWindow, TimeFormats, ViewModels,
    WindowRow, call_channel, local_time, now_unix, parse_rfc3339,
};

use super::blocked_run::blocked_line;
use super::chat_bar::Place;
use super::conversation::bars::count_text;
use super::memo::Memo;
use super::panels::glyph;
use super::plain::{SayTime, one_line, say_time, worded};
use super::reactors::{ChipTarget, WhoReacted};
use super::revealed::Opened;
use super::rich::{ChatResolve, NameIndex, RelativeClock, physical};
use super::shell::ServerShell;
use channel_heading::channel_heading;

mod channel_heading;

/// How far the text of a message that was not sent fades (UI-50).
const FAILED_OPACITY: f32 = 0.55;

fn delivery(state: &RowState) -> Delivery {
    match state {
        RowState::Delivered => Delivery::Delivered,
        RowState::Pending => Delivery::Pending,
        RowState::Failed(_) => Delivery::Failed,
    }
}

/// What the reader uncovered, per message; one open window's worth.
pub(crate) type Revealed = Rc<RefCell<HashMap<MessageKey, Opened>>>;

/// Uncovers something of message `key`.
fn reveal(ctx: &RowContext, key: MessageKey, window: &mut Window, open: impl FnOnce(&mut Opened)) {
    open(ctx.revealed.borrow_mut().entry(key).or_default());
    window.refresh();
}

/// The side a server emoji's picture is decoded for, in points: a heading's
/// (24 px text) is the largest a message draws.
pub(super) const EMOJI_DECODE: f32 = 24. * owncord_ui::EMOJI_EMS;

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
    /// The link under the last right press, until the menu takes it.
    pub(crate) pressed_link: Rc<RefCell<Option<PressedLink>>>,
    /// How the list draws its rows now.
    pub(crate) look: Rc<Cell<RowLook>>,
    /// Reply quotes by the text quoted, as one line.
    pub(crate) quotes: Quotes,
    /// Embed plans by the message's parsed text.
    pub(crate) plans: super::links::Plans,
}

impl RowContext {
    /// The focus and the place of `row` while it is picked with the keyboard.
    fn picked(&self, row: &MessageRow, cx: &App) -> Option<(FocusHandle, Place)> {
        self.shell.upgrade()?.read(cx).picked_row(row)
    }
}

/// A quoted text as one line, its mentions not yet named: by the text, and
/// whether the viewer is streaming.
pub(crate) type Quotes = Memo<(RichText, bool), Rc<str>>;

/// A link that was right-clicked.
#[derive(Debug, Clone)]
pub(crate) struct PressedLink {
    message: MessageKey,
    /// As it is copied.
    pub(super) url: String,
    /// The message's text, and which of its links this is.
    pub(super) rich: RichText,
    pub(super) ix: u32,
}

/// The web link behind `action` in `rich`.
fn web_link(message: MessageKey, rich: &RichText, action: &RichAction) -> Option<PressedLink> {
    let RichAction::Link(ix) = action else {
        return None;
    };
    let target = &rich.links().get(usize::try_from(*ix).ok()?)?.target;
    let (scheme, _) = target.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    Some(PressedLink {
        message,
        url: target.to_string(),
        rich: rich.clone(),
        ix: *ix,
    })
}

/// `el`, a part of a row that a click acts on.
fn own_click(el: AnyElement) -> AnyElement {
    div()
        .on_mouse_down(MouseButton::Left, alt_press_stays)
        .child(el)
        .into_any_element()
}

/// Keeps an Alt+click on a part of a row with an action of its own from
/// marking the message unread.
fn alt_press_stays(ev: &MouseDownEvent, _: &mut Window, cx: &mut App) {
    if ev.modifiers.alt {
        cx.stop_propagation();
    }
}

/// Draws the main pane's rows.
pub(crate) fn row_renderer(ctx: RowContext) -> RenderRow {
    let ctx = Rc::new(ctx);
    Rc::new(move |r, ix, window, cx| {
        // Tab goes through the parts of the picked message only: a chat has
        // hundreds of them.
        let picked = ctx.picked(&r.row, cx).is_some();
        owncord_ui::with_stops(picked, || row(r, ix, &ctx, window, cx))
    })
}

fn day_text(label: DayLabel) -> SharedString {
    match label {
        DayLabel::Today => Text::new(Key::DayToday).resolve(),
        DayLabel::Yesterday => Text::new(Key::DayYesterday).resolve(),
        DayLabel::Other(s) => s.into(),
    }
}

/// The colour of the author's name: the member's role colour, an imported
/// author's own, none for a webhook.
pub(super) fn author_color(row: &MessageRow, names: &NameIndex, cx: &App) -> Option<Hsla> {
    let raw = match row.byline {
        Byline::Imported { color } => color.map(|c| gpui::rgb(c).into()),
        Byline::Webhook { .. } => None,
        Byline::Member => names.name_color(row.author),
    };
    Theme::name_color(raw, cx)
}

fn live_quote(
    author: &str,
    byline: &Byline,
    picture: Option<AvatarPicture>,
    line: &str,
) -> ReplyQuote {
    let line = line.trim();
    ReplyQuote::Live {
        author: UserText::new(author.to_string()),
        byline: byline.clone(),
        picture,
        text: (!line.is_empty()).then(|| UserText::new(line.to_string())),
    }
}

/// The quote above a reply: the original's author (a member's name of now)
/// and its text on one line, or "deleted" when it is gone. A reply that came
/// without the server's snippet (a local echo, a replayed frame) quotes the
/// original from the open window when it is loaded there.
fn reply_quote(
    row: &MessageRow,
    window: &MessageWindow,
    names: &NameIndex,
    (quotes, streaming): (&Quotes, bool),
    time: SayTime<'_>,
) -> Option<ReplyQuote> {
    let reply = row.reply.as_ref()?;
    let author = match &reply.snippet {
        Some(ReplySnippet::Live { author, .. }) => *author,
        Some(ReplySnippet::Deleted) => None,
        None => window.row_by_id(reply.id).map(|p| p.row.author),
    };
    if author.is_some_and(|a| window.is_blocked(a)) {
        return Some(ReplyQuote::Blocked);
    }
    let spot = Spot("reply", row.server_id().map_or(0, |id| id.get()));
    let line = |text: &RichText| {
        let key = (text.clone(), streaming);
        let line = quotes.get(&key, |_| true, || one_line(text, streaming).into());
        super::sticker::quoted(&line)
            .map_or_else(|| worded(&line, names, time), |name| name.to_string())
    };
    Some(match &reply.snippet {
        Some(ReplySnippet::Live {
            author,
            author_name,
            byline,
            avatar,
            text,
            ..
        }) => {
            let picture = names.byline_picture(*author, byline, avatar.as_deref(), spot);
            match author.and_then(|id| names.member_name(id)) {
                Some(name) => live_quote(&name, byline, picture, &line(text)),
                None => live_quote(author_name, byline, picture, &line(text)),
            }
        }
        Some(ReplySnippet::Deleted) => ReplyQuote::Deleted,
        None if window.was_deleted(reply.id) => ReplyQuote::Deleted,
        None => window
            .row_by_id(reply.id)
            .map_or(ReplyQuote::Unloaded, |p| {
                let p = &p.row;
                let picture = names.author_picture(p, spot);
                let author = author_names(p, names).0;
                // As in a snippet: the name of a sticker is no markup.
                let name = is_sticker_text(&p.content).then(|| RichText::plain(&p.content));
                let text = line(name.as_ref().unwrap_or(&p.rich));
                live_quote(&author, &p.byline, picture, &text)
            }),
    })
}

/// The quote above `row`; a click on it shows the original, unless that is
/// deleted.
fn reply_line(
    quote: ReplyQuote,
    row: &MessageRow,
    (ix, look): (usize, RowLook),
    shell: &WeakEntity<ServerShell>,
) -> AnyElement {
    let original = row
        .reply
        .as_ref()
        .filter(|_| !matches!(quote, ReplyQuote::Deleted))
        .map(|r| r.id);
    let line = ReplyLine::new(quote).look(look);
    let Some(original) = original else {
        return line.into_any_element();
    };
    let (channel, shell) = (row.channel, shell.clone());
    line.on_click(
        ElementId::NamedInteger("reply-line".into(), ix as u64),
        move |_, cx| {
            shell
                .update(cx, |s, cx| s.jump_to(channel, original, cx))
                .ok();
        },
    )
    .into_any_element()
}

/// The reaction chips under `row`; a click toggles the viewer's reaction,
/// and the + chip (when the viewer may react) opens the picker.
fn reactions(
    row: &MessageRow,
    ix: usize,
    gates: &super::message_actions::Gates,
    ctx: &Rc<RowContext>,
    scale: f32,
    cx: &App,
) -> Option<AnyElement> {
    if row.reactions.is_empty() {
        return None;
    }
    let names = Rc::clone(&ctx.names.borrow());
    let chips: Vec<Chip> = row
        .reactions
        .iter()
        .map(|r| Chip {
            picture: names.picture_of(&r.emoji, EMOJI_DECODE, scale, cx),
            emoji: r.emoji.to_string().into(),
            count: r.count,
            mine: r.me,
        })
        .collect();
    let view = ReactionChips::new(
        ElementId::NamedInteger("reactions".into(), ix as u64),
        chips,
    )
    .log(ctx.look.get().is_log());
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
                    reactions: Arc::clone(&tip_list),
                });
                match target {
                    Some(target) => WhoReacted::build(&tip.shell, names, target, cx),
                    None => WhoReacted::blank(cx),
                }
            }));
            if gates.react_off.is_some() {
                let why = super::message_actions::add_off(row, gates);
                let view = view.dimmed();
                return Some(match why.filter(|_| gates.can.react) {
                    Some(why) => view.add_off(why).into_any_element(),
                    None => view.into_any_element(),
                });
            }
            let view = view.on_click(Rc::new(move |chip, _, cx| {
                if let Some(r) = list.get(chip) {
                    let (emoji, mine) = (r.emoji.to_string(), r.me);
                    drop(ctx.shell.update(cx, |shell, cx| {
                        shell.toggle_reaction(channel, message, emoji, mine, cx);
                    }));
                }
            }));
            if !gates.can.react {
                view
            } else if let Some(why) = super::message_actions::add_off(row, gates) {
                view.add_off(why)
            } else {
                view.on_add(Rc::new(move |window, cx| {
                    drop(add.shell.update(cx, |shell, cx| {
                        shell.open_reaction_picker(channel, message, window, cx);
                    }));
                }))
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
    names: &NameIndex,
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
        let members = m.shown_members().read(cx);
        (members.session() == Some(session))
            .then(|| members.member(user))
            .flatten()
            .map(|x| SharedString::from(x.name.to_string()))
    };
    let (author, _) = author_names(row, names);
    let who = super::kind_row::Who {
        me,
        author: &author,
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
        Offer::Join => {
            let session = ctx.session;
            if call_channel(m.voice.read(cx).status()) == Some((session, channel)) {
                return None;
            }
            let join = Rc::new(move |_: &mut Window, cx: &mut App| {
                shell
                    .update(cx, |s, cx| s.join_dm_call(session, channel, cx))
                    .ok();
            });
            let label = Text::new(Key::CallRowJoin);
            Some(offer_button(ix, "call-join", offer, label, Some(join), cx))
        }
        Offer::Wave => {
            let message = row.server_id()?;
            let may_send = m.shown_tree().read(cx).channel(channel)?.can_send == Some(true);
            if !may_send {
                return None;
            }
            let waved = ctx.shell.upgrade()?.read(cx).has_waved(message);
            let wave = (!waved).then(|| -> super::kind_row::Open {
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
    let fold = ctx.window.read(cx).fold_at(ix);
    if fold == Fold::Hidden {
        return div().into_any_element();
    }
    let today = ctx.today.get();
    // How many the NEW line counts, on the row it stands above.
    let new_line = (ctx.line.get())
        .filter(|(id, _)| Some(*id) == r.row.server_id())
        .map(|(_, count)| SharedString::from(count_text(count)));
    // Under the NEW line a message names its author again.
    let starts_group = r.starts_group || new_line.is_some();
    let look = ctx.look.get();
    let times = ctx.models.read(cx).times.read(cx);
    let time = match (starts_group, r.local_time) {
        (true, Some(local)) => time_text(times.time_label(local, today)),
        (false, Some(local)) => times.clock(local).into(),
        (_, None) => SharedString::default(),
    };
    let day = r
        .local_time
        .filter(|_| r.starts_day)
        .map(|local| day_line(times, local.date(), today, look));
    let Fold::Head { count, open } = fold else {
        return message(r, ix, (day, new_line, starts_group, time), ctx, window, cx);
    };
    let dividers = (day, new_line, look);
    let line = blocked_line((ix, r.row.key), (count, open), dividers, ctx, cx);
    let picked = ctx.picked(&r.row, cx);
    if !open {
        let el = div().id(("blocked-line", ix)).child(line);
        return super::message_pick::picked_look(el, picked.as_ref(), cx).into_any_element();
    }
    let first = message(r, ix, (None, None, true, time), ctx, window, cx);
    let around = (picked.is_some().then(|| ctx.shell.upgrade()).flatten())
        .and_then(|s| s.read(cx).around_pick().cloned());
    div()
        .when_some(around, |d, around| d.track_focus(&around))
        .child(line)
        .child(first)
        .into_any_element()
}

/// `row` in a wash of `color`, with a line of it down its left edge.
fn tinted<E: gpui::Styled + ParentElement>(
    row: E,
    color: gpui::Hsla,
    wash: f32,
    line: &'static str,
) -> E {
    row.relative().bg(color.opacity(wash)).child(
        div()
            .debug_selector(move || line.into())
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(2.))
            .bg(color),
    )
}

/// What stands over a message: the day's label and the NEW line's count,
/// then whether it names its author and the time it shows.
type Dividers = (
    Option<SharedString>,
    Option<SharedString>,
    bool,
    SharedString,
);

/// The label of the day divider of `date`; the Log looks write the short
/// date after the word for today and yesterday.
fn day_line(times: &TimeFormats, date: Date, today: Date, look: RowLook) -> SharedString {
    let day = times.day_label(date, today);
    if !look.is_log() {
        return day_text(day);
    }
    let short = times.short_day(date, today);
    match day {
        DayLabel::Other(_) => short.into(),
        word => [day_text(word).as_ref(), DAY_SEPARATOR, &short]
            .concat()
            .into(),
    }
}

/// The message of row `ix`, or its line when the server wrote it, under its
/// `day` and the NEW line.
fn message(
    r: &WindowRow,
    ix: usize,
    (day, new_line, starts_group, time): Dividers,
    ctx: &Rc<RowContext>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let look = ctx.look.get();
    if let Some(line) = kind_line(&r.row, &ctx.models, &ctx.names.borrow(), ctx.session, cx) {
        // The pins pop-out is the main channel's, and an open thread has its
        // own list; a DM popup's row has no link.
        let nav = ctx.models.read(cx).navigator.read(cx);
        let main = nav.main_channel() == Some(r.row.channel);
        let thread = nav.thread_panel() == Some(r.row.channel);
        let shell = ctx.shell.clone();
        let pins = (main || thread).then(|| -> super::kind_row::Open {
            Rc::new(move |window, cx| {
                let open = |s: &mut ServerShell, cx: &mut gpui::Context<ServerShell>| {
                    if main {
                        s.open_pins(window, cx);
                    } else {
                        s.open_thread_pins(cx);
                    }
                };
                shell.update(cx, open).ok();
            })
        });
        let button = line
            .offer
            .and_then(|offer| kind_button(offer, &r.row, ix, ctx, cx));
        let message = r.row.reply.as_ref().map(|p| p.id).map(|message| {
            let (channel, shell) = (r.row.channel, ctx.shell.clone());
            Rc::new(move |_: &mut Window, cx: &mut App| {
                shell
                    .update(cx, |s, cx| s.jump_to(channel, message, cx))
                    .ok();
            }) as super::kind_row::Open
        });
        let full = r.local_time.map(|local| {
            let times = ctx.models.read(cx).times.read(cx);
            SharedString::from(times.full_date_time(local))
        });
        let el = super::kind_row::kind_row(
            (ix, &ctx.names.borrow()),
            (line, super::kind_row::Opens { message, pins }),
            (time, full),
            (day, new_line, look),
            button,
            window,
            cx,
        );
        let gates = ctx
            .shell
            .upgrade()
            .map(|s| s.read(cx).gates_for(&r.row, cx))
            .unwrap_or_default();
        let picked = ctx.picked(&r.row, cx);
        if !gates.can.delete && !gates.can.copy_id && picked.is_none() {
            return el;
        }
        let (row, shell) = (Arc::clone(&r.row), ctx.shell.clone());
        let holder = div().id(ElementId::NamedInteger("kind-row-menu".into(), ix as u64));
        let mark = super::message_menu::mark(r.row.key, window, cx);
        let lit = (mark.read(cx).is_open()).then(|| owncord_ui::message_row::lit_line(cx));
        let holder = super::message_pick::picked_look(holder, picked.as_ref(), cx)
            .relative()
            .child(el)
            .children(lit);
        return owncord_ui::kit::context_menu_marked(holder, mark, move |_, _| {
            super::message_actions::server_row_menu(&row, &gates, &shell)
        })
        .into_any_element();
    }
    // Beside the name instead of after it: the clock time alone.
    let time = match r.local_time {
        Some(local) if starts_group && look != RowLook::Cosy => {
            ctx.models.read(cx).times.read(cx).clock(local).into()
        }
        _ => time,
    };
    let key = r.row.key;
    let revealed = match ctx.revealed.borrow().get(&key) {
        Some(opened) => opened.in_text(&r.row.rich),
        None => Rc::default(),
    };
    let color = delivery(&r.row.state).body_color(&Theme::of(cx).colors);
    let link_cards = ctx.models.read(cx).link_cards(ctx.session);
    let shown = super::links::text(&r.row, link_cards, &ctx.plans, cx);
    let body = {
        let index = Rc::clone(&ctx.names.borrow());
        let scale = window.scale_factor();
        let large = physical(JUMBO, scale);
        let jumbo = is_jumbo(&shown, |code| {
            index.emoji_picture(code, large, cx).is_some()
        });
        let side = if jumbo {
            large
        } else {
            physical(EMOJI_DECODE, scale)
        };
        let resolve = ChatResolve {
            index: &index,
            tz: ctx.models.read(cx).tz(),
            times: ctx.models.read(cx).times.read(cx),
            now: now_unix(),
            emoji: Some((cx, side)),
            streaming: owncord_ui::streamer::on(cx),
            soonest: Cell::default(),
        };
        let view =
            RichTextView::new("message-body", &shown, &r.row.mentions, &resolve).jumbo(jumbo);
        if let Some(wait) = resolve.soonest.get() {
            ctx.clock.redraw_in(wait, window.current_view(), cx);
        }
        match &r.row.edited_at {
            Some(at) => {
                let local = parse_rfc3339(at).and_then(|t| local_time(t, resolve.tz));
                view.edited(
                    Text::new(Key::MessageEdited).resolve(),
                    local.map(|t| resolve.times.full_date_time(t).into()),
                )
            }
            None => view,
        }
    };
    let on_ctx = Rc::clone(ctx);
    let rich = Arc::clone(&r.row.rich);
    let (pressed, pressed_rich) = (Rc::clone(&ctx.pressed_link), Arc::clone(&rich));
    let body = body
        .revealed(revealed)
        .text_color(color)
        .selectable(place_in_text(key, ix))
        .on_press(move |action, ev, cx| {
            if ev.button == MouseButton::Right {
                *pressed.borrow_mut() = web_link(key, &pressed_rich, action);
            } else if ev.modifiers.alt {
                cx.stop_propagation();
            }
        })
        .on_action(move |action, window, cx| on_action(&on_ctx, key, &rich, action, window, cx));
    let flash = r
        .row
        .server_id()
        .is_some_and(|id| ctx.window.read(cx).highlight() == Some(id));
    let yellow = Theme::of(cx).colors.yellow;
    let accent = Theme::of(cx).colors.accent;
    let replied_to = (ctx.shell.upgrade()).is_some_and(|s| s.read(cx).replies_to(&r.row, cx));
    let gates = ctx
        .shell
        .upgrade()
        .map(|s| s.read(cx).gates_for(&r.row, cx))
        .unwrap_or_default();
    let head = super::message_menu::Head::new(r, ctx, window);
    let mark = super::message_menu::mark(key, window, cx);
    let lit = mark.read(cx).is_open();
    let toolbar = {
        let (head, mark) = (head.clone(), mark.clone());
        let (gates, shell) = (gates.clone(), ctx.shell.clone());
        let items = super::message_actions::menu_source(&r.row, &shell);
        move |cx: &mut App| {
            let (row, quick) = (Arc::clone(&head.row), head.quick(cx));
            let menu = Rc::new(move |cx: &App| head.over(items(cx), cx));
            super::message_actions::hover_bar(&row, ix, &gates, &shell, quick, menu)
                .map(|bar| bar.mark(mark))
        }
    };
    let menu = {
        let items = super::message_actions::menu_source(&r.row, &ctx.shell);
        let pressed = Rc::clone(&ctx.pressed_link);
        let shell = ctx.shell.clone();
        move |window: &mut Window, cx: &mut App| {
            let link = pressed.borrow_mut().take().filter(|l| l.message == key);
            let mut all = link.map_or_else(Vec::new, |l| {
                super::message_actions::link_items(l, shell.clone())
            });
            let selected = owncord_ui::selected_in(place_in_text(key, ix), window, cx);
            all.extend(super::message_actions::with_selection(items(cx), selected));
            head.over(all, cx)
        }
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
    // The files of a message still on its way show their upload instead.
    let uploads = super::upload_strip::strip(&r.row, ix, ctx.session, cx);
    let stored = if uploads.is_some() {
        Arc::default()
    } else {
        Arc::clone(&r.row.attachments)
    };
    let cover = |a: &owncord_client::types::Attachment| {
        let open = (ctx.revealed.borrow().get(&key)).is_some_and(|o| o.has_file(&a.id));
        (!open && owncord_client::uploads::is_spoiler_name(&a.filename)).then(|| {
            let (ctx, id) = (Rc::clone(ctx), a.id.clone());
            Rc::new(move |window: &mut Window, _: &mut App| {
                reveal(&ctx, key, window, |o| o.open_file(&id));
            }) as super::pictures::Reveal
        })
    };
    let previews = ctx.models.read(cx).picture_previews(ctx.session);
    let pictures = super::pictures::blocks(
        ctx.session,
        ix,
        &stored,
        previews,
        &opener,
        &cover,
        window,
        cx,
    );
    let place = (r.row.server_id()).map(|id| (ctx.window.read(cx).key().0, id));
    let files = super::files::cards(ctx.session, place, ix, &stored, &cover, cx);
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
        &ctx.plans,
        &ctx.shell,
        &opener,
        window,
        cx,
    );
    let editing = ctx.shell.upgrade().and_then(|s| {
        owncord_ui::with_stops(true, || {
            super::message_actions::edit_view(s.read(cx), &r.row, &ctx.shell, cx)
        })
    });
    let poll = r
        .row
        .poll
        .as_ref()
        .zip(r.row.server_id())
        .map(|(poll, id)| {
            let place = super::poll_card::Place {
                session: ctx.session,
                message: id,
                ix,
                gates: &gates,
                shell: &ctx.shell,
                names: &ctx.names.borrow(),
                scale: window.scale_factor(),
            };
            let (card, wait) = super::poll_card::poll_card(poll, &place, cx);
            if let Some(wait) = wait {
                ctx.clock.redraw_in(wait, window.current_view(), cx);
            }
            own_click(card)
        });
    let body = match (editing, &r.row.sticker) {
        (Some(field), _) => field,
        // The text of a sticker message is only a fallback.
        (None, Some(s)) => super::sticker::body(ctx.session, ix, s, &opener().owner(), window, cx),
        // So is the text of a poll.
        (None, None) => poll.unwrap_or_else(|| body.into_any_element()),
    };
    let failed =
        super::failed_send::failed_line(&r.row, ix, ctx.session, &ctx.shell, &ctx.models, cx);
    let media = div()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, alt_press_stays)
        .children(pictures)
        .children(files)
        .children(uploads)
        .children(links);
    let chip = super::thread_panel::thread_chip(&r.row, ix, ctx, window, cx);
    let chip = chip.map(|c| own_click(c.into_any_element()));
    let said = match &r.row.forward {
        None => vec![body, media.into_any_element()],
        Some(from) => {
            let inside = div().flex().flex_col().child(body).child(media);
            let (models, shell) = (&ctx.models, &ctx.shell);
            vec![super::forward_block::framed(
                inside.into_any_element(),
                from,
                ix,
                ctx.session,
                models,
                shell,
                cx,
            )]
        }
    };
    let body = div()
        .debug_selector(move || format!("message-body-{ix}"))
        .flex()
        .flex_col()
        .when(failed.is_some(), |d| d.opacity(FAILED_OPACITY))
        .children(said)
        .children(chip);
    let (author, username) = author_names(&r.row, &ctx.names.borrow());
    let picture = starts_group
        .then(|| {
            let spot = match r.row.server_id() {
                Some(id) => Spot("message", id.get()),
                None => Spot("echo", i64::try_from(ix).unwrap_or(0)),
            };
            ctx.names.borrow().author_picture(&r.row, spot)
        })
        .flatten();
    // No per-row spacing that depends on the row's place: the list caches
    // each row's height, so the list itself carries the bottom padding. The
    // jump flash draws over the row and never changes its size.
    let picked = ctx.picked(&r.row, cx);
    let el = play_on_hover(div().id(row_element(key)), &picture);
    let el = super::message_pick::picked_look(el, picked.as_ref(), cx)
        .debug_selector(move || format!("message-row-{ix}"))
        .when_some(
            r.row.server_id().filter(|_| gates.can.mark_unread),
            |d, message| {
                let (shell, channel) = (ctx.shell.clone(), r.row.channel);
                d.on_click(move |ev, _, cx| {
                    if ev.modifiers().alt {
                        shell
                            .update(cx, |s, cx| {
                                s.act(channel, message, MessageAction::MarkUnread, cx);
                            })
                            .ok();
                    }
                })
            },
        )
        // The message being replied to, marked like the flash.
        .when(replied_to && !flash, |d| {
            tinted(d, accent, 0.1, "reply-target")
        })
        .when(flash, |d| tinted(d, yellow, 0.12, "jump-flash"))
        .child(
            MessageRowView::new(UserText::new(author), body, time, starts_group)
                .author_color(author_color(&r.row, &ctx.names.borrow(), cx))
                .picture(picture)
                .picked(picked.is_some())
                .lit(lit)
                .look(look)
                .day(day)
                .new_line(new_line)
                .on_author(username.is_some().then(|| {
                    opens_profile(Person {
                        session: ctx.session,
                        user: r.row.author,
                    })
                }))
                .when_some(username, |v, name| {
                    v.author_tip("author-name", UserText::new(format!("@{name}")))
                })
                .highlight(ctx.names.borrow().mentions_viewer(&r.row.mentions))
                .tag(AuthorTag::of(&r.row.byline, ("author-tag", ix)))
                .reply(
                    reply_quote(
                        &r.row,
                        ctx.window.read(cx),
                        &ctx.names.borrow(),
                        (&ctx.quotes, owncord_ui::streamer::on(cx)),
                        &say_time(
                            ctx.models.read(cx),
                            Some((&ctx.clock, window.current_view())),
                            cx,
                        ),
                    )
                    .map(|q| own_click(reply_line(q, &r.row, (ix, look), &ctx.shell))),
                )
                .toolbar(
                    ElementId::NamedInteger("message-actions".into(), ix as u64),
                    toolbar,
                )
                .footer(
                    failed
                        .or_else(|| reactions(&r.row, ix, &gates, ctx, window.scale_factor(), cx))
                        .map(own_click),
                )
                .when_some(r.local_time, |v, local| {
                    v.time_detail(
                        ElementId::NamedInteger("message-time".into(), ix as u64),
                        ctx.models
                            .read(cx)
                            .times
                            .read(cx)
                            .full_date_time(local)
                            .into(),
                    )
                }),
        );
    owncord_ui::kit::context_menu_marked(el, mark, menu).into_any_element()
}

/// The author's name and username. A member's name is the one they have
/// now; who is no member any more keeps the one the message came with.
pub(super) fn author_names(row: &MessageRow, names: &NameIndex) -> (String, Option<SharedString>) {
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
pub(super) fn row_element(key: MessageKey) -> ElementId {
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
    // Times the block orders of one body, this stays inside a u64.
    const ECHOES: u64 = 1 << 50;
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
        RichAction::Spoiler(id) => reveal(ctx, key, window, |o| o.open_spoiler(rich, id)),
        other => follow(&ctx.shell, &ctx.models, rich, other, window, cx),
    }
}

/// What a click on anything in a body but a spoiler does.
pub(super) fn follow(
    shell: &WeakEntity<ServerShell>,
    models: &Entity<ViewModels>,
    rich: &RichText,
    action: RichAction,
    window: &mut Window,
    cx: &mut App,
) {
    match action {
        RichAction::Spoiler(_) => {}
        RichAction::Link(ix) => super::leaving::follow_link(shell, rich, ix, window, cx),
        RichAction::Message { channel, message } => {
            drop(shell.update(cx, |shell, cx| shell.jump_to(channel, message, cx)));
        }
        RichAction::Channel(channel) => {
            drop(shell.update(cx, |shell, cx| shell.select_channel(channel, cx)));
        }
        RichAction::Invite(invite) => {
            ViewModels::open_invite(models, invite, cx);
        }
        RichAction::User(user) => {
            let session = models.read(cx).navigator.read(cx).session();
            if let Some(session) = session {
                let at = owncord_ui::pressed_at(window);
                open_profile(Person { session, user }, at, window, cx);
            }
        }
    }
}

/// The typing line for `users`, names from `members`; `None` when nobody
/// types. Wording as the current client's `typing.*` strings.
pub(crate) fn typing_text(users: &[UserId], members: &MemberList) -> Option<SharedString> {
    let name = |u: &UserId| -> SharedString {
        members.member(*u).map_or_else(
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

/// A dot of the typing line.
const DOT: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><circle cx="4" cy="4" r="4"/></svg>"#;

/// How dot `dot` of three moves in a round of 1.4 s, as in the current
/// client: 3 px up and down again while it lights up, each dot 0.2 s after
/// the one before it, and a rest. GPUI moves it in the frame that is drawn
/// already, ten times a second.
fn dot_motion(dot: u64) -> TimedTransformation {
    let ms = std::time::Duration::from_millis;
    TimedTransformation::new(ms(1400))
        .from(Transformation::alpha(0.3))
        .to(Transformation::translate(point(px(0.), px(-3.))))
        .alternate()
        .with_rest(ms(600))
        .with_delay(ms(200 * dot))
        .with_whole_pixels()
        .with_max_fps(10.)
}

/// The line above the composer naming who types in the open channel. Its
/// own view, so who types leaves the cached parts alone (G-781).
pub struct TypingLine {
    models: Entity<ViewModels>,
    pane: TypingPane,
    _subscriptions: Vec<gpui::Subscription>,
}

impl TypingLine {
    /// The line over `models`, following `pane`'s conversation.
    pub fn new(models: Entity<ViewModels>, pane: TypingPane, cx: &mut Context<Self>) -> Self {
        let m = models.read(cx);
        let (activity, members, navigator, tree) = (
            m.activity.clone(),
            m.shown_members().clone(),
            m.navigator.clone(),
            m.shown_tree().clone(),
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
            _subscriptions: subs,
        }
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
        if m.shown_tree().read(cx).session() != Some(session) {
            return None;
        }
        typing_text(
            m.activity.read(cx).typing(session, channel),
            m.shown_members().read(cx),
        )
    }
}

/// Three dots that rise and light up one after the other.
fn dots(still: bool, color: gpui::Hsla) -> impl IntoElement {
    div()
        .debug_selector(|| "typing-dots".into())
        .flex()
        .flex_none()
        .gap(px(3.))
        .children((0..3).map(move |dot| {
            let circle = svg().data(DOT).size(px(4.)).text_color(color);
            if still {
                circle
            } else {
                circle.with_timed_transformation(dot_motion(dot))
            }
        }))
}

impl gpui::Render for TypingLine {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let text = self.text(cx);
        let still = cx.reduce_motion() || !window.is_window_active();
        let dots = dots(still, t.colors.text_muted);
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
                m.shown_tree()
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
    shell: &mut ServerShell,
    window: &mut Window,
    cx: &mut Context<ServerShell>,
) -> gpui::Div {
    let call = shell.call_view(window, cx);
    let content = shell.content_view(window, cx);
    let page = shell.content(cx) == Some(MainContent::Moderation);
    let shell = &*shell;
    let t = *Theme::of(cx);
    let c = t.colors;
    let channel = shell.shown_channel(cx).and_then(|id| {
        shell
            .models
            .read(cx)
            .shown_tree()
            .read(cx)
            .channel(id)
            .cloned()
    });
    // A DM moved to the main pane is no channel of the tree.
    let dm = shell
        .dm_heading(cx)
        .map(|h| h.render("main-title", cx.entity().downgrade(), cx));
    let locked = channel.as_ref().is_some_and(|c| c.voice.locked);
    let mark = (channel.as_ref()).map_or_else(|| ChannelGlyph::Text.into(), |c| glyph(c));
    let (name, topic): (SharedString, Option<SharedString>) =
        channel.map_or_else(Default::default, |ch| {
            (
                ch.name.to_string().into(),
                // Content in place of the chat shows the topic its own way.
                ch.topic
                    .as_ref()
                    .filter(|t| !t.is_empty() && content.is_none())
                    .map(|t| owncord_ui::streamer::written(t, cx)),
            )
        });
    let call_button = (shell.models.read(cx).navigator.read(cx).session())
        .zip(shell.open_channel())
        .filter(|_| dm.is_some())
        .map(|dm| {
            super::call_panel::call_header_button("main-call", &shell.models, &shell.chat, dm, cx)
        });
    // In place of a chat or beside a direct message it would be out of place.
    let welcome = (dm.is_none() && content.is_none())
        .then(|| super::welcome::bar(&shell.models, cx))
        .flatten();
    let menu = (ServerShell::fold(window) == super::shell::Fold::Narrow)
        .then(|| super::chrome::sidebar_menu(cx));
    // Offline, what is shown stays readable but dimmed (UI-07).
    let offline = super::offline::is_offline(&shell.models, cx);
    let main = div().flex_1().min_h_0().when(offline, |d| d.opacity(0.6));
    let bar = super::age_gate::bar(shell, cx);
    let (body, zone) = match content {
        Some(view) => {
            let main = main.child(view);
            let pane = div().flex_1().min_h_0().flex().flex_col();
            (pane.children(bar).child(main).into_any_element(), None)
        }
        None => (
            chat_body(shell, main, bar, call, window, cx),
            Some(shell.tray.read(cx).zone()),
        ),
    };
    div()
        .debug_selector(|| "main-pane".into())
        .relative()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(t.radius.panel)
        .bg(c.bg_primary)
        .border_1()
        .border_color(c.border)
        .overflow_hidden()
        .children(owncord_services::themes::behind_chat(cx))
        .child(shell.offline.clone())
        .children((!page).then(|| {
            div()
                .h(t.layout.header_height)
                .flex_none()
                .px(t.space.s4)
                .flex()
                .items_center()
                .gap(t.space.s3)
                .border_b_1()
                .border_color(gpui::black().opacity(0.2))
                .children(menu)
                .map(|d| match dm {
                    Some(heading) => d.child(div().flex_1().min_w_0().flex().child(heading)),
                    None => d.children(channel_heading(name, topic, (mark, locked), cx)),
                })
                .child(super::channel_tools::channel_tools(shell, call_button, cx))
        }))
        .children(welcome)
        .child(body)
        .children(zone)
}

/// The messages, what stands above and below them and the message box, with
/// the call beside them while the pane shows one.
fn chat_body(
    shell: &ServerShell,
    messages: gpui::Div,
    bar: Option<AnyElement>,
    call: Option<gpui::AnyView>,
    window: &Window,
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    let t = *Theme::of(cx);
    // The keys of a picked message take the place of the box's own.
    let pick = super::message_pick::hint(&shell.message_box, cx);
    shell.tray.read(cx).beside_call.set(call.is_some());
    let keys = (pick.is_none() && call.is_none() && !shell.composer.is_locked())
        .then(|| super::chat_bar::key_hints(window, cx))
        .flatten();
    let messages = messages.when_some(shell.open.as_ref(), |d, open| d.child(open.pane.clone()));
    let chat = div().min_h_0().min_w_0().flex().flex_col();
    let chat = match super::age_gate::question(shell, cx) {
        Some(question) => chat.child(question),
        None => chat
            .children(bar)
            .children(call.is_none().then(|| shell.call_panel.clone()))
            .child(messages)
            .child(shell.waiting_notice.clone())
            .child(shell.typing.clone())
            .child(
                div()
                    .debug_selector(|| "composer".into())
                    .relative()
                    .flex_none()
                    .px(t.space.s4)
                    .pb(keys.as_ref().map_or(t.space.s4, |_| t.space.s5))
                    .child(shell.message_box.clone())
                    .children(shell.posting.line(&shell.composer, cx))
                    .child(shell.tray.clone())
                    .children(pick.or(keys)),
            ),
    };
    match call {
        Some(view) => super::call::call_pane(shell, view, chat, cx),
        None => chat.flex_1().into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use owncord_client::types::{
        Delta, DeltaKind, MemberRow, PresenceRow, Rev, SessionId, UserId, UserStatus,
    };
    use owncord_ui::message_row::RowLook;
    use owncord_viewmodel::{ClockCycle, Date, DateOrder, MemberList, TimeFormats};

    use super::{day_line, typing_text};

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

    #[test]
    fn the_places_of_every_block_fit() {
        let id = owncord_client::types::MessageId::new(i64::MAX).unwrap();
        let far = super::place_in_text(super::MessageKey::Server(id), 0);
        assert!(far.checked_mul(owncord_ui::BLOCK_ORDERS).is_some());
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
        let light = |step: u64, dot| {
            let at = std::time::Duration::from_millis(100 * step);
            super::dot_motion(dot).at(at).alpha_factor()
        };
        let top = |dot| (0..14).max_by(|a, b| light(*a, dot).total_cmp(&light(*b, dot)));
        assert_eq!([top(0), top(1), top(2)], [Some(4), Some(6), Some(8)]);
        let first = [0, 1, 4, 5, 8, 10, 13].map(|step| light(step, 0));
        let wave = [0.3, 0.475, 1., 0.825, 0.3, 0.3, 0.3];
        assert!(first.iter().zip(wave).all(|(a, b)| (a - b).abs() < 1e-5));
    }

    #[test]
    fn a_reply_without_a_snippet_quotes_its_loaded_original() {
        use owncord_client::types::{ReplyRef, WindowKey};
        use owncord_ui::message_row::ReplyQuote;
        use owncord_viewmodel::{MessageWindow, TimeZone, fixtures};

        let mut rows = fixtures::messages(fixtures::GENERAL, 3).to_vec();
        Arc::make_mut(&mut rows[1]).set_content("[Sticker: _wave_]");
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
        let names = super::NameIndex::default();
        let plain = |_, _| "".into();
        let quoted =
            |reply: &_| super::reply_quote(reply, &w, &names, (&Default::default(), false), &plain);
        let quote = |reply: &owncord_client::types::MessageRow| match quoted(reply) {
            Some(ReplyQuote::Live { author, .. }) => Some(author.0.to_string()),
            Some(ReplyQuote::Blocked) => Some("blocked".into()),
            Some(ReplyQuote::Unloaded) => Some("unloaded".into()),
            Some(ReplyQuote::Deleted) => Some("deleted".into()),
            None => None,
        };
        assert_eq!(quote(&reply), None, "not a reply");
        reply.reply = Some(Arc::new(ReplyRef {
            id: rows[0].server_id().unwrap(),
            snippet: None,
        }));
        assert_eq!(quote(&reply).as_deref(), Some(&*rows[0].author_name));
        // A sticker's quote has the name the sticker has.
        reply.reply = Some(Arc::new(ReplyRef {
            id: rows[1].server_id().unwrap(),
            snippet: None,
        }));
        let Some(ReplyQuote::Live { text, .. }) = quoted(&reply) else {
            panic!("the original is loaded")
        };
        assert_eq!(text.unwrap().0, "Sticker: _wave_");
        // An original that is not loaded is not called deleted: it can be
        // there, and a click finds out.
        reply.reply = Some(Arc::new(ReplyRef {
            id: owncord_client::types::MessageId::new(999_999).unwrap(),
            snippet: None,
        }));
        assert_eq!(quote(&reply).as_deref(), Some("unloaded"));
        // The words of someone the viewer blocked are not quoted.
        reply.reply = Some(Arc::new(ReplyRef {
            id: rows[0].server_id().unwrap(),
            snippet: None,
        }));
        w.set_blocked(&[rows[0].author]);
        let quoted = super::reply_quote(&reply, &w, &names, (&Default::default(), false), &plain);
        assert!(matches!(quoted, Some(ReplyQuote::Blocked)));
        w.apply(&Delta {
            session_id: SessionId::new(1).unwrap(),
            rev: Rev(2),
            kind: DeltaKind::MessageRemoved {
                window: key,
                key: rows[0].key,
            },
        });
        let quoted = super::reply_quote(&reply, &w, &names, (&Default::default(), false), &plain);
        assert!(matches!(quoted, Some(ReplyQuote::Deleted)));
    }

    #[test]
    fn a_quote_reads_as_plain_words_with_todays_names() {
        use owncord_client::types::{MessageId, ReplyRef, ReplySnippet, WindowKey};
        use owncord_ui::message_row::ReplyQuote;
        use owncord_viewmodel::{MessageWindow, TimeZone, fixtures};

        let key = WindowKey(owncord_client::types::ChannelId::new(1).unwrap());
        let w = MessageWindow::new(key, TimeZone::UTC);
        let names = super::NameIndex::for_tests(None, &[(1, "Ada L"), (2, "Bo")]);
        let quotes = super::Quotes::default();
        let quote_while = |streaming, author: Option<UserId>, text: &str| {
            let mut reply = (*fixtures::messages(fixtures::GENERAL, 1)[0]).clone();
            reply.reply = Some(Arc::new(ReplyRef {
                id: MessageId::new(7).unwrap(),
                snippet: Some(ReplySnippet::Live {
                    author,
                    author_name: Arc::from("ada"),
                    byline: owncord_client::types::Byline::Member,
                    avatar: None,
                    text: owncord_client::types::rich_of(text),
                    has_attachments: false,
                }),
            }));
            let plain = |_, _| "".into();
            match super::reply_quote(&reply, &w, &names, (&quotes, streaming), &plain) {
                Some(ReplyQuote::Live { author, text, .. }) => {
                    (author.0.to_string(), text.map(|t| t.0.to_string()))
                }
                _ => panic!("the original is live"),
            }
        };
        let quote = |author, text: &str| quote_while(false, author, text);
        assert_eq!(
            quote(Some(u(1)), "**hi** <@2>\n||secret|| <@9>"),
            ("Ada L".into(), Some("hi @Bo Spoiler <@9>".into()))
        );
        // Words in the form of a sticker's hide their spoiler too.
        assert_eq!(
            quote(Some(u(2)), "[Sticker: ||x||]").1.as_deref(),
            Some("Sticker: Spoiler")
        );
        assert_eq!(
            quote(Some(u(2)), "[Sticker: my_own-one 2]").1.as_deref(),
            Some("Sticker: my_own-one 2")
        );
        // An invite names its server, until the viewer streams.
        let invite = "at owncord://invite/ab?host=chat.example";
        for (streaming, shown) in [(false, invite), (true, "at Join with an invite link")] {
            let (_, text) = quote_while(streaming, Some(u(2)), invite);
            assert_eq!(text.as_deref(), Some(shown));
        }
        // A webhook's or an import's name is its own; no words, no text.
        assert_eq!(quote(None, " \n "), ("ada".into(), None));
    }

    #[test]
    fn the_typing_line_names_up_to_three_people() {
        let l = list(&["ada", "bo", "cy", "di"]);
        let t = |users: &[UserId]| typing_text(users, &l).map(|s| s.to_string());
        assert_eq!(t(&[]), None);
        assert_eq!(t(&[u(1)]).as_deref(), Some("ada is typing…"));
        assert_eq!(t(&[u(1), u(2)]).as_deref(), Some("ada and bo are typing…"));
        assert_eq!(
            t(&[u(1), u(2), u(3)]).as_deref(),
            Some("ada, bo, and cy are typing…")
        );
        assert_eq!(
            t(&[u(1), u(2), u(3), u(4)]).as_deref(),
            Some("Several people are typing…")
        );
        // A typist the member list does not hold yet.
        assert_eq!(t(&[u(9)]).as_deref(), Some("Someone is typing…"));
    }

    #[test]
    fn the_log_day_line_writes_the_date_after_today() {
        let times = TimeFormats::new(Some("en-GB"), DateOrder::Region, ClockCycle::Region);
        let date = |day| Date::new(2026, 1, day).unwrap();
        let today = date(4);
        let line = |day, look| day_line(&times, day, today, look);
        assert_eq!(line(today, RowLook::Cosy), "Today");
        assert_eq!(line(today, RowLook::Log), "Today \u{b7} Sun 4 Jan");
        assert_eq!(line(date(2), RowLook::LogTight), "Fri 2 Jan");
    }
}
