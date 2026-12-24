//! The microphone of a call: its publication, mute and the speaking ring.

#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::*;

fn audio_log(script: &Script) -> Vec<Log> {
    script
        .log()
        .into_iter()
        .filter(|l| !matches!(l, Log::Join { .. } | Log::SetKey { .. }))
        .collect()
}

#[tokio::test(start_paused = true)]
async fn the_microphone_is_published_after_the_join_and_sends_after_its_slot_is_set() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let mut h = Harness::with_script(script, audio);
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    assert_eq!(
        h.outputs(a).await,
        ["connecting", "announce", "connected:true"]
    );
    assert_eq!(
        audio_log(&h.script),
        [
            Log::StartCall,
            // The call starts muted and deafened, then gets the user's
            // state: unmuted (still deafened), then undeafened.
            Log::AudioMuted(true),
            Log::AudioMuted(true),
            Log::AudioMuted(false),
            Log::SendWith {
                room: 1,
                slot: KeySlot::Zero
            },
            Log::Publish { room: 1 },
            Log::Published { room: 1 },
            Log::SendWith {
                room: 1,
                slot: KeySlot::Zero
            },
            Log::MicMuted {
                room: 1,
                muted: false
            },
            Log::Attach,
            Log::Frame { room: 1 },
        ]
    );
    h.submit(VoiceDirective::Disconnect {
        owner: a,
        reason: DisconnectReason::UserLeft,
    });
    h.settle().await;
    let log = audio_log(&h.script);
    let tail = &log[log.len() - 3..];
    assert_eq!(tail, [Log::Detach, Log::EndCall, Log::Close { room: 1 }]);
    h.engine.close().await;
}

/// E2E-5: the send slot moves while the publish runs; the new track is
/// put on the current slot before the first captured frame reaches it.
#[tokio::test(start_paused = true)]
async fn a_slot_switch_during_the_publish_reaches_the_track_before_any_frame() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let mut h = Harness::with_script(script, audio);
    let publish = h.script.hold_publish();
    let a = owner(1);
    let mut holder = Holder::new();
    h.start(a, KeyRole::Member);
    assert_eq!(h.next(a).await.0, "connecting");
    let (_, own) = h.next(a).await;
    holder.handle(Input::Roster(vec![uid(1), uid(ME)]));
    holder.handle(Input::Announce(announce_of(ME, &own)));
    h.submit(signal(
        a,
        VoiceInboundEvent::Roster {
            channel: a.channel,
            participants: vec![participant(1), participant(ME)],
        },
    ));
    h.submit(signal(a, VoiceInboundEvent::Announce(holder.announce())));
    for o in holder.take_offers() {
        h.submit(signal(a, VoiceInboundEvent::Offer(o)));
    }
    assert_eq!(h.outputs(a).await, ["peer:1:FirstSight", "connected:true"]);
    let next_slot = h
        .script
        .log()
        .iter()
        .find_map(|l| match l {
            Log::Join { keys, .. } => Some(keys[0].0.other()),
            _ => None,
        })
        .unwrap();

    tokio::time::advance(ROTATION_INTERVAL).await;
    holder.handle(Input::Tick);
    for o in holder.take_offers() {
        h.submit(signal(a, VoiceInboundEvent::Offer(o)));
    }
    h.settle().await;
    tokio::time::advance(KEY_SWITCH_DELAY).await;
    h.settle().await;
    assert!(
        !h.script
            .log()
            .iter()
            .any(|l| matches!(l, Log::Frame { .. }))
    );

    publish.send(true).unwrap();
    h.settle().await;
    let log = h.script.log();
    let published = log
        .iter()
        .position(|l| *l == Log::Published { room: 1 })
        .unwrap();
    let first_frame = log
        .iter()
        .position(|l| *l == Log::Frame { room: 1 })
        .unwrap();
    let reset = log[published..first_frame].iter().position(|l| {
        *l == Log::SendWith {
            room: 1,
            slot: next_slot,
        }
    });
    assert!(reset.is_some(), "{log:?}");
    h.engine.close().await;
}

