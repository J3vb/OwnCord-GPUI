//! A forum's tags and rules while somebody edits them, beside the changes
//! others make meanwhile.
//!
//! Saving replaces the whole forum, so a change that arrives is merged into
//! the draft by tag: saving never takes away what another manager just did.
//! The rules are those of J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/forums/forumSettingsModel.ts`.

use owncord_client::forums::{
    ForumSettings, ForumTagWrite, MAX_FORUM_TAGS, MAX_TAG_EMOJI_CHARS, MAX_TAG_NAME_CHARS,
};
use owncord_client::types::{ForumBoard, TagId};

/// Tells the rows of the editor apart, through every change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TagKey(u64);

impl TagKey {
    /// The number in it, for an element's id.
    pub fn get(self) -> u64 {
        self.0
    }
}

/// A tag as written so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagDraft {
    /// Its row.
    pub key: TagKey,
    /// The forum's tag; `None` for one not saved yet.
    pub id: Option<TagId>,
    /// Its name.
    pub name: String,
    /// Its emoji; empty for none.
    pub emoji: String,
}

impl TagDraft {
    fn says_the_same(&self, other: &Self) -> bool {
        self.name == other.name && self.emoji == other.emoji
    }
}

#[derive(Debug, Clone)]
struct Draft {
    tags: Vec<TagDraft>,
    require_tag: bool,
    auto_archive: u32,
}

impl Draft {
    /// The same settings, whatever the rows are. Without `ids` a new tag is
    /// the same as the one the server made of it.
    fn same(&self, other: &Self, ids: bool) -> bool {
        self.require_tag == other.require_tag
            && self.auto_archive == other.auto_archive
            && self.tags.len() == other.tags.len()
            && (self.tags.iter().zip(&other.tags))
                .all(|(a, b)| (!ids || a.id == b.id) && a.says_the_same(b))
    }

    fn of_id(&self, id: TagId) -> Option<&TagDraft> {
        self.tags.iter().find(|t| t.id == Some(id))
    }
}

/// What the server would refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForumProblem {
    /// This tag has no name, or one that is too long.
    Name(TagKey),
    /// This tag has the name of one above it.
    Twice(TagKey),
    /// This tag's emoji is too long to be one.
    Emoji(TagKey),
    /// More than [`MAX_FORUM_TAGS`].
    TooMany,
    /// A post needs a tag, and there is none.
    NothingToPick,
}

/// The settings of one forum while they are edited.
#[derive(Debug, Clone)]
pub struct ForumEditor {
    /// What the server said last.
    base: Draft,
    draft: Draft,
    /// The latest save, on its way or done: the settings that went out. The
    /// server's change may arrive before its answer.
    saved: Option<Draft>,
    /// The server took `saved`; its change is still to come.
    accepted: bool,
    next: u64,
}

impl ForumEditor {
    /// The settings of `board`.
    pub fn new(board: &ForumBoard) -> Self {
        let mut next = 0;
        let base = read(board, &mut next);
        Self {
            draft: base.clone(),
            base,
            saved: None,
            accepted: false,
            next,
        }
    }

    /// The tags, in order.
    pub fn tags(&self) -> &[TagDraft] {
        &self.draft.tags
    }

    /// A new post needs a tag.
    pub fn require_tag(&self) -> bool {
        self.draft.require_tag
    }

    /// Idle minutes a new post gets.
    pub fn auto_archive(&self) -> u32 {
        self.draft.auto_archive
    }

    /// Something is written that the forum does not have.
    pub fn is_dirty(&self) -> bool {
        !self.draft.same(&self.base, true)
    }

    /// Something is written that the server did not take yet.
    pub fn is_unsaved(&self) -> bool {
        let took = |s: &Draft| self.accepted && self.draft.same(s, false);
        self.is_dirty() && !self.saved.as_ref().is_some_and(took)
    }

    /// Whether another tag fits.
    pub fn can_add(&self) -> bool {
        self.draft.tags.len() < MAX_FORUM_TAGS
    }

    /// Adds a tag without a name at the end.
    pub fn add(&mut self) -> Option<TagKey> {
        if !self.can_add() {
            return None;
        }
        let key = new_key(&mut self.next);
        self.draft.tags.push(TagDraft {
            key,
            id: None,
            name: String::new(),
            emoji: String::new(),
        });
        Some(key)
    }

    fn row(&mut self, key: TagKey) -> Option<&mut TagDraft> {
        self.draft.tags.iter_mut().find(|t| t.key == key)
    }

