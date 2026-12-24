//! What lights a server tab's unread dot.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{AppContext as _, TestAppContext};
use owncord_client::types::{
    ChannelKind, ChannelRow, DeltaGroup, DeltaKind, NotificationLevel, Rev, UnreadRow,
};
use owncord_viewmodel::{TimeZone, ViewModels};

use super::{ch, channel, sid};

/// A voice channel's row draws no plain unread, so neither does the server:
/// only the mentions in its chat count.
#[gpui::test]
fn a_voice_channels_chat_lights_no_dot(cx: &mut TestAppContext) {
    let models = cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
    let mut lounge = ChannelRow::clone(&channel(2, "lounge"));
    lounge.kind = ChannelKind::Voice;
    lounge.notification_default = NotificationLevel::All;
    let mut apply = {
        let models = models.clone();
        let mut rev = 0;
        move |cx: &mut TestAppContext, kinds| {
            rev += 1;
            let group = DeltaGroup::new(sid(1), Rev(rev), kinds);
            models.update(cx, |m, cx| m.apply_group(group, cx));
            models.read_with(cx, |m, cx| {
                let e = &m.servers.read(cx).entries()[0];
                (e.unread, e.mentions)
            })
        }
    };
    models.update(cx, |m, cx| {
        m.servers.update(cx, |s, _| s.signed_in("a", "A", sid(1)));
    });
    let waits = |channel, unread, mentions| {
        let mut row = UnreadRow::default();
        (row.unread, row.mentions) = (unread, mentions);
        vec![DeltaKind::UnreadChanged {
            channel: ch(channel),
            unread: row,
        }]
    };
    let tree = DeltaKind::ChannelTreeChanged {
        channels: vec![channel(1, "general"), Arc::new(lounge)].into(),
    };
    apply(cx, vec![tree]);
    assert_eq!(
        apply(cx, waits(2, 3, 0)),
        (false, 0),
        "talk beside the call"
    );
    assert_eq!(apply(cx, waits(2, 3, 1)), (false, 1), "a mention there");
    assert_eq!(apply(cx, waits(1, 1, 0)), (true, 1), "a text channel");
}
