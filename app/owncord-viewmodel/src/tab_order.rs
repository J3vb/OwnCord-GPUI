//! The row of server tabs: the order the user gave it and the folders that
//! hold several servers under one tab (UI-155). Pure functions over the
//! places `layout.json` keeps; what each move does is ported from
//! J3vb/OwnCord `Client/src/lib/prefs/serverRailLayout.ts` (AGPL-3.0).

use std::sync::Arc;

use owncord_client::layout::{MAX_FOLDER_NAME_CHARS, TabFolder, TabPlace};

/// How many colours a folder can have.
pub const FOLDER_COLORS: u8 = 6;

/// A tab the user moves, or moves something to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabItem {
    /// The server with this key, in a folder or not.
    Server(Arc<str>),
    /// The folder with this id.
    Folder(u32),
}

impl TabItem {
    fn is(&self, place: &TabPlace) -> bool {
        match (self, place) {
            (Self::Server(key), TabPlace::Server(k)) => **key == **k,
            (Self::Folder(id), TabPlace::Folder(f)) => *id == f.id,
            _ => false,
        }
    }
}

/// Where a moved tab lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// To the left of the other.
    Before,
    /// To its right.
    After,
    /// With it: two servers become a folder.
    Into,
}

/// One change to the row of tabs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabEdit {
    /// Moves the first tab to a side of the second.
    Move(TabItem, TabItem, Side),
    /// Takes a server out of its folder, to the right of it.
    TakeOut(Arc<str>),
    /// Names a folder.
    Rename(u32, String),
    /// Colours a folder.
    Color(u32, u8),
    /// A folder's servers take its place.
    Ungroup(u32),
}

/// One tab as the bar draws it, by index in the list of open servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabSlot {
    /// A server.
    Server(usize),
    /// A folder with at least one open server.
    Folder(FolderSlot),
}

/// A folder's tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderSlot {
    /// Which folder.
    pub id: u32,
    /// Its name, empty without one.
    pub name: Arc<str>,
    /// Its colour, below [`FOLDER_COLORS`].
    pub color: u8,
    /// Its open servers, in order.
    pub servers: Vec<usize>,
}

impl TabSlot {
    /// The open servers under it.
    #[must_use]
    pub fn servers(&self) -> &[usize] {
        match self {
            Self::Server(at) => std::slice::from_ref(at),
            Self::Folder(folder) => &folder.servers,
        }
    }
}

/// The tabs of the `open` servers in the order of `places`; one that has no
/// place stands at the end.
#[must_use]
pub fn arranged(places: &[TabPlace], open: &[&str]) -> Vec<TabSlot> {
    let mut left: Vec<Option<&str>> = open.iter().map(|k| Some(*k)).collect();
    let mut take = |key: &String| {
        let at = left.iter().position(|k| *k == Some(key.as_str()))?;
        left[at] = None;
        Some(at)
    };
    let mut slots: Vec<TabSlot> = Vec::new();
    for place in places {
        match place {
            TabPlace::Server(key) => slots.extend(take(key).map(TabSlot::Server)),
            TabPlace::Folder(folder) => {
                let servers: Vec<usize> = folder.servers.iter().filter_map(&mut take).collect();
                if !servers.is_empty() {
                    slots.push(TabSlot::Folder(FolderSlot {
                        id: folder.id,
                        name: Arc::from(folder.name.as_str()),
                        color: folder.color.min(FOLDER_COLORS - 1),
                        servers,
                    }));
                }
            }
        }
    }
    let rest = left.iter().enumerate().filter(|(_, k)| k.is_some());
    slots.extend(rest.map(|(at, _)| TabSlot::Server(at)));
    slots
}

