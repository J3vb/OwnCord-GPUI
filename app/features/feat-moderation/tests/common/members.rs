//! The calls about a member, without a server.

use std::sync::Mutex;

use owncord_client::member_actions::{Ban, BannedMember, MemberApi, Purge};
use owncord_client::moderation::{Answer, ModerationError, VoiceHalf};
use owncord_client::types::{ChannelId, RoleId, UserId};

#[derive(Default)]
struct State {
    calls: Vec<String>,
    refuse: Option<ModerationError>,
    purge: Option<Purge>,
    banned: Vec<BannedMember>,
}

#[derive(Default)]
pub struct FakeMembers(Mutex<State>);

impl FakeMembers {
    /// The calls since the last look.
    pub fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap().calls)
    }

    pub fn refuse(&self, e: Option<ModerationError>) {
        self.0.lock().unwrap().refuse = e;
    }

    /// Who is banned, as the JSON the server would send.
    pub fn banned_are(&self, json: &str) {
        self.0.lock().unwrap().banned = serde_json::from_str(json).unwrap();
    }

    pub fn purges(&self, deleted: u64, complete: bool) {
        self.0.lock().unwrap().purge = Some(Purge { deleted, complete });
    }

    fn done<T: Send + 'static>(&self, call: String, of: impl Fn(&State) -> T) -> Answer<'_, T> {
        let mut s = self.0.lock().unwrap();
        s.calls.push(call);
        let answer = s.refuse.map_or_else(|| Ok(of(&s)), Err);
        Box::pin(async move { answer })
    }
}

impl MemberApi for FakeMembers {
    fn warn(&self, user: UserId, reason: String) -> Answer<'_, ()> {
        self.done(format!("warn {user} {reason}"), |_| ())
    }
    fn time_out(&self, user: UserId, seconds: u32, reason: String) -> Answer<'_, VoiceHalf> {
        let call = format!("time out {user} {seconds} {reason}");
        self.done(call, |_| VoiceHalf::NotMuted)
    }
    fn end_timeout(&self, user: UserId) -> Answer<'_, ()> {
        self.done(format!("end {user}"), |_| ())
    }
    fn ban(&self, user: UserId, ban: Ban) -> Answer<'_, Option<Purge>> {
        let call = format!(
            "ban {user} {:?} {} {}",
            ban.hours, ban.delete_seconds, ban.reason
        );
        self.done(call, |s| s.purge)
    }
    fn unban(&self, user: UserId) -> Answer<'_, ()> {
        self.done(format!("unban {user}"), |_| ())
    }
    fn banned(&self) -> Answer<'_, Vec<BannedMember>> {
        self.done("banned".into(), |s| s.banned.clone())
    }
    fn sign_out(&self, user: UserId) -> Answer<'_, ()> {
        self.done(format!("sign out {user}"), |_| ())
    }
    fn rename(&self, user: UserId, name: Option<String>) -> Answer<'_, ()> {
        self.done(format!("rename {user} {name:?}"), |_| ())
    }
    fn set_role(&self, user: UserId, role: RoleId, on: bool) -> Answer<'_, ()> {
        self.done(format!("role {user} {role} {on}"), |_| ())
    }
    fn lock_down(&self) -> Answer<'_, ()> {
        self.done("lock down".into(), |_| ())
    }
    fn purge(&self, channel: ChannelId, count: u32) -> Answer<'_, u64> {
        self.done(format!("purge {channel} {count}"), move |_| {
            u64::from(count.min(7))
        })
    }
}
