//! Other systems name no players.

use super::PlayingSong;

#[expect(clippy::unused_async, reason = "the others wait for the system")]
pub(super) async fn playing_songs(_skip: fn(&str) -> bool) -> Option<Vec<PlayingSong>> {
    Some(Vec::new())
}
