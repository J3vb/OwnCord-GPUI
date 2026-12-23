//! The calls about a member, without a server.

use std::sync::Mutex;

use owncord_client::member_actions::{Ban, BannedMember, MemberApi, Purge};
use owncord_client::moderation::{Answer, ModerationError, VoiceHalf};
use owncord_client::types::{RoleId, UserId};

#[derive(Default)]
struct State {
    calls: Vec<String>,
    refuse: Option<ModerationError>,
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

    fn done<T: Send + 'static>(&self, call: String, of: impl Fn() -> T) -> Answer<'_, T> {
        let mut s = self.0.lock().unwrap();
        s.calls.push(call);
        let answer = s.refuse.map_or_else(|| Ok(of()), Err);
        Box::pin(async move { answer })
    }
}

impl MemberApi for FakeMembers {
    fn warn(&self, user: UserId, reason: String) -> Answer<'_, ()> {
        self.done(format!("warn {user} {reason}"), || ())
    }
    fn time_out(&self, user: UserId, seconds: u32, reason: String) -> Answer<'_, VoiceHalf> {
        let call = format!("time out {user} {seconds} {reason}");
        self.done(call, || VoiceHalf::NotMuted)
    }
    fn end_timeout(&self, user: UserId) -> Answer<'_, ()> {
        self.done(format!("end {user}"), || ())
    }
    fn ban(&self, user: UserId, ban: Ban) -> Answer<'_, Option<Purge>> {
        let call = format!(
            "ban {user} {:?} {} {}",
            ban.hours, ban.delete_seconds, ban.reason
        );
        self.done(call, || None)
    }
    fn unban(&self, user: UserId) -> Answer<'_, ()> {
        self.done(format!("unban {user}"), || ())
    }
    fn banned(&self) -> Answer<'_, Vec<BannedMember>> {
        self.done("banned".into(), Vec::new)
    }
    fn sign_out(&self, user: UserId) -> Answer<'_, ()> {
        self.done(format!("sign out {user}"), || ())
    }
    fn rename(&self, user: UserId, name: Option<String>) -> Answer<'_, ()> {
        self.done(format!("rename {user} {name:?}"), || ())
    }
    fn set_role(&self, user: UserId, role: RoleId, on: bool) -> Answer<'_, ()> {
        self.done(format!("role {user} {role} {on}"), || ())
    }
    fn lock_down(&self) -> Answer<'_, ()> {
        self.done("lock down".into(), || ())
    }
}
