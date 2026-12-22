//! The who-reacted tooltip (UI-27): hovering a reaction chip names who
//! reacted, "Alder (you), Jonas, Tessa and Kai reacted with :thumbsup:".
//! The names are read from the server when the tooltip first shows, and the
//! read is kept per message and emoji until that reaction's count or the
//! viewer's part in it changes.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyView, App, AppContext as _, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Task, WeakEntity, Window, div, px,
};
use owncord_client::types::{ChannelId, MessageId, ReactionUser, SessionId};
use owncord_ui::components::label_text;
use owncord_ui::{Key, Text, Theme};
use owncord_viewmodel::EmojiCatalog;

use super::rich::NameIndex;
use super::shell::ServerShell;

/// Names shown in full; past it the line ends in "and N others".
const MAX_NAMES: usize = 4;
/// Reads kept; past it the cache starts over.
const MAX_CACHED: usize = 256;

/// What a read still answers: the reaction's count and whether the viewer
/// was one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    count: u32,
    mine: bool,
}

/// One read: what it answers and the names.
type Read = (Stamp, Arc<[ReactionUser]>);

/// The reads of who reacted, per server, message and emoji.
#[derive(Default)]
pub(crate) struct ReactorCache {
    reads: HashMap<(SessionId, MessageId, String), Read>,
    /// The tooltip built last (tests read its text).
    last: Option<WeakEntity<WhoReacted>>,
}

impl ReactorCache {
    fn get(&self, target: &ChipTarget) -> Option<Arc<[ReactionUser]>> {
        let key = (target.session, target.message, target.emoji.to_string());
        self.reads
            .get(&key)
            .filter(|(stamp, _)| *stamp == target.stamp())
            .map(|(_, users)| Arc::clone(users))
    }

    fn put(&mut self, target: &ChipTarget, users: Arc<[ReactionUser]>) {
        if self.reads.len() >= MAX_CACHED {
            self.reads.clear();
        }
        let key = (target.session, target.message, target.emoji.to_string());
        self.reads.insert(key, (target.stamp(), users));
    }
}

/// The chip a tooltip is for.
#[derive(Debug, Clone)]
pub(crate) struct ChipTarget {
    pub(crate) session: SessionId,
    pub(crate) channel: ChannelId,
    pub(crate) message: MessageId,
    pub(crate) emoji: Arc<str>,
    pub(crate) count: u32,
    pub(crate) mine: bool,
}

impl ChipTarget {
    fn stamp(&self) -> Stamp {
        Stamp {
            count: self.count,
            mine: self.mine,
        }
    }
}

/// The tooltip of one reaction chip.
pub struct WhoReacted {
    text: SharedString,
    _read: Option<Task<()>>,
}

impl WhoReacted {
    /// The line shown.
    pub fn text(&self) -> SharedString {
        self.text.clone()
    }

    /// Builds the tooltip of `target`, reading the names unless a read of
    /// the same count is kept.
    pub(crate) fn build(
        shell: &WeakEntity<ServerShell>,
        names: Rc<NameIndex>,
        target: ChipTarget,
        cx: &mut App,
    ) -> AnyView {
        let Some(strong) = shell.upgrade() else {
            return cx.new(|_| Self::shown(emoji_label(&target.emoji))).into();
        };
        let cached = strong.read(cx).reactors.get(&target);
        let chat = Rc::clone(&strong.read(cx).chat);
        let shell = shell.clone();
        let view = cx.new(|cx| {
            if let Some(users) = cached {
                return Self::shown(who_reacted(&users, &target, &names));
            }
            let read = chat.load_reaction_users(
                target.session,
                target.channel,
                target.message,
                &target.emoji,
                cx,
            );
            let task = cx.spawn(async move |this, cx| {
                let users: Option<Arc<[ReactionUser]>> = read.await.map(Into::into);
                if let Some(users) = &users {
                    shell
                        .update(cx, |s, _| s.reactors.put(&target, Arc::clone(users)))
                        .ok();
                }
                this.update(cx, |w, cx| {
                    w.text = match &users {
                        Some(users) => who_reacted(users, &target, &names),
                        // The emoji's name still says something.
                        None => emoji_label(&target.emoji),
                    };
                    cx.notify();
                })
                .ok();
            });
            Self {
                text: Text::new(Key::ReactedLoading).resolve(),
                _read: Some(task),
            }
        });
        strong.update(cx, |s, _| s.reactors.last = Some(view.downgrade()));
        view.into()
    }

    /// A tooltip with nothing to say (a chip gone since the frame).
    pub(crate) fn blank(cx: &mut App) -> AnyView {
        cx.new(|_| Self::shown(SharedString::default())).into()
    }

    fn shown(text: SharedString) -> Self {
        Self { text, _read: None }
    }
}

impl Render for WhoReacted {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(cx);
        let c = t.colors;
        div()
            .debug_selector(|| "reaction-tooltip".into())
            .max_w(px(320.))
            .px(t.space.s2)
            .py(t.space.s1)
            .rounded(t.radius.md)
            .border_1()
            .border_color(c.border)
            .bg(c.bg_tertiary)
            .text_size(t.text.sm)
            .text_color(c.text_normal)
            .child(self.text.clone())
    }
}

