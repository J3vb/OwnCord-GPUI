//! What a moderator may do with a report and an appeal.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "G-071: integration-test helpers are not #[test] fns"
)]

mod common;

use common::{ME, appeal, report, user};
use feat_moderation::ActRights;
use feat_moderation::center::appeals::{Standing, standing};
use feat_moderation::center::reports::{Holder, holder, offers};
use owncord_client::moderation::{ActionKind, Decision};

const ALL: ActRights = ActRights {
    remove: true,
    kick: true,
    ban: true,
};
/// 2026-12-05 10:30 UTC.
const NOW: i64 = 1_796_466_600;

#[test]
fn only_the_moderator_who_took_a_report_may_act() {
    let who = |json| holder(&report("a", json), user(ME));
    assert_eq!(who("{}"), Holder::Nobody);
    assert_eq!(who(r#"{"state":"assigned","assignee_id":2}"#), Holder::Me);
    assert_eq!(
        who(r#"{"state":"assigned","assignee_id":3}"#),
        Holder::Other
    );
    assert_eq!(who(r#"{"reporter_id":2}"#), Holder::OwnReport);
    assert_eq!(
        who(r#"{"state":"resolved","assignee_id":2}"#),
        Holder::Closed
    );
    assert_eq!(who(r#"{"state":"paused","assignee_id":2}"#), Holder::Closed);

    let mine = report("a", r#"{"state":"assigned","assignee_id":2}"#);
    use ActionKind::{Ban, Kick, Removal, Timeout, Warning};
    let all = offers(&mine, user(ME), ALL, false, NOW);
    assert_eq!(all.acts, [Warning, Timeout, Removal, Kick, Ban]);
    let high = offers(&mine, user(ME), ALL, true, NOW);
    assert_eq!(high.acts, [Removal], "nothing against an equal");
    let few = offers(&mine, user(ME), ActRights::default(), false, NOW);
    assert_eq!(few.acts, [Warning, Timeout]);
    assert!(
        offers(&report("a", "{}"), user(ME), ALL, false, NOW)
            .acts
            .is_empty()
    );
}

#[test]
fn a_message_goes_once_and_an_erased_account_takes_no_action() {
    let removed = report(
        "a",
        r#"{"state":"assigned","assignee_id":2,"actions":[
            {"id":1,"kind":"removal","actor_id":2,"created_at":"2026-12-05 10:00:00"}]}"#,
    );
    let o = offers(&removed, user(ME), ALL, false, NOW);
    assert!(o.removed && !o.acts.contains(&ActionKind::Removal));
    let person = report(
        "a",
        r#"{"state":"assigned","assignee_id":2,"target_type":"user"}"#,
    );
    let o = offers(&person, user(ME), ALL, false, NOW);
    assert!(!o.removed && !o.acts.contains(&ActionKind::Removal));
    let erased = report(
        "a",
        r#"{"state":"assigned","assignee_id":2,"subject_id":0}"#,
    );
    assert_eq!(
        offers(&erased, user(ME), ALL, false, NOW),
        Default::default()
    );
}

#[test]
fn a_running_timeout_can_be_ended_also_after_the_report_closed() {
    let with = |state: &str, timeouts: &str| {
        let json = format!(r#"{{"state":"{state}","assignee_id":2,"actions":[{timeouts}]}}"#);
        offers(&report("a", &json), user(ME), ALL, false, NOW).lift
    };
    let long = r#"{"id":1,"kind":"timeout","actor_id":2,"created_at":"2026-12-05 10:00:00",
        "expires_at":"2026-12-05 11:00:00"}"#;
    let over = r#"{"id":2,"kind":"timeout","actor_id":2,"created_at":"2026-12-05 10:00:00",
        "expires_at":"2026-12-05 10:10:00"}"#;
    let lifted = r#"{"id":3,"kind":"timeout","actor_id":2,"created_at":"2026-12-05 10:00:00",
        "expires_at":"2026-12-05 11:00:00","lifted_at":"2026-12-05 10:05:00"}"#;
    assert_eq!(
        with("assigned", long).as_deref(),
        Some("2026-12-05T11:00:00Z")
    );
    assert!(with("resolved", long).is_some());
    assert_eq!(with("assigned", &format!("{long},{over}")), None);
    assert_eq!(with("assigned", &format!("{lifted},{long}")), None);
    let others = report(
        "a",
        &format!(r#"{{"state":"assigned","assignee_id":3,"actions":[{long}]}}"#),
    );
    let own = format!(r#"{{"state":"assigned","assignee_id":2,"actions":[{long}]}}"#);
    let own = report("a", &own);
    assert_eq!(offers(&own, user(ME), ALL, true, NOW).lift, None);
    assert_eq!(offers(&others, user(ME), ALL, false, NOW).lift, None);
}

#[test]
fn an_appeal_says_who_decides_it_and_how_it_ended() {
    let at = |json| standing(&appeal("x", json), user(ME));
    assert_eq!(at("{}"), Standing::Nobody);
    assert_eq!(at(r#"{"state":"assigned","assignee_id":2}"#), Standing::Me);
    assert_eq!(
        at(r#"{"state":"assigned","assignee_id":3}"#),
        Standing::Other
    );
    assert_eq!(
        at(r#"{"state":"overturned"}"#),
        Standing::Decided(Decision::Overturn)
    );
    assert_eq!(at(r#"{"state":"withdrawn"}"#), Standing::Withdrawn);
    assert_eq!(at(r#"{"state":"new"}"#), Standing::Unknown);
}
