//! The composer's autocomplete list (UI-30): `@` members, roles,
//! `@everyone` and `@here`; `#` channels; `:` emoji; `/` the built-in
//! commands (UI-103). It sits above the
//! composer at its full width with headed sections and a key hint. Up and
//! Down move, Tab or Enter picks, Escape closes it until the token changes.
//! A picked member or role is sent as its id token while its `@name` stays
//! whole in the draft.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, canvas, div, prelude::FluentBuilder as _, px, relative,
};
use owncord_client::types::{ChannelKind, ChannelRow, MemberRow, UserId, WindowKey};
use owncord_services::Spot;
use owncord_ui::Avatar;
use owncord_ui::components::emoji_or_text;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::EmojiCatalog;
use owncord_viewmodel::autocomplete::{
    EmojiSuggestion, MentionSource, MentionSuggestion, PickedMention, Token, Trigger, active_token,
    channel_suggestions, command_token, emoji_suggestions, mention_matches, mention_suggestions,
};
use owncord_viewmodel::slash::SlashCommand;

use super::message_box::MessageBox;
use super::messages::EMOJI_DECODE;
use super::role_color::role_color;

/// Most loaded messages whose authors rank first in the mention list.
const RECENT_AUTHORS: usize = 50;

/// One row of the list.
#[derive(Debug, Clone)]
pub(crate) enum Item {
    Mention(MentionSuggestion),
    Channel(Arc<ChannelRow>),
    Emoji(EmojiSuggestion),
    Command(SlashCommand),
}

impl Item {
    /// The text a pick puts in place of the token.
    fn insert(&self) -> String {
        match self {
            Self::Mention(m) => format!("@{} ", m.token()),
            Self::Channel(c) => format!("#{} ", c.name),
            Self::Emoji(EmojiSuggestion::Custom(code)) => format!(":{code}: "),
            Self::Emoji(EmojiSuggestion::Unicode { ch, .. }) => format!("{ch} "),
            Self::Command(c) => format!("/{} ", c.name()),
        }
    }

    fn is_role_section(&self) -> bool {
        matches!(
            self,
            Self::Mention(
                MentionSuggestion::Role { .. }
                    | MentionSuggestion::Everyone
                    | MentionSuggestion::Here
            )
        )
    }
}

/// The open list.
pub(crate) struct OpenList {
    token: Token,
    items: Vec<Item>,
    pick: usize,
    scroll: ScrollHandle,
}

/// The list's state in a message box.
#[derive(Default)]
pub(super) struct Autocomplete {
    list: Option<OpenList>,
    /// The token the list stays closed over: its start, and what must
    /// still stand there (nothing after Escape, the text a pick put in).
    dismissed: Option<(usize, String)>,
    /// The mentions picked in the composer's text.
    pub(super) picks: Vec<PickedMention>,
}

impl MessageBox {
    /// The rows of the open list (tests): what each row inserts.
    pub fn autocomplete_rows(&self) -> Option<Vec<String>> {
        let list = self.autocomplete.list.as_ref()?;
        Some(
            list.items
                .iter()
                .map(|i| i.insert().trim_end().to_owned())
                .collect(),
        )
    }

    /// The highlighted row of the open list (tests).
    pub fn autocomplete_pick(&self) -> Option<usize> {
        self.autocomplete.list.as_ref().map(|l| l.pick)
    }

    pub(crate) fn autocomplete_open(&self) -> bool {
        self.autocomplete.list.is_some()
    }

    /// Closes the list and forgets a dismissal: the composer's text was
    /// replaced without a change event (a send, a channel switch).
    pub(crate) fn autocomplete_reset(&mut self) {
        self.autocomplete.list = None;
        self.autocomplete.dismissed = None;
    }

