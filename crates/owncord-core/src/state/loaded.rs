//! Changes to loaded messages that come without a frame for each: a sticker
//! deleted from the server.

use std::sync::Arc;

use owncord_proto::payloads::WireSticker;

use super::DomainState;
use crate::delta::DeltaKind;
use crate::rows::MessageRow;

impl DomainState {
    /// `sticker_update`: the server's stickers. One that was deleted leaves
    /// the loaded messages too; they keep its name (D-216).
    pub fn apply_sticker_update(&mut self, list: &[WireSticker]) -> Vec<DeltaKind> {
        let before = self.server.stickers();
        let gone = |id: i64| before.iter().any(|s| s.id == id) && list.iter().all(|s| s.id != id);
        let clear = |row: &mut Arc<MessageRow>| {
            let shown = row.sticker.as_ref().and_then(|s| s.id);
            let clears = shown.is_some_and(gone);
            if clears && let Some(sticker) = &mut Arc::make_mut(row).sticker {
                sticker.id = None;
            }
            clears
        };
        let mut out = self.server.apply_stickers(list);
        for (window, win) in &mut self.windows {
            for row in win.rows.values_mut() {
                if clear(row) {
                    out.push(DeltaKind::MessageReplaced {
                        window: *window,
                        row: Arc::clone(row),
                    });
                }
            }
            for row in win.held_live.values_mut() {
                clear(row);
            }
        }
        out
    }
}
