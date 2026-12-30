//! What the menu of a message starts with (UI-175): who wrote the message and
//! when, and three reactions to give with one press. The message stays lit
//! while the menu is open.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, ElementId, Entity, SharedString, WeakEntity, Window};
use owncord_client::types::{ChannelId, MessageId, MessageKey, MessageRow};
use owncord_ui::{EmojiPicture, Key, MenuItem, MenuMark, MenuTile, Text, UserText};
use owncord_viewmodel::{DateTime, WindowRow};

use super::channel_menu::target_name;
use super::messages::{EMOJI_DECODE, RowContext, author_names, row_element};
use super::reaction_picker::MAX_DISTINCT_REACTIONS;
use super::shell::ServerShell;

/// How many quick reactions a message offers: the newest picks, padded with
/// the current client's fixed ones.
const QUICK_REACTIONS: usize = 3;

/// A reaction that takes one press.
pub(crate) struct Quick {
    /// Its place among the three.
    pub(super) place: usize,
    pub(super) emoji: Arc<str>,
    pub(super) picture: Option<EmojiPicture>,
    /// The viewer gave it: a press takes it back.
    mine: bool,
}

impl Quick {
    /// Gives it to `message`, or takes it back.
    pub(super) fn give(
        &self,
        channel: ChannelId,
        message: MessageId,
        shell: &WeakEntity<ServerShell>,
    ) -> impl Fn(&mut App) + 'static {
        let (emoji, mine, shell) = (self.emoji.to_string(), self.mine, shell.clone());
        move |cx| {
            shell
                .update(cx, |s, cx| {
                    s.toggle_reaction(channel, message, emoji.clone(), mine, cx);
                })
                .ok();
        }
    }
}

/// The message a menu is for.
#[derive(Clone)]
pub(super) struct Head {
    pub(super) row: Arc<MessageRow>,
    ctx: Rc<RowContext>,
    at: Option<DateTime>,
    scale: f32,
}

impl Head {
    pub(super) fn new(r: &WindowRow, ctx: &Rc<RowContext>, window: &Window) -> Self {
        Self {
            row: Arc::clone(&r.row),
            ctx: Rc::clone(ctx),
            at: r.local_time,
            scale: window.scale_factor(),
        }
    }

    /// The quick reactions the message takes: one with as many emoji as it can
    /// have takes no new one.
    pub(super) fn quick(&self, cx: &App) -> Vec<Quick> {
        let names = Rc::clone(&self.ctx.names.borrow());
        let recent = self.ctx.models.read(cx).recent_emoji.read(cx);
        let given = &self.row.reactions;
        let full = given.len() >= MAX_DISTINCT_REACTIONS;
        (recent.quick(QUICK_REACTIONS, |e| names.has_emoji(e)))
            .into_iter()
            .enumerate()
            .filter_map(|(place, emoji)| {
                let on = given.iter().find(|r| r.emoji == emoji);
                (on.is_some() || !full).then(|| Quick {
                    place,
                    picture: names.picture_of(&emoji, EMOJI_DECODE, self.scale, cx),
                    mine: on.is_some_and(|r| r.me),
                    emoji,
                })
            })
            .collect()
    }

    /// `items` under the head. A menu without entries stays one.
    pub(super) fn over(&self, items: Vec<MenuItem>, cx: &App) -> Vec<MenuItem> {
        if items.is_empty() {
            return items;
        }
        let (name, _) = author_names(&self.row, &self.ctx.names.borrow());
        let models = self.ctx.models.read(cx);
        let times = models.times.read(cx);
        let time = self.at.map(|at| times.clock(at)).unwrap_or_default();
        let mut target = format!("{name} \u{b7} {time}");
        if let Some(channel) = models.shown_tree().read(cx).channel(self.row.channel) {
            target = format!("{target} \u{b7} {}", target_name(channel));
        }
        let mut all = vec![MenuItem::header(
            Text::new(Key::MenuMessage),
            UserText::new(target),
        )];
        let tiles = self.tiles(cx);
        if !tiles.is_empty() {
            all.push(MenuItem::tiles(tiles));
        }
        all.extend(items);
        all
    }

    /// The row of reactions, empty where the viewer cannot react now.
    fn tiles(&self, cx: &App) -> Vec<MenuTile> {
        let shell = &self.ctx.shell;
        let gates = (shell.upgrade()).map(|s| s.read(cx).gates_for(&self.row, cx));
        let may = gates.is_some_and(|g| g.can.react && g.react_off.is_none());
        let Some(message) = self.row.server_id().filter(|_| may) else {
            return Vec::new();
        };
        (self.quick(cx).into_iter())
            .map(|q| {
                let give = q.give(self.row.channel, message, shell);
                let label = Text::new(Key::ActionReactWith).arg("name", q.emoji.to_string());
                let emoji = SharedString::from(q.emoji);
                MenuTile::new(emoji, q.picture, label, move |_, cx| give(cx)).on(q.mine)
            })
            .collect()
    }
}

/// What the open menu of message `key` is noted in, kept with its row.
pub(super) fn mark(key: MessageKey, window: &mut Window, cx: &mut App) -> Entity<MenuMark> {
    let id = ElementId::NamedChild(Arc::new(row_element(key)), "menu".into());
    window.use_keyed_state(id, cx, |_, _| MenuMark::default())
}