fn publishes(h: &Harness) -> usize {
    let log = h.script.log();
    log.iter()
        .filter(|l| matches!(l, Log::Publish { .. }))
        .count()
}

/// The next `count` publishes fail.
fn fail_publishes(h: &Harness, count: u32) {
    for _ in 0..count {
        h.script.hold_publish().send(false).unwrap();
    }
}

fn mute(h: &Harness, a: VoiceOwner, muted: bool) {
    h.submit(VoiceDirective::SetMuted { owner: a, muted });
}

/// A call whose microphone failed as often as the engine tries quickly.
async fn not_sent(more: u32) -> (Harness, VoiceOwner) {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let mut h = Harness::with_script(script, audio);
    fail_publishes(&h, MAX_PUBLISH_TRIES + more);
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    for wait in [0, 1, 2, 4] {
        h.settle().await;
        tokio::time::advance(Duration::from_secs(wait)).await;
    }
    let told = h.outputs(a).await;
    assert_eq!(
        told[3..],
        ["error:Microphone", "MicrophoneNotSent(true)"],
        "{told:?}"
    );
    assert_eq!(publishes(&h), MAX_PUBLISH_TRIES as usize);
    (h, a)
}

/// A failed publish is reported once and retried after 1, 2 and 4 s;
/// after the fourth failure the client hears that the microphone is not
/// sent, and the tries go on slowly.
#[tokio::test(start_paused = true)]
async fn a_failed_publish_is_reported_once_and_retried_with_backoff() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let mut h = Harness::with_script(script, audio);
    fail_publishes(&h, MAX_PUBLISH_TRIES + 1);
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    assert_eq!(
        h.outputs(a).await,
        [
            "connecting",
            "announce",
            "connected:true",
            "error:Microphone"
        ]
    );
    assert_eq!(publishes(&h), 1);
    for (n, wait) in [(2, 1), (3, 2), (4, 4), (5, 30), (6, 30)] {
        let not_sent = h.outputs(a).await;
        assert_eq!(not_sent.is_empty(), n != 5, "{n}: {not_sent:?}");
        tokio::time::advance(Duration::from_millis(wait * 1000 - 1)).await;
        h.settle().await;
        assert_eq!(publishes(&h), n - 1, "not before {wait} s");
        tokio::time::advance(Duration::from_millis(1)).await;
        h.settle().await;
        assert_eq!(publishes(&h), n);
    }
    // The sixth is taken.
    assert_eq!(h.outputs(a).await, ["MicrophoneNotSent(false)"]);
    assert!(h.script.log().contains(&Log::Frame { room: 1 }));
    tokio::time::advance(Duration::from_secs(60)).await;
    h.settle().await;
    assert_eq!(publishes(&h), 6);
    h.engine.close().await;
}

/// Who mutes and unmutes begins anew: a try at once, and a failure is told
/// again. Muted, nothing is missing and nothing is tried.
#[tokio::test(start_paused = true)]
async fn an_unmute_starts_a_failed_microphone_anew() {
    let (mut h, a) = not_sent(1).await;
    mute(&h, a, true);
    assert_eq!(h.outputs(a).await, ["MicrophoneNotSent(false)"]);
    tokio::time::advance(Duration::from_secs(60)).await;
    h.settle().await;
    assert_eq!(publishes(&h), 4);
    mute(&h, a, false);
    assert_eq!(h.outputs(a).await, ["error:Microphone"]);
    assert_eq!(publishes(&h), 5);
    // One second after the first failure of the new run.
    tokio::time::advance(Duration::from_secs(1)).await;
    h.settle().await;
    assert_eq!(publishes(&h), 6);
    assert!(h.script.log().contains(&Log::Frame { room: 1 }));
    assert!(h.outputs(a).await.is_empty());
    h.engine.close().await;
}

