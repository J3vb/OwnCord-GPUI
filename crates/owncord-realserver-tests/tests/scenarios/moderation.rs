//! Reports and appeals against the real server, from the member who sends one
//! to the moderator who closes it. Each step is checked by what the server
//! answers afterwards or by what another client is told.

use std::sync::Arc;

use owncord_client::member_actions::MemberApi;
use owncord_client::moderation::{
    Act, ActionKind, AppealFilter, Decision, EvidenceWithheld, ModerationApi, ModerationError,
    Outcome, QueueState, ReportDetail, ReportFilter, ReportOutcome, ReportReason, ReportStep,
    ReportTarget, VoiceHalf,
};
use owncord_client::standing::{MyAppeal, OwnAction, Reported, StandingApi};
use owncord_client::types::{ActionOutcome, ChannelChanges, ChannelOp, MessageAction};
use owncord_client::uploads::{UploadData, UploadFile};
use owncord_core::{ConnectionState, TerminalReason};
use owncord_proto::payloads::{ReactionAction, UserStatus};
use owncord_proto::{ChannelId, MessageId, RoleId, UserId, WsErrorCode};

use super::actions::{World, say, seen};
use crate::harness::{Device, until};

/// The owner, `bob` as a moderator, and the members `alice` and `dave`, all
/// connected.
pub(super) struct Cast {
    pub(super) world: World,
    pub(super) owner: Device,
    pub(super) bob: Device,
    pub(super) bob_id: UserId,
    pub(super) alice: Device,
    pub(super) alice_id: UserId,
    pub(super) dave: Device,
    pub(super) dave_id: UserId,
    /// The role that makes bob a moderator.
    pub(super) moderator: RoleId,
}

impl Cast {
    pub(super) async fn start() -> Self {
        let world = World::start().await;
        let (mut owner, _) = world.device("owner").await;
        let (bob, bob_id) = world.device("bob").await;
        let (mut alice, alice_id) = world.device("alice").await;
        let (dave, dave_id) = world.device("dave").await;
        // Each is announced a moment after they connect (G-790).
        seen(&mut alice, "everybody online", |d| {
            let online = |id| {
                let presence = d.view.presence.get(&id);
                presence.is_some_and(|p| p.status == UserStatus::Online)
            };
            online(bob_id) && online(dave_id)
        })
        .await;
        let mut moderator = None;
        seen(&mut owner, "the roles", |d| {
            let mut roles = d.view.roles.iter();
            moderator = roles.find(|r| &*r.name == "Moderator").map(|r| r.id);
            moderator.is_some()
        })
        .await;
        let moderator = moderator.unwrap();

        let refused = bob.mods().reports(ReportFilter::Active).await;
        assert_eq!(refused, Err(ModerationError::Forbidden), "a member still");
        let made = owner.members().set_role(bob_id, moderator, true).await;
        made.unwrap();
        seen(&mut alice, "bob a moderator", |d| {
            holds(d, bob_id, moderator)
        })
        .await;
        Self {
            world,
            owner,
            bob,
            bob_id,
            alice,
            alice_id,
            dave,
            dave_id,
            moderator,
        }
    }

    pub(super) async fn end(self) {
        for device in [self.owner, self.bob, self.alice, self.dave] {
            device.assert_protocol_clean();
            device.shutdown().await;
        }
    }
}

/// `device` sees `user` hold `role`.
pub(super) fn holds(device: &Device, user: UserId, role: RoleId) -> bool {
    let member = device.view.members.get(&user);
    member.is_some_and(|m| m.role_ids.contains(&role))
}

/// Waits until `device` no longer shows the message `gone`.
pub(super) async fn deleted(device: &mut Device, channel: ChannelId, gone: MessageId) {
    until("the message gone", || {
        !device.ids(channel).contains(&gone.get())
    })
    .await;
}

