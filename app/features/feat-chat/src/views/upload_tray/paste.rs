//! What a paste into the message box brings: files, a picture, or a text too
//! long for one message.

use std::sync::Arc;

use gpui::{App, ClipboardItem, Context, OfferedImage};
use owncord_client::types::MAX_MESSAGE_CHARS;
use owncord_client::uploads::{
    LONG_TEXT_FILE, MAX_ATTACHMENTS, UploadData, UploadFile, takes_long_text,
};
use owncord_services::attach::{Pasted, coming_file, pasted, picture_file};
use owncord_services::uploads::{UploadDesk, files_at};

use super::{UploadTray, gate, take};

impl UploadTray {
    /// Takes the files or the picture of a paste; `false` leaves it to the
    /// message box.
    pub(in crate::views) fn paste(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let desk = UploadDesk::get(cx).is_some() && !self.locked();
        let Some(at) = self.at.filter(|_| desk) else {
            return false;
        };
        match pasted(item) {
            None => {
                let text = item.text().filter(|t| !t.trim().is_empty());
                return text.is_some_and(|t| self.paste_long_text(t, cx));
            }
            Some(Pasted::Files(paths)) => take(&self.models, at, files_at(paths), cx),
            Some(Pasted::Picture(image)) => {
                take(&self.models, at, vec![picture_file(image)], cx);
            }
        }
        true
    }

    /// Attaches a picture another program is still handing over.
    pub(in crate::views) fn paste_coming(
        &self,
        picture: OfferedImage,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(at) = self.at.filter(|_| UploadDesk::get(cx).is_some()) else {
            return false;
        };
        take(&self.models, at, vec![coming_file(picture, cx)], cx);
        true
    }

    /// Whether a text of `bytes` may go up as a file here and now.
    pub(in crate::views) fn takes_long_text(&self, bytes: usize, cx: &App) -> bool {
        let Some((at, desk)) = self.at.zip(UploadDesk::get(cx)) else {
            return false;
        };
        let gate = gate(&self.models, at, cx);
        gate.refused.is_none()
            && !self.locked()
            && takes_long_text(bytes, &gate.policy)
            && desk.actions.draft(at).len() < MAX_ATTACHMENTS
    }

    /// Attaches `text` as a file; `false`, and nothing changes, where it
    /// would not be taken.
    pub(in crate::views) fn attach_text(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.at.filter(|_| self.takes_long_text(text.len(), cx)) else {
            return false;
        };
        let file = UploadFile {
            name: LONG_TEXT_FILE.to_owned(),
            data: UploadData::Bytes(Arc::from(text.into_bytes())),
        };
        take(&self.models, at, vec![file], cx);
        true
    }

    /// A paste that makes the message too long becomes a file instead of a
    /// text that can never go. Where no file is taken it stays text.
    fn paste_long_text(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        let typed = self.composer.value(cx);
        let selected = self.composer.selected(cx);
        let left = [typed.get(..selected.start), typed.get(selected.end..)];
        let after: usize = left
            .into_iter()
            .flatten()
            .chain([text.as_str()])
            .map(|t| t.chars().count())
            .sum();
        after > MAX_MESSAGE_CHARS && self.attach_text(text, cx)
    }
}