/// A restored connection is a reason to try at once.
#[tokio::test(start_paused = true)]
async fn a_reconnect_tries_a_failed_microphone_at_once() {
    let (mut h, a) = not_sent(0).await;
    h.script.signal(1, RoomSignal::Reconnecting).await;
    h.script.signal(1, RoomSignal::Reconnected).await;
    assert_eq!(
        h.outputs(a).await,
        ["reconnecting", "connected:true", "MicrophoneNotSent(false)"]
    );
    assert_eq!(publishes(&h), 5);
    h.engine.close().await;
}

/// While the connection is being restored nothing can be sent: nothing is
/// tried, and nobody is told that the microphone failed.
#[tokio::test(start_paused = true)]
async fn a_failed_microphone_waits_for_a_connection_that_is_being_restored() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let mut h = Harness::with_script(script, audio);
    fail_publishes(&h, 1);
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    h.script.signal(1, RoomSignal::Reconnecting).await;
    let told = h.outputs(a).await;
    assert_eq!(told[3..], ["error:Microphone", "reconnecting"], "{told:?}");
    mute(&h, a, true);
    mute(&h, a, false);
    tokio::time::sleep(Duration::from_secs(9)).await;
    assert!(h.outputs(a).await.is_empty());
    assert_eq!(publishes(&h), 1);

    h.script.signal(1, RoomSignal::Reconnected).await;
    assert_eq!(h.outputs(a).await, ["connected:true"]);
    assert_eq!(publishes(&h), 2);
    h.engine.close().await;
}

/// Rooms that fail one after the other are one run of failures: it is told
/// once.
#[tokio::test(start_paused = true)]
async fn a_failed_microphone_is_told_once_over_rooms() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let mut h = Harness::with_script(script, audio);
    fail_publishes(&h, 2);
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    let told = h.outputs(a).await;
    assert_eq!(told.last().unwrap(), "error:Microphone");
    h.script.signal(1, RoomSignal::Lost).await;
    assert_eq!(h.next(a).await.0, "reconnecting");
    assert_eq!(h.next(a).await.0, "connected:true");
    tokio::time::advance(Duration::from_secs(5)).await;
    assert!(h.outputs(a).await.is_empty());
    assert_eq!(publishes(&h), 3);
    h.engine.close().await;
}

/// In a new room the microphone still counts as not sent until it is, and
/// the first failure there is nothing new.
#[tokio::test(start_paused = true)]
async fn a_microphone_that_is_not_sent_stays_so_in_the_next_room() {
    let (mut h, a) = not_sent(1).await;
    h.script.signal(1, RoomSignal::Lost).await;
    assert_eq!(h.next(a).await.0, "reconnecting");
    assert_eq!(h.next(a).await.0, "connected:true");
    h.settle().await;
    assert!(h.outputs(a).await.is_empty());
    assert_eq!(publishes(&h), 5);
    assert_eq!(h.next(a).await.0, "MicrophoneNotSent(false)");
    h.engine.close().await;
}

/// How the microphone's publication went, without the rest.
fn mic_log(script: &Script) -> Vec<Log> {
    let mut log = script.log();
    log.retain(|l| {
        matches!(
            l,
            Log::Publish { .. } | Log::Attach | Log::Detach | Log::Withdraw { .. }
        )
    });
    log
}