/// Waits until the server ended `device`'s session, and says why.
pub(super) async fn ended(device: &Device) -> TerminalReason {
    let mut why = None;
    until("the session's end", || {
        if let ConnectionState::Terminal(reason) = device.state() {
            why = Some(reason);
        }
        why.is_some()
    })
    .await;
    why.unwrap()
}

/// Waits until `device` is told that `user` is timed out, for `seconds` from
/// about now.
async fn timed_out(device: &mut Device, user: UserId, seconds: i64) {
    let mut left = None;
    seen(device, "the timeout", |d| {
        let timeout = d.view.timeouts.iter().find(|t| t.user == user);
        let now = jiff::Timestamp::now().as_millisecond();
        left = timeout.map(|t| (t.expires_at_ms - now) / 1000);
        left.is_some()
    })
    .await;
    let left = left.unwrap();
    assert!((seconds - left).abs() < 60, "{left} s left of {seconds}");
}

/// Waits until `device` knows of no timeout.
async fn no_timeout(device: &mut Device) {
    seen(device, "no timeout", |d| d.view.timeouts.is_empty()).await;
}

/// How many reports `device` finds waiting, taken and closed.
async fn queue(device: &Device) -> [usize; 3] {
    let states = [
        ReportFilter::Open,
        ReportFilter::Assigned,
        ReportFilter::Closed,
    ];
    let mut found = [0; 3];
    for (found, state) in found.iter_mut().zip(states) {
        *found = device.mods().reports(state).await.unwrap().len();
    }
    let active = device.mods().reports(ReportFilter::Active).await;
    assert_eq!(active.unwrap().len(), found[0] + found[1]);
    found
}

/// How many appeals `device` finds waiting, taken and decided.
async fn appeals(device: &Device) -> [usize; 3] {
    let states = [
        AppealFilter::Open,
        AppealFilter::Assigned,
        AppealFilter::Decided,
    ];
    let mut found = [0; 3];
    for (found, state) in found.iter_mut().zip(states) {
        *found = device.mods().appeals(state).await.unwrap().len();
    }
    let active = device.mods().appeals(AppealFilter::Active).await;
    assert_eq!(active.unwrap().len(), found[0] + found[1]);
    found
}

/// The report about a `target` that waits for a moderator.
async fn waiting(device: &Device, target: ReportTarget) -> String {
    let open = device.mods().reports(ReportFilter::Open).await.unwrap();
    let mut about = open.into_iter().filter(|r| r.target_type == target);
    about.next().unwrap().id
}

async fn act(
    device: &Device,
    id: &str,
    act: Act,
    reason: &str,
) -> Result<Option<VoiceHalf>, ModerationError> {
    let (id, reason) = (id.to_owned(), reason.to_owned());
    device.mods().act(id, act, reason).await
}

/// How much was done with a report, all of it `expected`.
fn kinds<const N: usize>(report: &ReportDetail, expected: [ActionKind; N]) -> usize {
    let done: Vec<ActionKind> = report.actions.iter().map(|a| a.kind).collect();
    for kind in expected {
        assert!(done.contains(&kind), "{kind:?} in {done:?}");
    }
    done.len()
}

/// The last thing done to the account of `device`.
async fn last_action(device: &Device) -> OwnAction {
    device.own().history().await.unwrap().remove(0)
}

/// The last appeal of `device`.
async fn last_appeal(device: &Device) -> MyAppeal {
    device.own().my_appeals().await.unwrap().remove(0)
}

async fn react(device: &Device, channel: ChannelId, to: MessageId) -> ActionOutcome {
    let react = MessageAction::React {
        emoji: "👍".into(),
        action: ReactionAction::Add,
    };
    let sent = device.h().message_action(device.sid(), channel, to, react);
    sent.unwrap().await.unwrap()
}

