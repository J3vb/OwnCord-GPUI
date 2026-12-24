//! What a search result says: its words with the mentions by name, and the
//! conversation it was found in.

use std::rc::Rc;

use gpui::App;
use owncord_ui::{Key, Text};
use owncord_viewmodel::{HitGroup, Preview, hit_preview};

use super::memo::Memo;
use super::messages::Quotes;
use super::plain::{SayTime, one_line, worded};
use super::rich::NameIndex;
use super::shell::ServerShell;

/// The words of the hits, worked out once.
#[derive(Default)]
pub(super) struct HitWords {
    /// Each text as one line, its mentions and times still tokens.
    lines: Quotes,
    /// Each line as shown, by the words searched for.
    previews: Memo<(String, Vec<String>), Rc<Preview>>,
}

impl HitWords {
    /// `content` (markup) as a result shows it, with `terms` marked.
    pub(super) fn preview(
        &self,
        content: &str,
        terms: &[String],
        names: &NameIndex,
        time: SayTime<'_>,
    ) -> Rc<Preview> {
        let line = self
            .lines
            .get(content, |_| true, || one_line(content).into());
        let key = (worded(&line, names, time), terms.to_vec());
        self.previews
            .get(&key, |_| true, || Rc::new(hit_preview(&key.0, terms)))
    }
}

/// The header over `group`: a direct message by its title, which the server
/// does not send, and anything else as a channel.
pub(super) fn group_header(shell: &ServerShell, group: &HitGroup, cx: &App) -> Text {
    let session = shell.search_session();
    let dm =
        session.and_then(|s| super::dm_data::dm_title(shell.models.read(cx), s, group.channel, cx));
    let count = group.hits.len().to_string();
    let text = match dm {
        Some(title) => Text::new(Key::SearchGroupDirect).arg("name", title),
        // One that was closed since.
        None if group.name.is_empty() => {
            let name = Text::new(Key::SearchClosedDirect).resolve();
            Text::new(Key::SearchGroupDirect).arg("name", name)
        }
        None => Text::new(Key::SearchGroupHeader).arg("name", group.name.clone()),
    };
    text.arg("count", count)
}
