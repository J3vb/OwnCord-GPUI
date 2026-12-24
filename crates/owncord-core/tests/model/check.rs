//! What must hold once everything arrived.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use owncord_core::{HistoryEdge, MessageKey, MessageRow, ReplySnippet, RowState, WindowKey};

use crate::client::{Client, chan};
use crate::world::{Channel, Kind, ME, Msg, World};

type Checked = Result<(), String>;

macro_rules! ensure {
    ($ok:expr, $($why:tt)*) => {
        if !$ok {
            return Err(format!($($why)*));
        }
    };
}

/// The server's stored time as the client keeps one.
fn stored(t: &str) -> String {
    format!("{}Z", t.replace(' ', "T"))
}

fn row(w: &World, c: &Channel, r: &MessageRow, id: i64, m: &Msg) -> Checked {
    ensure!(r.author.get() == m.author, "author of {id}");
    ensure!(
        *r.content == *m.text,
        "text of {id}: {:?}, not {:?}",
        r.content,
        m.text
    );
    let edited = m.edited.as_deref().map(stored);
    let shown = r.edited_at.as_deref().map(stored);
    ensure!(
        shown.is_some() == edited.is_some(),
        "edit of {id}: {shown:?}, not {edited:?}"
    );
    ensure!(r.pinned == m.pinned, "pin of {id}: {}", r.pinned);
    let thread = m.thread.filter(|t| w.channels.contains_key(t));
    ensure!(
        r.thread.map(|t| t.get()) == thread,
        "thread of {id}: {:?}, not {thread:?}",
        r.thread
    );
    let shown: BTreeMap<&str, _> = r
        .reactions
        .iter()
        .map(|x| (&*x.emoji, (x.count as usize, x.me)))
        .collect();
    let real: BTreeMap<&str, _> = m
        .reactions
        .iter()
        .map(|(e, by)| (e.as_str(), (by.len(), by.contains(&ME))))
        .collect();
    ensure!(shown == real, "reactions of {id}: {shown:?}, not {real:?}");
    ensure!(
        r.reply.as_ref().map(|p| p.id.get()) == m.reply_to,
        "reply of {id}"
    );
    if let Some(p) = r.reply.as_ref()
        && let Some(snippet) = &p.snippet
    {
        let live = c.msgs.contains_key(&p.id.get());
        let shown = !matches!(snippet, ReplySnippet::Deleted);
        ensure!(
            live == shown,
            "{id} answers {}, live: {live}, shown: {shown}",
            p.id.get()
        );
    }
    ensure!(r.poll.is_some() == m.poll.is_some(), "poll of {id}");
    if let (Some(p), Some(real)) = (&r.poll, &m.poll) {
        let counts: Vec<usize> = p
            .answers
            .iter()
            .map(|a| usize::try_from(a.count).unwrap())
            .collect();
        let want = vec![real.count(1), real.count(2)];
        ensure!(counts == want, "votes of {id}: {counts:?}, not {want:?}");
        ensure!(p.ended == real.ended, "end of poll {id}");
        let mine = p.answers.iter().position(|a| a.mine).map(|i| i as i64 + 1);
        let want = real.votes.get(&ME).copied();
        ensure!(mine == want, "own vote on {id}: {mine:?}, not {want:?}");
    }
    Ok(())
}

/// The open window `ch`. With `present` it must reach the newest message.
pub fn window(c: &Client, w: &World, ch: i64, present: bool) -> Checked {
    let Some(truth) = w.channels.get(&ch) else {
        return Ok(());
    };
    let key = WindowKey(chan(ch));
    let rows = c.view.windows.get(&key).ok_or("no window")?;
    ensure!(c.view.stale.get(&key) != Some(&true), "{ch} is stale");
    let (older, newer) = c.view.history.get(&key).copied().unwrap_or_default();
    ensure!(
        older != HistoryEdge::Loading && newer != HistoryEdge::Loading,
        "{ch} still loads"
    );
    let ids = c.ids(ch);
    let real: Vec<i64> = match (ids.first(), ids.last()) {
        (Some(a), Some(b)) if a <= b => truth.msgs.range(a..=b).map(|(id, _)| *id).collect(),
        _ => Vec::new(),
    };
    ensure!(ids == real, "{ch} shows {ids:?}, not {real:?}");
    let (first, last) = (truth.msgs.keys().next(), truth.msgs.keys().next_back());
    if older == HistoryEdge::End {
        ensure!(
            ids.first() == first,
            "{ch} starts at {:?}, not {first:?}",
            ids.first()
        );
    }
    if newer == HistoryEdge::End {
        ensure!(
            ids.last() == last,
            "{ch} ends at {:?}, not {last:?}",
            ids.last()
        );
    }
    ensure!(
        !present || newer == HistoryEdge::End,
        "{ch} is not at the present: {newer:?}"
    );
    for r in rows {
        if let MessageKey::Server(id) = r.key {
            row(w, truth, r, id.get(), &truth.msgs[&id.get()])?;
        }
    }
    Ok(())
}