/// A report about a message is taken, noted on, acted on twice and closed;
/// the reporter and the reported member see their side of it. Answers its id.
async fn a_message(cast: &mut Cast) -> String {
    let general = cast.world.seeded.general;
    let (alice_id, bob_id, dave_id) = (cast.alice_id, cast.bob_id, cast.dave_id);
    let Cast {
        owner,
        bob,
        alice,
        dave,
        ..
    } = cast;

    let hello = say(alice, general, "good morning").await;
    let spam = say(dave, general, "cheap watches").await;
    alice.wait_delivered(general, "cheap watches").await;
    bob.pump();
    let told = bob.view.moderation.reports;
    for expected in [Ok(()), Err(ModerationError::Changed)] {
        let what = Reported::Message(spam);
        let detail = "the third one today".to_owned();
        let sent = alice.own().report(what, ReportReason::Spam, detail).await;
        assert_eq!(sent, expected, "one open report about a message");
    }
    seen(bob, "word of a report", |d| {
        d.view.moderation.reports > told
    })
    .await;
    let mine = alice.own().my_reports().await.unwrap();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].target_type, ReportTarget::Message);
    assert_eq!(mine[0].reason, ReportReason::Spam);
    assert_eq!(mine[0].state, QueueState::Open);

    let rows = bob.mods().reports(ReportFilter::Open).await.unwrap();
    assert_eq!(rows[0].reporter_name, "alice");
    assert_eq!(rows[0].subject_name, "dave");
    let id = rows[0].id.clone();
    assert_eq!(id, mine[0].id);
    let report = bob.mods().report(id.clone()).await.unwrap();
    assert_eq!(report.detail, "the third one today");
    assert_eq!(report.reporter_id, Some(alice_id));
    assert_eq!(report.subject_id, Some(dave_id));
    assert_eq!(report.channel_id, Some(general));
    let copy = report.evidence.iter().find(|e| e.seq == 0).unwrap();
    assert_eq!(copy.content, "cheap watches");
    assert_eq!(copy.author_id, Some(dave_id));

    assert_eq!(queue(bob).await, [1, 0, 0]);
    bob.mods().take_report(id.clone()).await.unwrap();
    assert_eq!(queue(bob).await, [0, 1, 0]);
    let taken = owner.mods().take_report(id.clone()).await;
    assert_eq!(taken, Err(ModerationError::Changed), "bob has it");
    let mine = alice.own().my_reports().await.unwrap();
    assert_eq!(mine[0].state, QueueState::Assigned);
    let note = "not the first time".to_owned();
    bob.mods().add_note(id.clone(), note.clone()).await.unwrap();
    let report = owner.mods().report(id.clone()).await.unwrap();
    assert_eq!(report.assignee_id, Some(bob_id));
    assert_eq!(report.notes.len(), 1);
    assert_eq!(report.notes[0].author_id, Some(bob_id));
    assert_eq!(report.notes[0].body, note);

    let muted = act(bob, &id, Act::TimeOut(600), "cool off").await;
    assert_eq!(muted, Ok(Some(VoiceHalf::NotMuted)), "in no call");
    assert_eq!(act(bob, &id, Act::Remove, "spam").await, Ok(None));
    let again = act(bob, &id, Act::Remove, "spam").await;
    assert_eq!(again, Err(ModerationError::AlreadyDeleted));
    deleted(alice, general, spam).await;
    timed_out(bob, dave_id, 600).await;
    timed_out(dave, dave_id, 600).await;
    assert!(alice.view.timeouts.is_empty(), "no business of alice's");
    let refused = react(dave, general, hello).await;
    let code = Some(WsErrorCode::TimedOut);
    assert_eq!(refused, ActionOutcome::Refused(code));
    let history = dave.own().history().await.unwrap();
    let sanction = history.iter().find(|a| a.kind == ActionKind::Timeout);
    assert_eq!(sanction.unwrap().reason, "cool off");
    assert!(sanction.unwrap().expires_at.is_some());

    bob.mods().lift_timeout(dave_id).await.unwrap();
    let again = bob.mods().lift_timeout(dave_id).await;
    assert_eq!(again, Err(ModerationError::Gone));
    no_timeout(bob).await;
    no_timeout(dave).await;
    assert_eq!(react(dave, general, hello).await, ActionOutcome::Done);

    for expected in [Ok(()), Err(ModerationError::Changed)] {
        let id = id.clone();
        let closed = bob.mods().close_report(id, Outcome::Actioned).await;
        assert_eq!(closed, expected);
    }
    assert_eq!(queue(bob).await, [0, 0, 1]);
    let mine = alice.own().my_reports().await.unwrap();
    assert_eq!(mine[0].state, QueueState::Resolved);
    assert_eq!(mine[0].outcome, ReportOutcome::Actioned);
    assert!(mine[0].closed_at.is_some());
    let report = bob.mods().report(id.clone()).await.unwrap();
    let steps: Vec<ReportStep> = report.events.iter().map(|e| e.action).collect();
    let all = [
        ReportStep::Created,
        ReportStep::Assigned,
        ReportStep::Noted,
        ReportStep::Closed,
    ];
    assert_eq!(steps, all);
    let both = [ActionKind::Timeout, ActionKind::Removal];
    assert_eq!(kinds(&report, both), 2);
    id
}