    /// Opens, updates or closes the list for the token before the caret
    /// (after every composer change).
    pub(crate) fn refresh_autocomplete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_open = self.autocomplete.list.is_some();
        let found = self.find_token(window, cx);
        let before = self.composer.text_before_caret(window, cx);
        let ac = &mut self.autocomplete;
        match found {
            Some((token, items)) => {
                let shut = ac.dismissed.as_ref().is_some_and(|(start, text)| {
                    let rest = before.as_deref().and_then(|b| b.get(*start..));
                    *start == token.start && rest.is_some_and(|r| r.starts_with(text.as_str()))
                });
                if shut {
                    ac.list = None;
                } else {
                    ac.dismissed = None;
                    // Another word has other rows: back to its best one.
                    let same = ac.list.as_ref().filter(|l| l.token == token);
                    let pick = same.map(|l| l.pick.min(items.len() - 1));
                    let scroll = ac.list.take().map(|l| l.scroll).unwrap_or_default();
                    if pick.is_none() {
                        scroll.scroll_to_item(0);
                    }
                    ac.list = Some(OpenList {
                        token,
                        items,
                        pick: pick.unwrap_or(0),
                        scroll,
                    });
                }
            }
            None => {
                // A pick stays one while its text is there, also while
                // what follows it matches nobody.
                let picked = ac.dismissed.as_ref().is_some_and(|(start, text)| {
                    let rest = before.as_deref().and_then(|b| b.get(*start..));
                    !text.is_empty() && rest.is_some_and(|r| r.starts_with(text.as_str()))
                });
                if !picked {
                    ac.dismissed = None;
                }
                ac.list = None;
            }
        }
        if was_open || self.autocomplete.list.is_some() {
            cx.notify();
        }
    }

    /// The token before the caret and its rows; `None` when there is no
    /// token or nothing matches.
    fn find_token(&self, window: &mut Window, cx: &mut App) -> Option<(Token, Vec<Item>)> {
        let (session, channel) = self.place()?;
        let before = self.composer.text_before_caret(window, cx)?;
        if let Some(token) = command_token(&self.composer.value(cx), &before) {
            let found = SlashCommand::matching(&token.query);
            let items: Vec<_> = found.into_iter().map(Item::Command).collect();
            return (!items.is_empty()).then_some((token, items));
        }
        // No trigger character, no token: nothing below is worth doing.
        if !before.contains(['@', '#', ':']) {
            return None;
        }
        let m = self.models.read(cx);
        let members = m.shown_members().read(cx);
        let rows: Vec<Arc<MemberRow>> = if before.contains('@') {
            members
                .members()
                .iter()
                .map(|x| Arc::clone(&x.row))
                .collect()
        } else {
            Vec::new()
        };
        let me = m.servers.read(cx).user(session);
        let my_roles = me
            .and_then(|me| members.members().iter().find(|x| x.user == me))
            .map(|x| x.row.role_ids.to_vec())
            .unwrap_or_default();
        let recent: Vec<UserId> = m
            .open_window(WindowKey(channel))
            .map(|w| {
                w.read(cx)
                    .rows()
                    .iter()
                    .rev()
                    .take(RECENT_AUTHORS)
                    .map(|r| r.row.author)
                    .collect()
            })
            .unwrap_or_default();
        let src = MentionSource {
            members: &rows,
            roles: members.roles(),
            my_roles: &my_roles,
            recent_authors: &recent,
            me,
        };
        let token = active_token(&before, |q| mention_matches(q, &src))?;
        let items: Vec<Item> = match token.trigger {
            Trigger::Mention => {
                // Members first, then roles, then the broadcasts, as drawn.
                let mut found = mention_suggestions(&token.query, &src);
                found.sort_by_key(|s| match s {
                    MentionSuggestion::User { .. } => 0,
                    MentionSuggestion::Role { .. } => 1,
                    MentionSuggestion::Everyone => 2,
                    MentionSuggestion::Here => 3,
                });
                found.into_iter().map(Item::Mention).collect()
            }
            Trigger::Channel => {
                let tree = m.shown_tree().read(cx);
                let channels: Vec<Arc<ChannelRow>> = tree
                    .groups()
                    .iter()
                    .flat_map(|g| g.channels.iter().cloned())
                    .collect();
                channel_suggestions(&token.query, &channels)
                    .into_iter()
                    .filter_map(|id| channels.iter().find(|c| c.id == id).cloned())
                    .map(Item::Channel)
                    .collect()
            }
            Trigger::Emoji => {
                let catalog = EmojiCatalog::get().ranked();
                let names = Rc::clone(&self.names.borrow());
                let tone = m.recent_emoji.read(cx).tone();
                emoji_suggestions(&token.query, names.server_emoji(), &catalog)
                    .into_iter()
                    .map(|e| Item::Emoji(e.toned(tone)))
                    .collect()
            }
            Trigger::Command => Vec::new(),
        };
        (!items.is_empty()).then_some((token, items))
    }

    /// Moves the highlight by `by` rows, wrapping.
    pub(crate) fn autocomplete_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(list) = self.autocomplete.list.as_mut() else {
            return;
        };
        let n = list.items.len() as isize;
        list.pick = usize::try_from((list.pick as isize + by).rem_euclid(n)).unwrap_or(0);
        list.scroll
            .scroll_to_item(child_index(&list.items, list.pick));
        cx.notify();
    }

    /// Closes the list until the token changes (Escape).
    pub(crate) fn autocomplete_dismiss(&mut self, cx: &mut Context<Self>) {
        if let Some(list) = self.autocomplete.list.take() {
            self.autocomplete.dismissed = Some((list.token.start, String::new()));
            cx.notify();
        }
    }

    /// Whether the caret is still on the word the open list is for.
    pub(crate) fn caret_in_token(&self, window: &mut Window, cx: &mut App) -> bool {
        let Some(list) = &self.autocomplete.list else {
            return false;
        };
        self.find_token(window, cx)
            .is_some_and(|(t, _)| t.start == list.token.start && t.trigger == list.token.trigger)
    }

    /// Puts row `ix` in place of the token. The caret may have left the
    /// token since the list was drawn: the token is found again and the
    /// pick lands only while it still starts where the list's did.
    pub(crate) fn autocomplete_pick_row(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let still = self.caret_in_token(window, cx);
        let Some(list) = self.autocomplete.list.take() else {
            return;
        };
        let Some(item) = list.items.get(ix).cloned() else {
            return;
        };
        if !still {
            cx.notify();
            return;
        }
        if let Item::Mention(m) = &item
            && let Some(pick) = PickedMention::of(m)
        {
            self.picked(pick);
        }
        // The text put in can still name members ("@al " is how "Al Miller"
        // begins): the pick is made, so the list stays shut over it.
        let insert = item.insert();
        self.composer
            .replace_before_caret(list.token.start, &insert, window, cx);
        self.autocomplete.dismissed = Some((list.token.start, insert.to_string()));
        self.composer.focus(window, cx);
        cx.notify();
    }

    /// Sends the text of `pick` as the one it names.
    pub(super) fn picked(&mut self, pick: PickedMention) {
        if !self.autocomplete.picks.contains(&pick) {
            self.autocomplete.picks.push(pick);
        }
    }
}