impl ServerShell {
    /// The text of the who-reacted tooltip built last, while it shows
    /// (tests).
    pub fn reaction_tooltip(&self, cx: &App) -> Option<SharedString> {
        self.reactors
            .last
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .map(|v| v.read(cx).text())
    }
}

/// The emoji as the tooltip names it: `:thumbsup:` for a Unicode emoji the
/// catalog knows, a custom `:shortcode:` as is, anything else as sent.
fn emoji_label(emoji: &str) -> SharedString {
    match EmojiCatalog::get().find(emoji) {
        Some(entry) => format!(":{}:", entry.name()).into(),
        None => label_text(emoji),
    }
}

/// "Alder (you), Jonas and Kai reacted with :thumbsup:". The viewer comes
/// first; members by their member name, others by their handle. Past
/// [`MAX_NAMES`] three are named and the rest counted, from the chip's
/// count, which may pass the server's 100 names.
fn who_reacted(users: &[ReactionUser], target: &ChipTarget, names: &NameIndex) -> SharedString {
    let me = names.viewer();
    let mut ordered: Vec<&ReactionUser> = users.iter().collect();
    ordered.sort_by_key(|u| Some(u.id) != me);
    let name = |u: &ReactionUser| -> String {
        let shown = names
            .member_name(u.id)
            .map_or_else(|| u.username.clone(), |n| n.to_string());
        if Some(u.id) == me {
            Text::new(Key::ReactedYou)
                .arg("name", shown)
                .resolve()
                .to_string()
        } else {
            shown
        }
    };
    let emoji = emoji_label(&target.emoji);
    let total = (target.count as usize).max(ordered.len());
    if ordered.is_empty() {
        return emoji;
    }
    if total <= MAX_NAMES && ordered.len() == total {
        let mut list: Vec<String> = ordered.iter().map(|u| name(u)).collect();
        let last = list.pop().unwrap_or_default();
        let names = if list.is_empty() {
            last
        } else {
            Text::new(Key::ListAnd)
                .arg("rest", list.join(", "))
                .arg("last", last)
                .resolve()
                .to_string()
        };
        return Text::new(Key::Reacted)
            .arg("names", names)
            .arg("emoji", emoji)
            .resolve();
    }
    let shown: Vec<String> = ordered
        .iter()
        .take(MAX_NAMES - 1)
        .map(|u| name(u))
        .collect();
    let others = total - shown.len();
    let key = if others == 1 {
        Key::ReactedOthersOne
    } else {
        Key::ReactedOthers
    };
    Text::new(key)
        .arg("names", shown.join(", "))
        .arg("n", others.to_string())
        .arg("emoji", emoji)
        .resolve()
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::UserId;

    fn user(id: i64, name: &str) -> ReactionUser {
        ReactionUser {
            id: UserId::new(id).expect("id"),
            username: name.to_owned(),
        }
    }

    fn target(emoji: &str, count: u32) -> ChipTarget {
        ChipTarget {
            session: SessionId::new(1).expect("session"),
            channel: ChannelId::new(1).expect("channel"),
            message: MessageId::new(1).expect("message"),
            emoji: emoji.into(),
            count,
            mine: false,
        }
    }

    fn line(users: &[ReactionUser], emoji: &str, count: u32, me: Option<i64>) -> String {
        let names = NameIndex::for_tests(me.and_then(UserId::new), &[(3, "Tessa")]);
        who_reacted(users, &target(emoji, count), &names).to_string()
    }

    #[test]
    fn the_viewer_comes_first_and_up_to_four_are_named() {
        let users = [
            user(2, "jonas"),
            user(3, "tessa"),
            user(7, "alder"),
            user(4, "kai"),
        ];
        assert_eq!(
            line(&users, "👍", 4, Some(7)),
            "alder (you), jonas, Tessa and kai reacted with :+1:"
        );
        assert_eq!(line(&users[..1], "👍", 1, None), "jonas reacted with :+1:");
        assert_eq!(
            line(&users[..2], "🎉", 2, None),
            "jonas and Tessa reacted with :tada:"
        );
    }

    #[test]
    fn past_four_three_are_named_and_the_rest_counted() {
        let users: Vec<_> = (1..=5).map(|i| user(i + 10, &format!("u{i}"))).collect();
        assert_eq!(
            line(&users, "👍", 5, None),
            "u1, u2, u3 and 2 others reacted with :+1:"
        );
        // The chip's count may pass the names the server sends.
        assert_eq!(
            line(&users[..3], ":party:", 4, None),
            "u1, u2, u3 and 1 other reacted with :party:"
        );
        assert_eq!(line(&[], ":party:", 2, None), ":party:");
    }

    #[test]
    fn a_read_is_kept_for_the_same_count_only() {
        let mut cache = ReactorCache::default();
        let t = target("👍", 2);
        cache.put(&t, Arc::from(vec![user(2, "a"), user(3, "b")]));
        assert!(cache.get(&t).is_some());
        assert!(cache.get(&target("👍", 3)).is_none());
        let mine = ChipTarget { mine: true, ..t };
        assert!(cache.get(&mine).is_none());
        assert!(cache.get(&target("🎉", 2)).is_none());
        // Message ids are per server.
        let other_server = ChipTarget {
            session: SessionId::new(2).expect("session"),
            ..target("👍", 2)
        };
        assert!(cache.get(&other_server).is_none());
    }
}
