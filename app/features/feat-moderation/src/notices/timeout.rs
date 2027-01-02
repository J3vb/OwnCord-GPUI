//! Tells the user once that a timeout started, wherever they are in the app,
//! as J3vb/OwnCord (AGPL-3.0) `Client/src/features/safety/wsHandlers.ts` does.

use gpui::Context;
use owncord_client::moderation::ActionKind;
use owncord_client::standing::OwnAction;
use owncord_client::types::SessionId;
use owncord_ui::streamer::server_text;
use owncord_ui::{Key, Text, Toast, ToastKind};
use owncord_viewmodel::{now_unix_ms, parse_server_time};

use super::Notices;

/// When the timeout `action` ends, Unix ms, while it runs at `now`.
fn runs_until(action: &OwnAction, now: i64) -> Option<i64> {
    let end = action.expires_at.as_ref()?;
    let end = parse_server_time(&end.0)?.saturating_mul(1_000);
    (action.lifted_at.is_none() && end > now).then_some(end)
}

impl Notices {
    /// Tells about a timeout in `rows` that the last read did not have. One
    /// that ran before the first read is no news: the message box says it.
    pub(super) fn tell_timeout(
        &mut self,
        session: SessionId,
        rows: &[OwnAction],
        cx: &mut Context<Self>,
    ) {
        let Some(own) = self.own.get_mut(&session) else {
            return;
        };
        let timeouts = rows.iter().filter(|a| a.kind == ActionKind::Timeout);
        let ids = timeouts.clone().map(|a| a.id).collect();
        let Some(known) = own.timeouts.replace(ids) else {
            return;
        };
        let now = now_unix_ms();
        let new = timeouts.filter(|a| !known.contains(&a.id));
        let Some(end) = new.filter_map(|a| runs_until(a, now)).max() else {
            return;
        };
        let m = self.models.read(cx);
        let Some((time, date)) = m.times.read(cx).time_and_day(end, m.tz()) else {
            return;
        };
        let time = date.map_or_else(|| time.clone(), |date| format!("{date} {time}"));
        let servers = m.servers.read(cx);
        let several = servers.entries().iter().filter(|e| e.session.is_some());
        let server = (several.count() > 1)
            .then(|| servers.entry(session))
            .flatten();
        let said = match server {
            Some(e) => {
                let name = server_text(&e.key, &e.name, cx);
                Text::new(Key::NoticeTimedOutOn).arg("server", name)
            }
            None => Text::new(Key::NoticeTimedOut),
        };
        Toast::new(ToastKind::Warning, said.arg("time", time)).show(cx);
    }
}