/// `places` of the servers `here`, then the `added` ones in the order and the
/// folders of `found`.
pub(crate) fn joined(
    places: &[TabPlace],
    here: &[&str],
    found: &[TabPlace],
    added: &[&str],
) -> Vec<TabPlace> {
    let mut row = reconciled(places, here);
    let ids = row.iter().filter_map(|p| match p {
        TabPlace::Folder(f) => Some(f.id),
        TabPlace::Server(_) => None,
    });
    let mut next = ids.max().map_or(1, |id| id.saturating_add(1));
    let mut come = reconciled(found, added);
    for place in &mut come {
        if let TabPlace::Folder(folder) = place {
            folder.id = next;
            next = next.saturating_add(1);
        }
    }
    row.append(&mut come);
    row
}

/// `places` with exactly the servers `known`: one twice or unknown goes, a
/// new one stands at the end, an empty folder goes too.
fn reconciled(places: &[TabPlace], known: &[&str]) -> Vec<TabPlace> {
    let mut left: Vec<&str> = known.to_vec();
    let mut take = |key: &String| {
        let at = left.iter().position(|k| *k == key.as_str());
        at.map(|at| left.remove(at)).is_some()
    };
    let mut out = Vec::new();
    for place in places {
        let mut place = place.clone();
        match &mut place {
            TabPlace::Server(key) if !take(key) => continue,
            TabPlace::Server(_) => {}
            TabPlace::Folder(folder) => folder.servers.retain(&mut take),
        }
        if !place.servers().is_empty() {
            out.push(place);
        }
    }
    out.extend(left.iter().map(|k| TabPlace::Server((*k).to_owned())));
    out
}

/// `places` of the servers `known` after `edit`; an edit about a tab that is
/// gone changes nothing.
pub(crate) fn edited(places: &[TabPlace], known: &[&str], edit: &TabEdit) -> Vec<TabPlace> {
    let mut row = reconciled(places, known);
    match edit {
        TabEdit::Move(item, to, _) if item == to => {}
        TabEdit::Move(TabItem::Server(key), to, side) => {
            return move_server(&row, key, to, *side).unwrap_or(row);
        }
        TabEdit::Move(item @ TabItem::Folder(_), to, side) => {
            return move_folder(&row, item, to, *side).unwrap_or(row);
        }
        TabEdit::TakeOut(key) => {
            let holder = holder_of(&row, key).map(TabItem::Folder);
            if let Some(holder) = holder {
                let last = place_of(&row, &holder).is_some_and(|at| row[at].servers().len() == 1);
                let edit = if last {
                    let TabItem::Folder(id) = holder else {
                        return row;
                    };
                    TabEdit::Ungroup(id)
                } else {
                    TabEdit::Move(TabItem::Server(Arc::clone(key)), holder, Side::After)
                };
                return edited(&row, known, &edit);
            }
        }
        TabEdit::Rename(id, name) => {
            if let Some(folder) = folder_mut(&mut row, *id) {
                let name = name.trim().chars().take(MAX_FOLDER_NAME_CHARS);
                folder.name = name.collect::<String>().trim_end().to_owned();
            }
        }
        TabEdit::Color(id, color) => {
            if let Some(folder) = folder_mut(&mut row, *id) {
                folder.color = (*color).min(FOLDER_COLORS - 1);
            }
        }
        TabEdit::Ungroup(id) => {
            if let Some(at) = place_of(&row, &TabItem::Folder(*id)) {
                let loose = row[at].servers().to_vec();
                row.splice(at..=at, loose.into_iter().map(TabPlace::Server));
            }
        }
    }
    row
}

fn place_of(row: &[TabPlace], item: &TabItem) -> Option<usize> {
    row.iter().position(|p| item.is(p))
}

fn folder_mut(row: &mut [TabPlace], id: u32) -> Option<&mut TabFolder> {
    row.iter_mut().find_map(|p| match p {
        TabPlace::Folder(f) if f.id == id => Some(f),
        _ => None,
    })
}

/// The folder the server `key` is in.
fn holder_of(row: &[TabPlace], key: &str) -> Option<u32> {
    row.iter().find_map(|p| match p {
        TabPlace::Folder(f) if f.servers.iter().any(|s| s == key) => Some(f.id),
        _ => None,
    })
}