/// The child index of row `pick` among the list's children (headings
/// included).
fn child_index(items: &[Item], pick: usize) -> usize {
    let mut headings = 1;
    for (ix, item) in items.iter().enumerate().take(pick + 1) {
        if ix > 0 && item.is_role_section() && !items[ix - 1].is_role_section() {
            headings += 1;
        }
    }
    pick + headings
}

fn heading(text: SharedString, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .px(t.space.s2)
        .pt(t.space.s2)
        .pb(t.space.s1)
        .text_size(t.text.xs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.text_muted)
        .child(text.to_uppercase())
        .into_any_element()
}

/// A channel kind's icon and name.
pub(crate) fn kind_label(kind: ChannelKind) -> (IconName, Key) {
    match kind {
        ChannelKind::Voice => (IconName::Volume2, Key::KindVoice),
        ChannelKind::Announcement => (IconName::Megaphone, Key::KindAnnouncement),
        ChannelKind::Forum => (IconName::MessageSquare, Key::KindForum),
        ChannelKind::Text | ChannelKind::Unknown => (IconName::Hash, Key::KindText),
    }
}

/// What a command does, in one line.
fn command_hint(command: SlashCommand) -> Key {
    match command {
        SlashCommand::Shrug => Key::SlashShrug,
        SlashCommand::Tableflip => Key::SlashTableflip,
        SlashCommand::Unflip => Key::SlashUnflip,
        SlashCommand::Spoiler => Key::SlashSpoiler,
        SlashCommand::Me => Key::SlashMe,
    }
}