/// A moderator's mute takes the right to speak, and with it the
/// publication; giving it back brings a new one, with the bit rate the
/// server asked for.
#[tokio::test(start_paused = true)]
async fn a_microphone_the_server_withdrew_is_published_again_once_allowed() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let mut h = Harness::with_script(script, audio);
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    let _ = h.outputs(a).await;
    h.submit(VoiceDirective::SetMicBitrate {
        owner: a,
        bitrate: 96_000,
    });
    h.script.signal(1, mic_right(true)).await;
    h.script.signal(1, mic_right(false)).await;
    h.script.signal(1, mic_right(false)).await;
    assert_eq!(h.outputs(a).await, ["ListenOnly(true)"]);
    let first = [
        Log::Publish { room: 1 },
        Log::Attach,
        Log::Detach,
        Log::Withdraw { room: 1 },
    ];
    assert_eq!(mic_log(&h.script), first);
    // Unmuting while it may not speak publishes nothing.
    for muted in [true, false] {
        h.submit(VoiceDirective::SetMuted { owner: a, muted });
    }
    tokio::time::advance(Duration::from_secs(60)).await;
    h.settle().await;
    assert_eq!(mic_log(&h.script), first);
    let _ = h.outputs(a).await;

    h.script.signal(1, mic_right(true)).await;
    assert_eq!(h.outputs(a).await, ["ListenOnly(false)"]);
    assert_eq!(
        mic_log(&h.script)[first.len()..],
        [Log::Publish { room: 1 }, Log::Attach]
    );
    assert_eq!(*h.script.bitrates.lock().unwrap(), [None, Some(96_000)]);
    h.engine.close().await;
}

/// The right goes away while the microphone is being published, and
/// comes back: what that publish made is withdrawn, never fed, and a
/// refused one is no error to report.
#[tokio::test(start_paused = true)]
async fn losing_the_right_to_speak_during_a_publish_ends_that_publication() {
    for taken in [true, false] {
        let script = Arc::new(Script::default());
        let audio = FakeAudio::new(script.clone());
        let mut h = Harness::with_script(script, audio);
        let publish = h.script.hold_publish();
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        let _ = h.outputs(a).await;
        h.script.signal(1, mic_right(false)).await;
        h.settle().await;
        publish.send(taken).unwrap();
        assert_eq!(h.outputs(a).await, ["ListenOnly(true)"]);
        assert!(!h.script.log().contains(&Log::Attach));
        assert_eq!(h.script.log().contains(&Log::Withdraw { room: 1 }), taken);
        h.script.signal(1, mic_right(true)).await;
        assert_eq!(h.outputs(a).await, ["ListenOnly(false)"]);
        assert_eq!(mic_log(&h.script).last(), Some(&Log::Attach));
        h.engine.close().await;
    }
}

/// The right to speak goes away and is back before the publish returns:
/// the media server dropped that publication, so another one is made.
#[tokio::test(start_paused = true)]
async fn a_right_to_speak_restored_during_a_publish_publishes_again() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let mut h = Harness::with_script(script, audio);
    let publish = h.script.hold_publish();
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    let _ = h.outputs(a).await;
    for allowed in [false, true] {
        h.script.signal(1, mic_right(allowed)).await;
        h.settle().await;
    }
    publish.send(true).unwrap();
    h.settle().await;
    assert_eq!(
        h.outputs(a).await,
        ["ListenOnly(true)", "ListenOnly(false)"]
    );
    assert_eq!(
        mic_log(&h.script),
        [
            Log::Publish { room: 1 },
            Log::Detach,
            Log::Withdraw { room: 1 },
            Log::Publish { room: 1 },
            Log::Attach
        ]
    );
    h.engine.close().await;
}

/// A user without the right to speak joins listen-only: nothing is
/// published or tried, and the client is told.
#[tokio::test(start_paused = true)]
async fn a_call_without_the_right_to_speak_publishes_nothing() {
    let script = Arc::new(Script::default());
    script.mic_refused.store(true, Ordering::SeqCst);
    let audio = FakeAudio::new(script.clone());
    let mut h = Harness::with_script(script, audio);
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    assert_eq!(
        h.outputs(a).await,
        [
            "connecting",
            "announce",
            "connected:true",
            "ListenOnly(true)"
        ]
    );
    assert!(mic_log(&h.script).is_empty());
    // The next room takes it.
    h.script.mic_refused.store(false, Ordering::SeqCst);
    h.script.signal(1, RoomSignal::Lost).await;
    h.settle().await;
    tokio::time::advance(rejoin_delay(1)).await;
    assert_eq!(
        h.outputs(a).await,
        ["reconnecting", "connected:true", "ListenOnly(false)"]
    );
    assert_eq!(mic_log(&h.script), [Log::Publish { room: 2 }, Log::Attach]);
    h.engine.close().await;
}

