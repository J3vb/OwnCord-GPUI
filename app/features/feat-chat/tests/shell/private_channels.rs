//! The lock on the icon of a channel that not everyone sees (UI-174).

use owncord_client::types::{ChannelKind, DeltaKind};

use super::*;

/// The sample channels, with `private` as `kind` and not for everyone.
fn tree(private: i64, kind: ChannelKind) -> DeltaKind {
    let all = fixtures::channels();
    let channels = all.iter().map(|c| {
        let mut c = (**c).clone();
        if c.id == ch(private) {
            (c.kind, c.private) = (kind, true);
        }
        Arc::new(c)
    });
    DeltaKind::ChannelTreeChanged {
        channels: channels.collect(),
    }
}

/// Every kind has it, on the lower corner of the icon before the name; the
/// channels everybody sees have none.
#[gpui::test]
fn every_kind_of_private_channel_has_a_lock(cx: &mut TestAppContext) {
    const GAMES: i64 = 2;
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    assert!(vcx.debug_bounds("channel-private").is_none());
    let kinds = [
        ChannelKind::Text,
        ChannelKind::Announcement,
        ChannelKind::Forum,
        ChannelKind::Voice,
    ];
    for (rev, kind) in (70..).zip(kinds) {
        apply(&models, &mut vcx, rev, tree(GAMES, kind));
        let row = bounds(&mut vcx, "channel-2");
        let lock = bounds(&mut vcx, "channel-private");
        assert!(row.contains(&lock.origin), "{kind:?}");
        assert!(row.contains(&lock.bottom_right()), "{kind:?}: not cut");
        assert!(lock.center().y > row.center().y, "{kind:?}");
        assert!(lock.right() < row.left() + px(40.), "before the name");
    }
}

/// The header of the open channel has the same icon.
#[gpui::test]
fn the_header_has_the_lock_too(cx: &mut TestAppContext) {
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(640.), px(480.)));
    // The list is folded here: what shows is the header.
    assert!(vcx.debug_bounds("channel-1").is_none());
    let tree = tree(fixtures::GENERAL, ChannelKind::Text);
    apply(&models, &mut vcx, 70, tree);
    let lock = bounds(&mut vcx, "channel-private");
    let title = bounds(&mut vcx, "main-title");
    assert!(lock.right() <= title.left() && lock.bottom() > title.center().y);
}
