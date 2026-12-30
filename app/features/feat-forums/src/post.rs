//! What a row says about its post, in words.
//!
//! The rules are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/forums/{postRowParts,forumBoardRow}.ts`.

use gpui::{App, Entity, SharedString};
use owncord_client::types::{ChannelId, ForumBoard, SessionId, ThreadRow, UserId};
use owncord_services::{Spot, member_picture};
use owncord_ui::forum_tag::tag_labels;
use owncord_ui::rich_text::one_line;
use owncord_ui::streamer;
use owncord_ui::{AvatarPicture, Key, Text, UserText};
use owncord_viewmodel::{ViewModels, now_unix, parse_rfc3339};

use crate::names::{LineResolve, Names};

/// A post, ready to draw.
pub(crate) struct PostText {
    pub(crate) id: ChannelId,
    pub(crate) title: SharedString,
    pub(crate) locked: bool,
    pub(crate) archived: bool,
    pub(crate) tags: Vec<SharedString>,
    /// The start of the opening message, or what stands for it.
    pub(crate) preview: SharedString,
    /// The preview is not the author's words.
    pub(crate) stand_in: bool,
    pub(crate) author: SharedString,
    pub(crate) picture: Option<AvatarPicture>,
    pub(crate) replies: u32,
    pub(crate) last: SharedString,
    /// Messages not read, on a post the user follows.
    pub(crate) unread: Option<u32>,
}

/// Who wrote the post `t`.
pub(crate) fn author(t: &ThreadRow) -> Option<UserId> {
    let opening = t.post.as_ref().and_then(|p| p.opening.as_ref());
    t.owner.or_else(|| opening.and_then(|o| o.author))
}

impl PostText {
    /// `without`: the blocked people whose words do not show.
    pub(crate) fn of(
        t: &ThreadRow,
        session: SessionId,
        board: Option<&ForumBoard>,
        without: &[UserId],
        names: &Names,
        models: &Entity<ViewModels>,
        cx: &App,
    ) -> Self {
        let post = t.post.as_deref();
        let opening = post.and_then(|p| p.opening.as_ref());
        let (preview, stand_in) = match opening {
            Some(o) if !o.deleted && o.author.is_some_and(|by| without.contains(&by)) => {
                (Text::new(Key::BlockedMessage).resolve(), true)
            }
            Some(o) if !o.deleted => {
                let line = one_line(&o.preview, &LineResolve { names, models, cx });
                if line.trim().is_empty() && o.has_files {
                    (Text::new(Key::ForumAttachment).resolve(), true)
                } else {
                    (line, false)
                }
            }
            _ => (Text::new(Key::ForumOpeningDeleted).resolve(), true),
        };
        let m = models.read(cx);
        let by = author(t);
        let spot = Spot("forum-posts", t.id.get());
        let picture = by.and_then(|user| member_picture(m, session, user, spot, cx));
        let author = (by.and_then(|id| names.user(id))).map_or_else(
            || Text::new(Key::ForumUnknownUser).resolve(),
            |name| UserText::new(name.clone()).0,
        );
        let last = t.last_message_at.as_deref().unwrap_or(&t.created_at);
        Self {
            id: t.id,
            title: streamer::line(&t.name, cx).0,
            locked: t.locked,
            archived: t.archived,
            tags: (post.zip(board)).map_or_else(Vec::new, |(p, b)| tag_labels(b, &p.tags)),
            preview,
            stand_in,
            author,
            picture,
            replies: t.replies(),
            last: parse_rfc3339(last)
                .map(|unix| ago_text(now_unix().saturating_sub(unix)))
                .unwrap_or_default(),
            unread: (t.following == Some(true))
                .then(|| m.activity.read(cx).unread(session, t.id).0),
        }
    }

    /// "Mira · 3 replies · 4 min ago".
    pub(crate) fn detail(&self) -> SharedString {
        let mut line = format!("{} \u{b7} {}", self.author, replies_text(self.replies));
        if !self.last.is_empty() {
            line.push_str(" \u{b7} ");
            line.push_str(&self.last);
        }
        line.into()
    }
}

/// How long ago a post was last answered ("4 min ago"), `seconds` back.
fn ago_text(seconds: i64) -> SharedString {
    let (key, unit) = match seconds {
        ..60 => return Text::new(Key::ForumAgoNow).resolve(),
        60..3600 => (Key::ForumAgoMinutes, 60),
        3600..86_400 => (Key::ForumAgoHours, 3600),
        _ => (Key::ForumAgoDays, 86_400),
    };
    Text::new(key)
        .arg("count", (seconds / unit).to_string())
        .resolve()
}

/// "3 replies", or that there is none.
pub(crate) fn replies_text(replies: u32) -> SharedString {
    match replies {
        0 => Text::new(Key::ForumNoReplies),
        1 => Text::new(Key::ThreadReplyOne),
        n => Text::new(Key::ThreadReplies).arg("n", n.to_string()),
    }
    .resolve()
}