/// After a full reconnect the SDK publishes the microphone again. One
/// it could not, or that the room took back, is replaced.
#[tokio::test(start_paused = true)]
async fn a_microphone_lost_in_a_reconnect_is_replaced() {
    for ended in [
        &[RoomSignal::Reconnecting, RoomSignal::Reconnected][..],
        &[RoomSignal::Withdrawn][..],
    ] {
        let script = Arc::new(Script::default());
        let audio = FakeAudio::new(script.clone());
        let h = Harness::with_script(script, audio);
        let a = owner(1);
        h.start(a, KeyRole::Holder);
        h.settle().await;
        for gone in [false, true] {
            h.script.mic_gone.store(gone, Ordering::SeqCst);
            for signal in ended {
                let signal = match signal {
                    RoomSignal::Reconnecting => RoomSignal::Reconnecting,
                    RoomSignal::Reconnected => RoomSignal::Reconnected,
                    _ => RoomSignal::Withdrawn,
                };
                h.script.signal(1, signal).await;
            }
            h.settle().await;
            let publishes = 1 + usize::from(gone);
            let seen = mic_log(&h.script);
            let count = |log: &Log| seen.iter().filter(|l| *l == log).count();
            assert_eq!(count(&Log::Publish { room: 1 }), publishes);
            assert_eq!(count(&Log::Attach), publishes);
        }
        h.engine.close().await;
    }
}

/// A publish fails and the microphone is muted before its retry: the
/// retry time passes without waking the engine, nothing is published
/// while muted, and the unmute publishes once.
#[tokio::test(start_paused = true)]
async fn a_publish_retry_waits_quietly_while_muted() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let mut h = Harness::with_script(script, audio.clone());
    h.script.hold_publish().send(false).unwrap();
    let publishes = |h: &Harness| {
        h.script
            .log()
            .iter()
            .filter(|l| matches!(l, Log::Publish { .. }))
            .count()
    };
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    assert_eq!(
        h.outputs(a).await,
        [
            "connecting",
            "announce",
            "connected:true",
            "error:Microphone"
        ]
    );
    h.submit(VoiceDirective::SetMuted {
        owner: a,
        muted: true,
    });
    h.settle().await;
    // Well past every retry time.
    tokio::time::advance(Duration::from_secs(30)).await;
    h.settle().await;
    let asked = audio.asked.load(Ordering::SeqCst);
    for _ in 0..10 {
        h.settle().await;
    }
    assert!(
        audio.asked.load(Ordering::SeqCst) - asked <= 1,
        "the engine keeps waking while muted"
    );
    assert_eq!(publishes(&h), 1);
    h.submit(VoiceDirective::SetMuted {
        owner: a,
        muted: false,
    });
    h.settle().await;
    assert_eq!(publishes(&h), 2);
    assert!(h.script.log().contains(&Log::Frame { room: 1 }));
    h.engine.close().await;
}

