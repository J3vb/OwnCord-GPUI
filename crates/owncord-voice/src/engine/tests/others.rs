//! What the others in a call do: one who leaves with the key, one who comes
//! back.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::*;

/// Somebody who has the key left and the holder's new key does not come:
/// nothing is sent until it does, and the call does not say secured.
#[tokio::test(start_paused = true)]
async fn a_member_that_misses_the_new_key_holds_its_media_until_it_comes() {
    use crate::e2ee::{RESUME_CONFIRM_WAIT, RETRY_OFFER_WAIT};
    let mut h = Harness::new();
    let a = owner(1);
    let mut holder = Holder::new();
    h.start(a, KeyRole::Member);
    assert_eq!(h.next(a).await.0, "connecting");
    let mine = announce_of(ME, &h.next(a).await.1);
    let all = [1, ME, 3];
    holder.handle(Input::Roster(all.map(uid).to_vec()));
    holder.handle(Input::Announce(mine));
    let mut third = Holder::at(3).announce();
    third.user = uid(3);
    let mut events = vec![
        VoiceInboundEvent::Roster {
            channel: a.channel,
            participants: all.map(participant).to_vec(),
        },
        VoiceInboundEvent::Announce(holder.announce()),
        VoiceInboundEvent::Announce(third),
    ];
    events.extend(
        holder
            .take_offers()
            .into_iter()
            .map(VoiceInboundEvent::Offer),
    );
    for event in events {
        h.submit(signal(a, event));
    }
    assert_eq!(
        h.outputs(a).await,
        ["peer:1:FirstSight", "peer:3:FirstSight", "connected:true"]
    );

    h.submit(signal(
        a,
        VoiceInboundEvent::Left {
            channel: a.channel,
            user: uid(3),
        },
    ));
    h.settle().await;
    tokio::time::advance(RESUME_CONFIRM_WAIT).await;
    h.settle().await;
    let held = |hold| Log::Hold { room: 1, hold };
    assert!(!h.script.log().contains(&held(true)), "it asked again");
    let asked = loop {
        let (what, kind) = h.next(a).await;
        if what == "announce" {
            break announce_of(ME, &kind);
        }
    };
    tokio::time::advance(RETRY_OFFER_WAIT).await;
    h.settle().await;
    assert_eq!(h.script.log().last(), Some(&held(true)));
    let seen = h.outputs(a).await;
    assert!(seen.contains(&"connected:false".to_owned()), "{seen:?}");

    holder.handle(Input::Announce(asked));
    for o in holder.take_offers() {
        h.submit(signal(a, VoiceInboundEvent::Offer(o)));
    }
    assert_eq!(h.outputs(a).await, ["connected:true"]);
    assert_eq!(h.script.log().last(), Some(&held(false)));
    h.engine.close().await;
}

/// One microphone a user is played, so everybody has a place in the
/// mixer.
#[tokio::test(start_paused = true)]
async fn a_users_newest_microphone_replaces_the_older_one() {
    let script = Arc::new(Script::default());
    let h = Harness::with_script(script.clone(), FakeAudio::new(script));
    h.start(owner(1), KeyRole::Holder);
    h.settle().await;
    let mut readers = Vec::new();
    for n in 1..=3 {
        let (track, pcm) = remote_track(&format!("TR_{n}"), 7);
        h.script.signal(1, track).await;
        readers.push(pcm);
    }
    // Shared sound and other users have places of their own.
    let (music, _music) = remote_sound("TR_m", 7, Sound::Shared(SharedSound::Music));
    h.script.signal(1, music).await;
    let (other, _other) = remote_track("TR_o", 8);
    h.script.signal(1, other).await;
    h.settle().await;
    let log = h.script.log();
    let removed: Vec<_> = log
        .iter()
        .filter_map(|l| match l {
            Log::RemovePeer { key } => Some(*key),
            _ => None,
        })
        .collect();
    assert_eq!(removed, [1, 2]);
    let closed: Vec<_> = readers.iter().map(mpsc::Sender::is_closed).collect();
    assert_eq!(closed, [true, true, false]);
    h.engine.close().await;
}