    /// Writes a tag's name; `false` when it was that already.
    pub fn set_name(&mut self, key: TagKey, name: &str) -> bool {
        self.row(key).is_some_and(|t| put(&mut t.name, name))
    }

    /// Writes a tag's emoji; `false` when it was that already.
    pub fn set_emoji(&mut self, key: TagKey, emoji: &str) -> bool {
        self.row(key).is_some_and(|t| put(&mut t.emoji, emoji))
    }

    /// Takes a tag away.
    pub fn remove(&mut self, key: TagKey) {
        self.draft.tags.retain(|t| t.key != key);
    }

    /// Moves a tag one place up or down; at the end it stays.
    pub fn shift(&mut self, key: TagKey, up: bool) {
        let tags = &mut self.draft.tags;
        let Some(at) = tags.iter().position(|t| t.key == key) else {
            return;
        };
        let to = if up { at.checked_sub(1) } else { Some(at + 1) };
        if let Some(to) = to.filter(|to| *to < tags.len()) {
            tags.swap(at, to);
        }
    }

    /// Whether a new post needs a tag.
    pub fn set_require_tag(&mut self, on: bool) {
        self.draft.require_tag = on;
    }

    /// The idle minutes a new post gets.
    pub fn set_auto_archive(&mut self, minutes: u32) {
        self.draft.auto_archive = minutes;
    }

    /// The first thing the server would refuse.
    pub fn problem(&self) -> Option<ForumProblem> {
        let tags = &self.draft.tags;
        if tags.len() > MAX_FORUM_TAGS {
            return Some(ForumProblem::TooMany);
        }
        if self.draft.require_tag && tags.is_empty() {
            return Some(ForumProblem::NothingToPick);
        }
        let mut names: Vec<String> = Vec::new();
        for t in tags {
            let name = t.name.trim();
            if name.is_empty() || name.chars().count() > MAX_TAG_NAME_CHARS {
                return Some(ForumProblem::Name(t.key));
            }
            let name = name.to_lowercase();
            if names.contains(&name) {
                return Some(ForumProblem::Twice(t.key));
            }
            names.push(name);
            let emoji = t.emoji.trim();
            if emoji.chars().count() > MAX_TAG_EMOJI_CHARS || emoji.chars().any(char::is_control) {
                return Some(ForumProblem::Emoji(t.key));
            }
        }
        None
    }

    /// The settings to send, or what is wrong with them. From here on the
    /// next change of the forum that has these settings is this save.
    ///
    /// # Errors
    ///
    /// The first thing the server would refuse.
    pub fn save(&mut self) -> Result<ForumSettings, ForumProblem> {
        if let Some(problem) = self.problem() {
            return Err(problem);
        }
        self.saved = Some(self.draft.clone());
        self.accepted = false;
        Ok(ForumSettings {
            tags: (self.draft.tags.iter())
                .map(|t| ForumTagWrite {
                    id: t.id,
                    name: t.name.trim().to_owned(),
                    emoji: t.emoji.trim().to_owned(),
                })
                .collect(),
            require_tag: self.draft.require_tag,
            auto_archive_minutes: self.draft.auto_archive,
        })
    }

    /// The server took the save.
    pub fn accepted(&mut self) {
        self.accepted = true;
    }

    /// The save was refused: no change of the forum is ours.
    pub fn refused(&mut self) {
        self.saved = None;
    }

    /// The forum changed. Answers whether another manager's change was
    /// merged into something this one wrote.
    pub fn changed(&mut self, board: &ForumBoard) -> bool {
        let next = read(board, &mut self.next);
        if next.same(&self.base, true) {
            return false;
        }
        let clean = !self.is_dirty();
        let saved = self.saved.take();
        let echo = (saved.as_ref()).is_some_and(|s| self.draft.same(s, false));
        self.draft = if echo {
            self.keep_rows(next.clone())
        } else if clean {
            next.clone()
        } else {
            self.merge(&next, saved.as_ref())
        };
        self.base = next;
        saved.is_none() && !clean
    }

    /// `next` in the rows on screen, so the field being written in stays.
    fn keep_rows(&self, mut next: Draft) -> Draft {
        for (i, tag) in next.tags.iter_mut().enumerate() {
            let mine = (self.draft.tags.iter().find(|t| t.id == tag.id))
                .or_else(|| self.draft.tags.get(i).filter(|t| t.id.is_none()));
            if let Some(mine) = mine {
                tag.key = mine.key;
            }
        }
        next
    }