/// A file and a person are reported: the acts up to the ban, and the other
/// ways to close a report.
async fn a_file_and_a_person(cast: &mut Cast) {
    let general = cast.world.seeded.general;
    let dave_id = cast.dave_id;
    let Cast {
        bob, alice, dave, ..
    } = cast;

    let mut policy = None;
    seen(dave, "the policies", |d| {
        policy = d.view.policies.as_ref().map(|p| p.upload.clone());
        policy.is_some()
    })
    .await;
    let list = UploadFile {
        name: "prices.txt".to_owned(),
        data: UploadData::Bytes(Arc::from(b"watches: 5".as_slice())),
    };
    let up = dave.h().uploads();
    let sent = up.send_file(dave.sid(), general, list, &policy.unwrap(), None);
    sent.unwrap().await.unwrap().unwrap();
    let mut file = None;
    until("the file at alice's", || {
        let rows = alice.rows(general);
        file = rows.iter().find_map(|r| r.attachments.first().cloned());
        file.is_some()
    })
    .await;
    for (what, reason) in [
        (Reported::File(file.unwrap().id), ReportReason::Illegal),
        (Reported::User(dave_id), ReportReason::Harassment),
    ] {
        let sent = alice.own().report(what, reason, String::new()).await;
        sent.unwrap();
    }

    let id = waiting(bob, ReportTarget::Attachment).await;
    let report = bob.mods().report(id.clone()).await.unwrap();
    assert_eq!(report.reason, ReportReason::Illegal);
    assert_eq!(report.subject_id, Some(dave_id));
    let mut files = report.evidence.iter().flat_map(|e| &e.attachments);
    assert!(files.any(|f| f.filename == "prices.txt"));
    let closed = bob.mods().close_report(id, Outcome::Duplicate).await;
    closed.unwrap();

    let id = waiting(bob, ReportTarget::User).await;
    assert_eq!(act(bob, &id, Act::Warn, "be nice").await, Ok(None));
    let warning = last_action(dave).await;
    assert_eq!(warning.kind, ActionKind::Warning);
    assert_eq!(warning.reason, "be nice");
    assert_eq!(act(bob, &id, Act::Kick, "out").await, Ok(None));
    assert_eq!(ended(dave).await, TerminalReason::AuthFailed);
    assert_eq!(act(bob, &id, Act::Ban, "and stay out").await, Ok(None));
    let banned = bob.members().banned().await.unwrap();
    assert_eq!(banned.len(), 1);
    assert_eq!(banned[0].id, dave_id);
    assert_eq!(banned[0].ban_reason, "and stay out");
    let report = bob.mods().report(id.clone()).await.unwrap();
    let all = [ActionKind::Warning, ActionKind::Kick, ActionKind::Ban];
    assert_eq!(kinds(&report, all), 3);
    let closed = bob.mods().close_report(id, Outcome::NoAction).await;
    closed.unwrap();

    let mine = alice.own().my_reports().await.unwrap();
    let outcome = |target| {
        let mut about = mine.iter().filter(|r| r.target_type == target);
        about.next().map(|r| r.outcome)
    };
    let (file, person) = (ReportTarget::Attachment, ReportTarget::User);
    assert_eq!(outcome(file), Some(ReportOutcome::Duplicate));
    assert_eq!(outcome(person), Some(ReportOutcome::NoAction));
}