/// Nothing sent here is lost or shown twice.
pub fn outbox(c: &Client, receipts: &BTreeMap<String, i64>) -> Checked {
    let mut shown = Vec::new();
    for ch in c.open() {
        for r in c
            .view
            .windows
            .get(&WindowKey(chan(ch)))
            .into_iter()
            .flatten()
        {
            if let MessageKey::Local(id) = r.key {
                ensure!(c.sent.contains(&id), "{id:?} is no message of the viewer");
                ensure!(!receipts.contains_key(&id.to_string()), "{id:?} was stored");
                ensure!(r.state != RowState::Pending, "{id:?} still waits");
                shown.push(id);
            }
        }
    }
    Ok(())
}

/// The threads the viewer follows, and those under a row on screen, are as
/// they are.
pub fn threads(c: &Client, w: &World, silent: &BTreeSet<i64>) -> Checked {
    let known: BTreeMap<i64, _> = c.view.threads.iter().map(|t| (t.id.get(), t)).collect();
    for (id, t) in w.threads() {
        let Kind::Thread { parent, starter } = t.kind else {
            continue;
        };
        if silent.contains(&id) {
            continue;
        }
        let main = c.panes.borrow().main_channel == Some(chan(parent));
        let heard = t.followed || main && c.ids(parent).contains(&starter);
        match known.get(&id) {
            Some(k) if heard => {
                ensure!(
                    k.message_count as usize == t.msgs.len(),
                    "replies in {id}: {}, not {}",
                    k.message_count,
                    t.msgs.len()
                );
                ensure!(
                    k.following.unwrap_or(false) == t.followed,
                    "follow of {id}: {:?}, not {}",
                    k.following,
                    t.followed
                );
            }
            Some(_) => {}
            None => ensure!(!t.followed, "{id} is followed and not known"),
        }
    }
    for (id, k) in known {
        let gone = !w.channels.contains_key(&id) && !silent.contains(&id);
        ensure!(!gone || k.following != Some(true), "thread {id} is gone");
    }
    Ok(())
}

/// The counters, right after the server said them all.
pub fn unread(c: &Client, w: &World, silent: &BTreeSet<i64>) -> Checked {
    for (id, t) in &w.channels {
        if silent.contains(id) || matches!(t.kind, Kind::Thread { .. }) && !t.followed {
            continue;
        }
        let u = c.view.unread.get(&chan(*id)).copied().unwrap_or_default();
        let (shown, real) = (
            (u.unread as usize, u.mentions as usize),
            (t.unread(), t.mentions()),
        );
        ensure!(shown == real, "unread in {id}: {shown:?}, not {real:?}");
    }
    Ok(())
}

/// The counters as they came in one by one: what a channel not on screen
/// gets says that something is new, not how much, and not what was deleted.
pub fn marked(c: &Client, w: &World, silent: &BTreeSet<i64>) -> Checked {
    for (id, t) in &w.channels {
        if silent.contains(id) || matches!(t.kind, Kind::Thread { .. }) && !t.followed {
            continue;
        }
        let u = c.view.unread.get(&chan(*id)).copied().unwrap_or_default();
        ensure!(
            u.unread > 0 || t.unread() == 0,
            "{id} has {} unread and no mark",
            t.unread()
        );
        ensure!(
            u.mentions as usize == t.mentions(),
            "mentions in {id}: {}, not {}",
            u.mentions,
            t.mentions()
        );
    }
    Ok(())
}

/// Two lists of rows are the same.
pub fn same(a: &[Arc<MessageRow>], b: &[Arc<MessageRow>]) -> Checked {
    let keys = |l: &[Arc<MessageRow>]| l.iter().map(|r| r.key).collect::<Vec<_>>();
    ensure!(keys(a) == keys(b), "{:?} and {:?}", keys(a), keys(b));
    for (a, b) in a.iter().zip(b) {
        let said = |r: &MessageRow| {
            let reply = r.reply.as_ref().map(|p| p.snippet.clone());
            format!(
                "{} {:?} {:?} {:?} {:?}",
                r.content, r.edited_at, r.reactions, r.poll, reply
            )
        };
        ensure!(a == b, "{:?}: {} and {}", a.key, said(a), said(b));
    }
    Ok(())
}

/// Both views show the same.
pub fn merged(c: &Client) -> Checked {
    let (a, b) = (&c.view, &c.merged);
    for (w, rows) in &a.windows {
        let other = b.windows.get(w).map(Vec::as_slice).unwrap_or_default();
        same(rows, other).map_err(|e| format!("{w:?}, merged: {e}"))?;
    }
    ensure!(
        a.stale == b.stale,
        "stale: {:?}, merged {:?}",
        a.stale,
        b.stale
    );
    ensure!(
        a.history == b.history,
        "edges: {:?}, merged {:?}",
        a.history,
        b.history
    );
    ensure!(
        a.unread == b.unread,
        "unread: {:?}, merged {:?}",
        a.unread,
        b.unread
    );
    ensure!(
        a.threads == b.threads,
        "threads: {:?}, merged {:?}",
        a.threads,
        b.threads
    );
    ensure!(a.dms == b.dms, "DMs: {:?}, merged {:?}", a.dms, b.dms);
    Ok(())
}