fn move_server(row: &[TabPlace], key: &str, to: &TabItem, side: Side) -> Option<Vec<TabPlace>> {
    let known = |p: &TabPlace| p.servers().iter().any(|s| s == key);
    if !row.iter().any(known) {
        return None;
    }
    let mut rest: Vec<TabPlace> = row.to_vec();
    for place in &mut rest {
        if let TabPlace::Folder(f) = place {
            f.servers.retain(|s| s != key);
        }
    }
    // An empty folder stays until the target is found: it may be the target.
    rest.retain(|p| !matches!(p, TabPlace::Server(k) if k == key));
    let after = usize::from(side != Side::Before);
    match to {
        TabItem::Server(target) if holder_of(&rest, target).is_some() => {
            let id = holder_of(&rest, target)?;
            let folder = folder_mut(&mut rest, id)?;
            let at = folder.servers.iter().position(|s| **s == **target)?;
            folder.servers.insert(at + after, key.to_owned());
        }
        TabItem::Folder(id) if side == Side::Into => {
            folder_mut(&mut rest, *id)?.servers.push(key.to_owned());
        }
        TabItem::Server(target) if side == Side::Into => {
            let at = place_of(&rest, to)?;
            let ids = row.iter().filter_map(|p| match p {
                TabPlace::Folder(f) => Some(f.id),
                TabPlace::Server(_) => None,
            });
            rest[at] = TabPlace::Folder(TabFolder {
                id: ids.max().map_or(1, |id| id.saturating_add(1)),
                servers: vec![target.to_string(), key.to_owned()],
                ..TabFolder::default()
            });
        }
        _ => {
            let at = place_of(&rest, to)?;
            rest.insert(at + after, TabPlace::Server(key.to_owned()));
        }
    }
    rest.retain(|p| !p.servers().is_empty());
    Some(rest)
}