/// Notes how much of the pane is above the box: the list hangs there, and
/// the pane cuts what sticks out.
pub(super) fn note_room(room: &Rc<Cell<Option<Pixels>>>) -> impl IntoElement + use<> {
    let room = Rc::clone(room);
    canvas(
        move |bounds, window, _| {
            room.set(Some(bounds.top() - window.content_mask().bounds.top()));
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_full()
}

/// The list above the composer, `None` while closed. `rows` is the most
/// height its rows take, and `room` the most it has with its hint line.
pub(super) fn autocomplete_list(
    of: &MessageBox,
    (rows, room): (Pixels, Option<Pixels>),
    scale: f32,
    cx: &mut Context<MessageBox>,
) -> Option<AnyElement> {
    let list = of.autocomplete.list.as_ref()?;
    let names = Rc::clone(&of.names.borrow());
    let t = Theme::of(cx);
    let c = t.colors;
    let members = of.models.read(cx).shown_members().read(cx);
    let first = match list.token.trigger {
        Trigger::Mention if list.items.first().is_some_and(|i| !i.is_role_section()) => {
            if list.token.query.is_empty() {
                Text::new(Key::AcMembers).resolve()
            } else {
                Text::new(Key::AcMembersMatching)
                    .arg("query", list.token.query.clone())
                    .resolve()
            }
        }
        Trigger::Mention => Text::new(Key::AcRoles).resolve(),
        Trigger::Channel if list.token.query.is_empty() => Text::new(Key::AcChannels).resolve(),
        Trigger::Channel => Text::new(Key::AcChannelsMatching)
            .arg("query", list.token.query.clone())
            .resolve(),
        Trigger::Emoji => Text::new(Key::AcEmojiMatching)
            .arg("query", list.token.query.clone())
            .resolve(),
        Trigger::Command => Text::new(Key::AcCommands).resolve(),
    };
    let mut children: Vec<AnyElement> = vec![heading(first, cx)];
    let me = cx.entity().downgrade();
    for (ix, item) in list.items.iter().enumerate() {
        if ix > 0 && item.is_role_section() && !list.items[ix - 1].is_role_section() {
            children.push(heading(Text::new(Key::AcRoles).resolve(), cx));
        }
        let (lead, label, label_color, note): (AnyElement, SharedString, _, Option<SharedString>) =
            match item {
                Item::Mention(MentionSuggestion::User {
                    id, token, label, ..
                }) => {
                    let member = members.members().iter().find(|m| m.user == *id);
                    let avatar = Avatar::new(label.to_string(), px(24.))
                        .picture(names.picture(*id, Spot("mention", id.get())));
                    let avatar = match member {
                        Some(m) => avatar.status(m.status(), c.bg_tertiary),
                        None => avatar,
                    };
                    (
                        avatar.into_any_element(),
                        label.to_string().into(),
                        c.text_normal,
                        Some(format!("@{token}").into()),
                    )
                }
                Item::Mention(MentionSuggestion::Role { id, name }) => {
                    let role = members.roles().iter().find(|r| r.id == *id);
                    let color = role_color(role.map(|r| &**r), cx);
                    let n = members
                        .members()
                        .iter()
                        .filter(|m| m.row.role_ids.contains(id))
                        .count();
                    let note = if n == 1 {
                        Text::new(Key::AcRoleMembersOne).resolve()
                    } else {
                        Text::new(Key::AcRoleMembers)
                            .arg("n", n.to_string())
                            .resolve()
                    };
                    (
                        div()
                            .text_color(color)
                            .child(icon(IconName::AtSign).size(px(16.)))
                            .into_any_element(),
                        format!("@{name}").into(),
                        color,
                        Some(note),
                    )
                }
                Item::Mention(m) => {
                    let key = if matches!(m, MentionSuggestion::Here) {
                        Key::AcHere
                    } else {
                        Key::AcEveryone
                    };
                    (
                        div()
                            .text_color(c.text_muted)
                            .child(icon(IconName::Megaphone).size(px(16.)))
                            .into_any_element(),
                        format!("@{}", m.token()).into(),
                        c.text_normal,
                        Some(Text::new(key).resolve()),
                    )
                }
                Item::Channel(ch) => {
                    let (glyph, kind) = kind_label(ch.kind);
                    (
                        div()
                            .text_color(c.channel_icon)
                            .child(icon(glyph).size(px(16.)))
                            .into_any_element(),
                        ch.name.to_string().into(),
                        c.text_normal,
                        Some(Text::new(kind).resolve()),
                    )
                }
                Item::Emoji(EmojiSuggestion::Unicode { ch, name }) => (
                    div().w(px(24.)).child(ch.to_string()).into_any_element(),
                    format!(":{name}:").into(),
                    c.text_normal,
                    None,
                ),
                Item::Command(command) => (
                    div()
                        .w(px(16.))
                        .text_color(c.text_muted)
                        .text_center()
                        .child("/")
                        .into_any_element(),
                    command.name().into(),
                    c.text_normal,
                    Some(Text::new(command_hint(*command)).resolve()),
                ),
                Item::Emoji(EmojiSuggestion::Custom(code)) => (
                    div()
                        .w(px(24.))
                        .when_some(
                            names.picture_of(&format!(":{code}:"), EMOJI_DECODE, scale, cx),
                            |d, p| {
                                d.child(emoji_or_text(Some(p), SharedString::default(), px(22.)))
                            },
                        )
                        .into_any_element(),
                    format!(":{code}:").into(),
                    c.text_normal,
                    None,
                ),
            };
        let picked = ix == list.pick;
        let me = me.clone();
        children.push(
            div()
                .debug_selector(move || format!("autocomplete-{ix}"))
                .id(ElementId::NamedInteger("autocomplete".into(), ix as u64))
                .h(px(36.))
                .px(t.space.s2)
                .flex()
                .items_center()
                .gap(t.space.s2)
                .rounded(t.radius.md)
                .cursor_pointer()
                .when(picked, |d| d.bg(c.modifier_selected))
                .hover(move |s| s.bg(c.modifier_hover))
                .child(lead)
                .child(div().text_color(label_color).truncate().child(label))
                .when_some(note, |d, note| {
                    d.child(
                        div()
                            .text_size(t.text.sm)
                            .text_color(c.text_muted)
                            .truncate()
                            .child(note),
                    )
                })
                .on_click(move |_, window, cx| {
                    drop(me.update(cx, |s, cx| s.autocomplete_pick_row(ix, window, cx)));
                })
                .into_any_element(),
        );
    }
    Some(
        div()
            .debug_selector(|| "autocomplete".into())
            .absolute()
            .occlude()
            .left_0()
            .right_0()
            .bottom(relative(1.))
            .mb(t.space.s1)
            .when_some(room, |d, room| d.max_h(room - t.space.s2))
            .flex()
            .flex_col()
            .p(t.space.s1)
            .rounded(t.radius.lg)
            .border_1()
            .border_color(c.border)
            .bg(c.bg_tertiary)
            .shadow_lg()
            .child(
                div()
                    .id("autocomplete-rows")
                    .min_h_0()
                    .max_h(rows)
                    .overflow_y_scroll()
                    .children(children)
                    .with_bar_of(&list.scroll, Bar::List),
            )
            .child(
                div()
                    .flex_none()
                    .mt(t.space.s1)
                    .pt(t.space.s1)
                    .px(t.space.s2)
                    .border_t_1()
                    .border_color(c.border)
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(Text::new(Key::AcHint).resolve()),
            )
            .into_any_element(),
    )
}