/// A call starts muted and deafened: joined and secured, it publishes
/// nothing until the client sends both an unmute and an undeafen for it
/// (D-59), whichever comes first.
#[tokio::test(start_paused = true)]
async fn a_new_call_publishes_nothing_until_unmuted_and_undeafened() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let mut h = Harness::with_script(script, audio);
    let a = owner(1);
    h.submit(connect(a, KeyRole::Holder));
    assert_eq!(
        h.outputs(a).await,
        ["connecting", "announce", "connected:true"]
    );
    tokio::time::advance(Duration::from_secs(30)).await;
    h.settle().await;
    let published = |h: &Harness| h.script.log().contains(&Log::Publish { room: 1 });
    assert!(!published(&h), "a fresh call stays muted");
    assert_eq!(h.script.log()[..2], [Log::StartCall, Log::AudioMuted(true)]);
    h.submit(VoiceDirective::SetDeafened {
        owner: a,
        deafened: false,
    });
    h.settle().await;
    assert!(!published(&h), "still muted");
    h.submit(VoiceDirective::SetMuted {
        owner: a,
        muted: false,
    });
    h.settle().await;
    assert!(h.script.log().contains(&Log::Frame { room: 1 }));
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn a_muted_call_publishes_on_unmute_and_deafen_mutes_the_microphone() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let h = Harness::with_script(script, audio);
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.submit(VoiceDirective::SetMuted {
        owner: a,
        muted: true,
    });
    h.settle().await;
    assert!(!h.script.log().contains(&Log::Publish { room: 1 }));
    h.submit(VoiceDirective::SetMuted {
        owner: a,
        muted: false,
    });
    h.settle().await;
    assert!(h.script.log().contains(&Log::Frame { room: 1 }));
    h.submit(VoiceDirective::SetDeafened {
        owner: a,
        deafened: true,
    });
    h.settle().await;
    let log = h.script.log();
    assert_eq!(
        log[log.len() - 2..],
        [
            Log::AudioMuted(true),
            Log::MicMuted {
                room: 1,
                muted: true
            }
        ]
    );
    // Undeafen while still self-muted keeps the microphone muted.
    h.submit(VoiceDirective::SetMuted {
        owner: a,
        muted: true,
    });
    h.submit(VoiceDirective::SetDeafened {
        owner: a,
        deafened: false,
    });
    h.settle().await;
    assert_eq!(
        h.script.log().last(),
        Some(&Log::MicMuted {
            room: 1,
            muted: true
        })
    );
    h.engine.close().await;
}

#[tokio::test(start_paused = true)]
async fn the_gate_verdict_is_reported_as_the_speaking_ring() {
    let script = Arc::new(Script::default());
    let audio = FakeAudio::new(script.clone());
    let mut h = Harness::with_script(script, audio.clone());
    let a = owner(1);
    h.start(a, KeyRole::Holder);
    h.settle().await;
    let speak = |on: bool| format!("frame:{:?}", OutboundSignal::Speak(Some(on)));
    // No gate: no verdict, nothing sent.
    audio.events_tx.send(AudioEvent::Ring(None)).await.unwrap();
    audio
        .events_tx
        .send(AudioEvent::Ring(Some(false)))
        .await
        .unwrap();
    assert_eq!(
        h.outputs(a).await,
        ["connecting", "announce", "connected:true"]
    );
    audio
        .events_tx
        .send(AudioEvent::Ring(Some(true)))
        .await
        .unwrap();
    let lit = format!("speaking:[{ME}]");
    assert_eq!(h.outputs(a).await, [speak(true), lit]);
    // Repeated every second while lit.
    tokio::time::advance(Duration::from_secs(1)).await;
    assert_eq!(h.outputs(a).await, [speak(true)]);
    // A mute darkens the ring.
    h.submit(VoiceDirective::SetMuted {
        owner: a,
        muted: true,
    });
    assert_eq!(h.outputs(a).await, [speak(false), "speaking:[]".to_owned()]);
    tokio::time::advance(Duration::from_secs(3)).await;
    assert!(h.outputs(a).await.is_empty(), "silence is not repeated");
    // A device that cannot open is reported to the call, once; a late
    // report of an earlier call is not.
    for (call, status) in [
        (0, DeviceStatus::Switched),
        (1, DeviceStatus::Missing),
        (1, DeviceStatus::Failed),
        (1, DeviceStatus::Refused),
        (1, DeviceStatus::Working),
    ] {
        let kind = DeviceKind::AudioInput;
        let report = DeviceReport { kind, status };
        let event = AudioEvent::Device { call, report };
        audio.events_tx.send(event).await.unwrap();
    }
    assert_eq!(
        h.outputs(a).await,
        [
            "Device(DeviceReport { kind: AudioInput, status: Missing })",
            "Device(DeviceReport { kind: AudioInput, status: Working })"
        ]
    );
    h.engine.close().await;
}