/// The copy of a message in a report follows its channel's age restriction.
async fn a_restricted_channel(cast: &mut Cast, id: String) {
    let channel = cast.world.seeded.general;
    let changes = ChannelChanges {
        nsfw: Some(true),
        ..ChannelChanges::default()
    };
    let restrict = ChannelOp::EditChannel {
        channel,
        changes: Box::new(changes),
    };
    let (owner, bob) = (&cast.owner, &cast.bob);
    let done = owner.h().manage_channels(owner.sid(), restrict).await;
    done.unwrap();
    let report = bob.mods().report(id.clone()).await.unwrap();
    assert_eq!(report.evidence_withheld, Some(EvidenceWithheld::Consent));
    assert!(report.evidence.is_empty());
    bob.mods().agree_to_channel(channel).await.unwrap();
    let report = bob.mods().report(id).await.unwrap();
    assert_eq!(report.evidence_withheld, None);
    assert!(!report.evidence.is_empty());
}

/// A warning is acknowledged and appealed in vain, by a moderator who did not
/// give it.
async fn an_appeal_refused(cast: &mut Cast) {
    let (bob_id, dave_id) = (cast.bob_id, cast.dave_id);
    let Cast {
        owner,
        bob,
        alice,
        dave,
        ..
    } = cast;

    let refused = alice.members().warn(dave_id, "no".into()).await;
    assert_eq!(refused, Err(ModerationError::Forbidden));
    dave.pump();
    let told = dave.view.moderation.own;
    let warned = bob.members().warn(dave_id, "be nice".into()).await;
    warned.unwrap();
    seen(dave, "word of the warning", |d| {
        d.view.moderation.own > told
    })
    .await;
    let warning = last_action(dave).await;
    assert_eq!(warning.kind, ActionKind::Warning);
    assert_eq!(warning.reason, "be nice");
    assert!(warning.acknowledged_at.is_none() && warning.appealable);
    for expected in [Ok(()), Err(ModerationError::Gone)] {
        let read = dave.own().acknowledge(warning.id).await;
        assert_eq!(read, expected);
    }
    assert!(last_action(dave).await.acknowledged_at.is_some());

    owner.pump();
    let told = owner.view.moderation.appeals;
    for expected in [Ok(()), Err(ModerationError::Changed)] {
        let text = "It was a joke.".to_owned();
        let sent = dave.own().appeal(warning.id, text).await;
        assert_eq!(sent, expected, "one appeal for each action");
    }
    seen(owner, "word of an appeal", |d| {
        d.view.moderation.appeals > told
    })
    .await;
    let mine = last_appeal(dave).await;
    assert_eq!(mine.state, QueueState::Open);
    assert_eq!(mine.action_kind, ActionKind::Warning);
    let warning = last_action(dave).await;
    assert_eq!(warning.appeal.unwrap().id, mine.id);
    assert!(!warning.appealable);

    assert_eq!(appeals(owner).await, [1, 0, 0]);
    let row = owner.mods().appeals(AppealFilter::Open).await.unwrap();
    assert_eq!(row[0].appellant_id, Some(dave_id));
    let id = mine.id;
    let appeal = owner.mods().appeal(id.clone()).await.unwrap();
    assert_eq!(appeal.body, "It was a joke.");
    assert_eq!(appeal.action.id, warning.id);
    assert_eq!(appeal.action.actor_id, Some(bob_id));
    let own = bob.mods().take_appeal(id.clone()).await;
    assert_eq!(own, Err(ModerationError::OwnCase), "bob gave the warning");
    owner.mods().take_appeal(id.clone()).await.unwrap();
    assert_eq!(appeals(owner).await, [0, 1, 0]);
    assert_eq!(last_appeal(dave).await.state, QueueState::Assigned);

    let answer = "The rule stands.".to_owned();
    let (refused, on) = (Decision::Uphold, id.clone());
    let decided = owner.mods().decide_appeal(on, refused, answer).await;
    decided.unwrap();
    assert_eq!(appeals(owner).await, [0, 0, 1]);
    let mine = last_appeal(dave).await;
    assert_eq!(mine.state, QueueState::Upheld);
    assert_eq!(mine.decision_note.as_deref(), Some("The rule stands."));
    assert!(mine.decided_at.is_some());
    let late = dave.own().withdraw(id).await;
    assert_eq!(late, Err(ModerationError::Changed), "decided already");
}