/// A folder only moves among the tabs, never into another one.
fn move_folder(
    row: &[TabPlace],
    item: &TabItem,
    to: &TabItem,
    side: Side,
) -> Option<Vec<TabPlace>> {
    let holder = match to {
        TabItem::Server(key) => holder_of(row, key).map(TabItem::Folder),
        TabItem::Folder(_) => None,
    };
    let to = holder.as_ref().unwrap_or(to);
    if to == item {
        return None;
    }
    let mut rest = row.to_vec();
    let moved = rest.remove(place_of(row, item)?);
    let at = place_of(&rest, to)?;
    rest.insert(at + usize::from(side != Side::Before), moved);
    Some(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [&str; 4] = ["a", "b", "c", "d"];

    fn server(key: &str) -> TabItem {
        TabItem::Server(key.into())
    }

    /// "a [b c] d", the way the assertions read a row.
    fn shown(row: &[TabPlace]) -> String {
        let part = |p: &TabPlace| match p {
            TabPlace::Server(k) => k.clone(),
            TabPlace::Folder(f) => format!("[{}]", f.servers.join(" ")),
        };
        row.iter().map(part).collect::<Vec<_>>().join(" ")
    }

    fn after(edits: &[TabEdit]) -> Vec<TabPlace> {
        let start = edited(&[], &ALL, &TabEdit::Ungroup(0));
        (edits.iter()).fold(start, |row, edit| edited(&row, &ALL, edit))
    }

    fn put(key: &str, to: TabItem, side: Side) -> TabEdit {
        TabEdit::Move(server(key), to, side)
    }

    #[test]
    fn servers_move_and_group() {
        use Side::{After, Before, Into};
        let group = put("c", server("b"), Into);
        let folder = || TabItem::Folder(1);
        for (edits, row) in [
            (vec![], "a b c d"),
            (vec![put("d", server("b"), Before)], "a d b c"),
            (vec![put("a", server("d"), After)], "b c d a"),
            (vec![put("a", server("a"), Into)], "a b c d"),
            (vec![group.clone()], "a [b c] d"),
            (vec![group.clone(), put("a", folder(), Into)], "[b c a] d"),
            (
                vec![group.clone(), put("a", server("c"), Before)],
                "[b a c] d",
            ),
            (
                vec![group.clone(), put("d", server("b"), Into)],
                "a [b d c]",
            ),
            (
                vec![group.clone(), put("c", server("b"), Before)],
                "a [c b] d",
            ),
            (
                vec![group.clone(), put("b", server("a"), Before)],
                "b a [c] d",
            ),
            (
                vec![group.clone(), TabEdit::TakeOut("b".into())],
                "a [c] b d",
            ),
            (vec![group.clone(), TabEdit::Ungroup(1)], "a b c d"),
            (
                vec![group.clone(), put("b", server("a"), Into)],
                "[a b] [c] d",
            ),
        ] {
            assert_eq!(shown(&after(&edits)), row, "{edits:?}");
        }
        // The last one out leaves no folder behind, and keeps its place.
        let out = |k: &str| TabEdit::TakeOut(k.into());
        assert_eq!(shown(&after(&[group, out("b"), out("c")])), "a c b d");
    }

    #[test]
    fn folders_move_among_the_tabs_and_keep_their_look() {
        let group = put("c", server("b"), Side::Into);
        let second = put("a", server("d"), Side::Into);
        let to_end = TabEdit::Move(TabItem::Folder(1), server("d"), Side::After);
        assert_eq!(shown(&after(&[group.clone(), to_end])), "a d [b c]");
        // On a server in a folder, or on the folder: beside that folder.
        for to in [server("a"), TabItem::Folder(2)] {
            let row = [
                group.clone(),
                second.clone(),
                TabEdit::Move(TabItem::Folder(1), to, Side::Into),
            ];
            assert_eq!(shown(&after(&row)), "[d a] [b c]");
        }
        let long = format!("  {}", "x".repeat(40));
        let row = after(&[
            group,
            TabEdit::Rename(1, long),
            TabEdit::Color(1, 9),
            TabEdit::Rename(7, "nobody".into()),
        ]);
        let TabPlace::Folder(folder) = &row[1] else {
            panic!("a folder");
        };
        assert_eq!(folder.name, "x".repeat(MAX_FOLDER_NAME_CHARS));
        assert_eq!(folder.color, FOLDER_COLORS - 1);
    }

    /// Edge case: a folder that comes along has the id of one that is here.
    #[test]
    fn an_import_puts_its_tabs_behind_the_ones_here() {
        let group = |a: &str, b: &str| put(b, server(a), Side::Into);
        let here = edited(&[], &["a", "b"], &group("a", "b"));
        let found = edited(&[], &["c", "a", "d", "e"], &group("d", "e"));
        let row = joined(&here, &["a", "b", "z"], &found, &["c", "d", "e", "f"]);
        assert_eq!(shown(&row), "[a b] z c [d e] f");
        let ids: Vec<_> = (row.iter())
            .filter_map(|p| match p {
                TabPlace::Folder(f) => Some(f.id),
                TabPlace::Server(_) => None,
            })
            .collect();
        assert_eq!(ids, [1, 2]);
        assert_eq!(shown(&joined(&[], &[], &found, &["e", "c"])), "c [e]");
    }

    /// Edge cases: a server that is gone, one that is new, one that is not
    /// open now, and a file that names one twice.
    #[test]
    fn the_row_follows_the_servers_there_are() {
        let group = put("c", server("b"), Side::Into);
        let row = after(&[group]);
        let slots = arranged(&row, &["d", "new", "c"]);
        let folder = TabSlot::Folder(FolderSlot {
            id: 1,
            name: "".into(),
            color: 0,
            servers: vec![2],
        });
        assert_eq!(slots, [folder, TabSlot::Server(0), TabSlot::Server(1)]);
        assert_eq!(arranged(&row, &["a"]), [TabSlot::Server(0)]);

        let gone = TabEdit::Move(server("zz"), server("a"), Side::Before);
        assert_eq!(shown(&edited(&row, &["a", "d", "e"], &gone)), "a d e");
        let mut twice = row.clone();
        twice.push(TabPlace::Server("b".into()));
        assert_eq!(arranged(&twice, &["b"]).len(), 1);
        assert_eq!(shown(&reconciled(&twice, &ALL)), "a [b c] d");
    }
}