    /// `next` with what was written here since `base`:
    ///
    /// - a tag not touched here reads as the server has it, one edited here
    ///   as written here;
    /// - the order is the server's, unless the tags were moved here;
    /// - a tag another manager removed goes, unless it was edited here: then
    ///   saving makes it again;
    /// - a new tag of `saved`, our own save, takes the id the server gave it;
    /// - a rule not changed here is the server's.
    fn merge(&self, next: &Draft, saved: Option<&Draft>) -> Draft {
        let (draft, base) = (&self.draft, &self.base);
        let mut rows: Vec<TagDraft> = Vec::new();
        for t in &draft.tags {
            let was = t.id.and_then(|id| base.of_id(id));
            let edited = was.is_some_and(|was| !was.says_the_same(t));
            let mut t = t.clone();
            match t.id.and_then(|id| next.of_id(id)) {
                Some(theirs) if !edited => {
                    t.name.clone_from(&theirs.name);
                    t.emoji.clone_from(&theirs.emoji);
                }
                None if was.is_some() && !edited => continue,
                None if was.is_some() => t.id = None,
                _ => {}
            }
            rows.push(t);
        }
        let mut added = Vec::new();
        for (i, theirs) in next.tags.iter().enumerate() {
            let Some(id) = theirs.id else { continue };
            if base.of_id(id).is_some() || rows.iter().any(|t| t.id == Some(id)) {
                continue;
            }
            let sent = (saved.and_then(|s| s.tags.get(i))).filter(|t| t.id.is_none());
            match sent {
                // Removed here since: it stays away.
                Some(sent) => {
                    if let Some(row) = rows.iter_mut().find(|t| t.key == sent.key) {
                        row.id = Some(id);
                    }
                }
                None => added.push(theirs.clone()),
            }
        }
        let mine: Vec<TagId> = known(&draft.tags, base);
        let before: Vec<TagId> = (known(&base.tags, base).into_iter())
            .filter(|id| mine.contains(id))
            .collect();
        let tags = if mine == before {
            let mut all: Vec<TagDraft> = Vec::new();
            for theirs in &next.tags {
                let row = rows.iter().chain(&added).find(|t| t.id == theirs.id);
                all.extend(row.cloned());
            }
            all.extend(rows.into_iter().filter(|t| t.id.is_none()));
            all
        } else {
            rows.extend(added);
            rows
        };
        Draft {
            tags,
            require_tag: if draft.require_tag == base.require_tag {
                next.require_tag
            } else {
                draft.require_tag
            },
            auto_archive: if draft.auto_archive == base.auto_archive {
                next.auto_archive
            } else {
                draft.auto_archive
            },
        }
    }
}

/// The ids of `tags` that `base` has, in their order.
fn known(tags: &[TagDraft], base: &Draft) -> Vec<TagId> {
    let ids = tags.iter().filter_map(|t| t.id);
    ids.filter(|id| base.of_id(*id).is_some()).collect()
}

fn put(field: &mut String, text: &str) -> bool {
    let new = field != text;
    if new {
        text.clone_into(field);
    }
    new
}

fn new_key(next: &mut u64) -> TagKey {
    *next += 1;
    TagKey(*next)
}