/// A timeout ends by its appeal, and one early while its appeal is taken
/// back.
async fn an_appeal_granted_and_one_withdrawn(cast: &mut Cast) {
    let (alice_id, dave_id) = (cast.alice_id, cast.dave_id);
    let Cast {
        owner,
        bob,
        alice,
        dave,
        ..
    } = cast;

    let reason = "cool off".to_owned();
    let muted = bob.members().time_out(dave_id, 3600, reason.clone()).await;
    assert_eq!(muted, Ok(VoiceHalf::NotMuted), "in no call");
    timed_out(dave, dave_id, 3600).await;
    timed_out(owner, dave_id, 3600).await;
    let timeout = last_action(dave).await;
    assert_eq!(timeout.kind, ActionKind::Timeout);
    assert_eq!(timeout.reason, reason);
    let sent = dave.own().appeal(timeout.id, "Too long.".into()).await;
    sent.unwrap();
    dave.pump();
    let told = dave.view.moderation.own;
    let id = last_appeal(dave).await.id;
    let (granted, note) = (Decision::Overturn, "Fair enough.".to_owned());
    let decided = owner.mods().decide_appeal(id, granted, note).await;
    decided.unwrap();
    seen(dave, "word of the answer", |d| d.view.moderation.own > told).await;
    no_timeout(dave).await;
    no_timeout(owner).await;
    assert_eq!(last_appeal(dave).await.state, QueueState::Overturned);
    assert!(last_action(dave).await.lifted_at.is_some());

    // Alice's, as a member may send three a day.
    let muted = bob.members().time_out(alice_id, 600, reason).await;
    muted.unwrap();
    timed_out(alice, alice_id, 600).await;
    let timeout = last_action(alice).await.id;
    let sent = alice.own().appeal(timeout, "Sorry.".into()).await;
    sent.unwrap();
    assert_eq!(appeals(owner).await, [1, 0, 2]);
    let id = last_appeal(alice).await.id;
    alice.own().withdraw(id).await.unwrap();
    assert_eq!(last_appeal(alice).await.state, QueueState::Withdrawn);
    assert_eq!(appeals(owner).await, [0, 0, 2]);
    for expected in [Ok(()), Err(ModerationError::Gone)] {
        let ended = bob.members().end_timeout(alice_id).await;
        assert_eq!(ended, expected);
    }
    no_timeout(alice).await;
}

/// One server for all of it: the seeding takes longer than the calls.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn sanctions_appeals_and_reports() {
    let mut cast = Cast::start().await;
    an_appeal_refused(&mut cast).await;
    an_appeal_granted_and_one_withdrawn(&mut cast).await;
    let id = a_message(&mut cast).await;
    a_file_and_a_person(&mut cast).await;
    a_restricted_channel(&mut cast, id).await;
    cast.end().await;
}