#[cfg(test)]
mod tests {

    use std::sync::Arc;

    use gpui::TestAppContext;
    use owncord_client::types::{DeltaGroup, DeltaKind, MemberRow, Rev, UserId};
    use owncord_viewmodel::fixtures;

    use super::*;

    #[test]
    fn how_long_ago_is_written_short() {
        let read = |seconds| ago_text(seconds).to_string();
        assert_eq!(
            [-5, 59, 60, 3599, 3600, 86_400 * 40].map(read),
            [
                "just now",
                "just now",
                "1 min ago",
                "59 min ago",
                "1 h ago",
                "40 d ago"
            ]
        );
    }

    /// While streaming, an invite that opens a post does not name its server.
    #[gpui::test]
    fn an_invite_in_a_preview_hides_its_server_while_streaming(cx: &mut TestAppContext) {
        let session = SessionId::new(1).unwrap();
        let line = |cx: &mut App| {
            let models = fixtures::models(cx);
            fixtures::load(&models, session, 1, cx);
            let post = serde_json::from_value(serde_json::json!({
                "id": 50, "parent_id": 2, "name": "Come", "starter_message_id": null,
                "owner_id": 2, "archived": false, "locked": false,
                "auto_archive_minutes": 1440, "message_count": 1,
                "created_at": "2026-12-20T08:00:00Z", "last_message_at": null,
                "post": {"tag_ids": [], "first_message": {
                    "id": 5, "author_id": 2, "deleted": false, "has_attachments": false,
                    "preview": "owncord://invite/abc?host=chat.example"
                }}
            }));
            let post = ThreadRow::from_wire(&post.unwrap(), None);
            let names = Names::of(models.read(cx), cx);
            PostText::of(&post, session, None, &[], &names, &models, cx).preview
        };
        assert_eq!(cx.update(line), "Join chat.example");
        cx.update(|cx| owncord_ui::streamer::set(true, cx));
        assert_eq!(cx.update(line), "Join with an invite link");
    }

    /// A post by one person that opens with the words of somebody blocked.
    #[gpui::test]
    fn the_words_of_somebody_blocked_do_not_show(cx: &mut TestAppContext) {
        let session = SessionId::new(1).unwrap();
        cx.update(|cx| {
            let models = fixtures::models(cx);
            fixtures::load(&models, session, 1, cx);
            let post = serde_json::from_value(serde_json::json!({
                "id": 50, "parent_id": 2, "name": "Come", "starter_message_id": null,
                "owner_id": 2, "archived": false, "locked": false,
                "auto_archive_minutes": 1440, "message_count": 1,
                "created_at": "2026-12-20T08:00:00Z", "last_message_at": null,
                "post": {"tag_ids": [], "first_message": {
                    "id": 5, "author_id": 3, "deleted": false, "has_attachments": false,
                    "preview": "hello"
                }}
            }));
            let post = ThreadRow::from_wire(&post.unwrap(), None);
            let names = Names::of(models.read(cx), cx);
            let says = |without: &[UserId]| {
                PostText::of(&post, session, None, without, &names, &models, cx).preview
            };
            assert_eq!(author(&post), UserId::new(2));
            assert_eq!(says(&[]), "hello");
            assert_eq!(says(&[UserId::new(3).unwrap()]), "Blocked message");
        });
    }

    /// A post is shown with its author's own picture, once they have one.
    #[gpui::test]
    fn a_post_has_the_picture_of_its_author(cx: &mut TestAppContext) {
        let session = SessionId::new(1).unwrap();
        let author = UserId::new(2).unwrap();
        cx.update(|cx| {
            let models = fixtures::models(cx);
            fixtures::load(&models, session, 1, cx);
            let post = serde_json::from_value(serde_json::json!({
                "id": 50, "parent_id": 2, "name": "Dark mode", "starter_message_id": null,
                "owner_id": author.get(), "archived": false, "locked": false,
                "auto_archive_minutes": 1440, "message_count": 1,
                "created_at": "2026-12-20T08:00:00Z", "last_message_at": null
            }));
            let post = ThreadRow::from_wire(&post.unwrap(), None);
            let has_picture = |cx: &App| {
                let names = Names::of(models.read(cx), cx);
                PostText::of(&post, session, None, &[], &names, &models, cx)
                    .picture
                    .is_some()
            };
            assert!(!has_picture(cx));
            let mut row = MemberRow::new(author, "fox");
            row.avatar = Some(Arc::from("/api/v1/files/face2"));
            let kind = DeltaKind::MemberChanged { row: Arc::new(row) };
            let group = DeltaGroup::new(session, Rev(2), vec![kind]);
            models.update(cx, |m, cx| m.apply_group(group, cx));
            assert!(has_picture(cx));
        });
    }
}