fn read(board: &ForumBoard, next: &mut u64) -> Draft {
    let tags = board.tags.iter().map(|t| TagDraft {
        key: new_key(next),
        id: Some(t.id),
        name: t.name.to_string(),
        emoji: t.emoji.as_deref().unwrap_or_default().to_owned(),
    });
    Draft {
        tags: tags.collect(),
        require_tag: board.require_tag,
        auto_archive: board.auto_archive_minutes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use owncord_client::types::ForumTag;

    fn board(tags: &[(i64, &str)]) -> ForumBoard {
        let tags = tags.iter().map(|(id, name)| ForumTag {
            id: TagId::new(*id).unwrap(),
            name: (*name).into(),
            emoji: None,
        });
        ForumBoard {
            tags: tags.collect(),
            require_tag: false,
            auto_archive_minutes: 1440,
        }
    }

    fn names(e: &ForumEditor) -> Vec<(i64, &str)> {
        let id = |t: &TagDraft| t.id.map_or(0, TagId::get);
        e.tags().iter().map(|t| (id(t), t.name.as_str())).collect()
    }

    fn key(e: &ForumEditor, name: &str) -> TagKey {
        e.tags().iter().find(|t| t.name == name).unwrap().key
    }

    #[test]
    fn what_the_server_would_refuse_is_said_first() {
        let mut e = ForumEditor::new(&board(&[]));
        e.set_require_tag(true);
        assert_eq!(e.save(), Err(ForumProblem::NothingToPick));
        let a = e.add().unwrap();
        assert_eq!(e.problem(), Some(ForumProblem::Name(a)));
        e.set_name(a, &"x".repeat(21));
        assert_eq!(e.problem(), Some(ForumProblem::Name(a)));
        e.set_name(a, " Idea ");
        assert_eq!(e.problem(), None);
        let b = e.add().unwrap();
        e.set_name(b, "idea");
        assert_eq!(e.problem(), Some(ForumProblem::Twice(b)));
        e.set_name(b, "Bug");
        e.set_emoji(b, "a\nb");
        assert_eq!(e.problem(), Some(ForumProblem::Emoji(b)));
        e.set_emoji(b, "🐛");
        let sent = e.save().unwrap();
        assert_eq!((&*sent.tags[0].name, &*sent.tags[1].emoji), ("Idea", "🐛"));
        while e.add().is_some() {}
        assert_eq!(e.tags().len(), MAX_FORUM_TAGS);
    }

    #[test]
    fn a_tag_moves_and_stops_at_the_ends() {
        let mut e = ForumEditor::new(&board(&[(1, "a"), (2, "b")]));
        let b = key(&e, "b");
        e.shift(b, false);
        assert!(!e.is_dirty());
        e.shift(b, true);
        e.shift(b, true);
        assert_eq!(names(&e), [(2, "b"), (1, "a")]);
        assert!(e.is_dirty());
        e.shift(b, false);
        assert!(!e.is_dirty());
    }

    /// Edge case: another manager changes the forum while this one writes.
    #[test]
    fn another_managers_change_is_merged_by_tag() {
        let mut e = ForumEditor::new(&board(&[(1, "a"), (2, "b"), (3, "c"), (4, "d")]));
        let (b, d) = (key(&e, "b"), key(&e, "d"));
        e.set_name(b, "mine");
        e.set_name(d, "kept");
        let new = e.add().unwrap();
        e.set_name(new, "new");
        // They renamed 1 and 2, removed 3 and 4, and added 5.
        let mut theirs = board(&[(5, "e"), (2, "theirs"), (1, "A")]);
        theirs.require_tag = true;
        assert!(e.changed(&theirs));
        assert_eq!(
            names(&e),
            [(5, "e"), (2, "mine"), (1, "A"), (0, "kept"), (0, "new")]
        );
        assert!(e.require_tag());
        // Tags moved here keep their order; a new one goes last.
        let mut e = ForumEditor::new(&board(&[(1, "a"), (2, "b")]));
        e.shift(key(&e, "b"), true);
        assert!(e.changed(&board(&[(3, "c"), (1, "a"), (2, "B")])));
        assert_eq!(names(&e), [(2, "B"), (1, "a"), (3, "c")]);
        // Nothing written: it follows, without a word.
        let mut e = ForumEditor::new(&board(&[(1, "a")]));
        assert!(!e.changed(&board(&[(2, "b")])));
        assert_eq!((names(&e), e.is_dirty()), (vec![(2, "b")], false));
    }

    /// Edge case: the server's change for our own save comes while more is
    /// written.
    #[test]
    fn our_own_save_gives_the_new_tags_their_ids() {
        let mut e = ForumEditor::new(&board(&[(1, "a")]));
        let new = e.add().unwrap();
        e.set_name(new, "new");
        e.save().unwrap();
        assert!(!e.changed(&board(&[(1, "a"), (7, "new")])));
        assert_eq!(
            (names(&e), e.is_dirty()),
            (vec![(1, "a"), (7, "new")], false)
        );
        assert_eq!(e.tags()[1].key, new, "the same row");

        let more = e.add().unwrap();
        e.set_name(more, "more");
        let gone = e.add().unwrap();
        e.set_name(gone, "gone");
        e.save().unwrap();
        e.set_name(more, "more yet");
        e.remove(gone);
        assert!(!e.changed(&board(&[(1, "a"), (7, "new"), (8, "more"), (9, "gone")])));
        assert_eq!(names(&e), [(1, "a"), (7, "new"), (8, "more yet")]);
        assert!(e.is_dirty());
    }
}
