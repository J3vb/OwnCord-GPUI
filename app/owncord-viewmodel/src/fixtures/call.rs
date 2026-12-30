//! A sample call: who is in it, what they share and what rings.

use std::sync::Arc;

use gpui::{App, Entity};
use owncord_client::types::{
    CallMedia, CallStatus, CallsView, CameraState, ChannelId, DeltaGroup, DeltaKind, EngineState,
    IncomingCall, JoinAttempt, PeerSecurity, PeerTrust, RequestId, Rev, RosterCounts, SessionId,
    SharedSound, SoundShareState, SoundSource, Traffic, VoiceOwner, VoiceQuality, VoiceStateRow,
    VoiceWatching,
};

use super::{LOUNGE, id, person_name, user};
use crate::models::ViewModels;

/// The first `people` sample people are in Lounge; `cameras` have their
/// camera on and `screens` share a screen (the sample user's own come from
/// the call, [`call_with_camera`]).
pub fn lounge(
    models: &Entity<ViewModels>,
    session: SessionId,
    people: i64,
    cameras: &[i64],
    screens: &[i64],
    cx: &mut App,
) {
    let roster = (1..=people)
        .map(|n| VoiceStateRow {
            channel_id: id(LOUNGE, ChannelId::new),
            user_id: user(n),
            muted: n == 3,
            deafened: false,
            server_muted: false,
            server_deafened: false,
            camera: cameras.contains(&n),
            screenshare: screens.contains(&n),
        })
        .collect();
    let group = DeltaGroup::new(
        session,
        Rev(50),
        vec![DeltaKind::VoiceRosterChanged {
            roster,
            counts: RosterCounts::default(),
        }],
    );
    models.update(cx, |m, cx| {
        m.apply_group(group, cx);
    });
}

/// The sample user's call in Lounge on `session`, as the client reports it
/// once connected and secured, speaking; `elapsed` ago.
pub fn call(
    models: &Entity<ViewModels>,
    session: SessionId,
    elapsed: std::time::Duration,
    cx: &mut App,
) {
    call_with_camera(models, session, elapsed, CameraState::Off, cx);
}

/// [`call`] with the sample user's own camera as given.
pub fn call_with_camera(
    models: &Entity<ViewModels>,
    session: SessionId,
    elapsed: std::time::Duration,
    camera: CameraState,
    cx: &mut App,
) {
    held(models, session, LOUNGE, elapsed, camera, cx);
}

/// The call of [`call`] measured these pings, one every two seconds, and
/// what a voice call carries.
pub fn measure(models: &Entity<ViewModels>, pings: &[u32], cx: &mut App) {
    let CallStatus::Held {
        owner,
        mut media,
        moved,
    } = models.read(cx).voice.read(cx).status().clone()
    else {
        return;
    };
    for ms in pings {
        media.sound = Some((128_000, VoiceQuality::High));
        media.measured += 1;
        media.rtt_ms = Some(*ms);
        let traffic = |bytes_per_sec, packets, total_bytes| Traffic {
            bytes_per_sec,
            packets,
            total_bytes,
        };
        media.sent = traffic(8_120, 6_204, 6_010_000);
        media.received = traffic(15_600, 12_110, 11_400_000);
        let status = CallStatus::Held {
            owner,
            media: media.clone(),
            moved,
        };
        models.update(cx, |m, cx| {
            m.set_call_status(status, std::time::Instant::now(), cx);
        });
    }
}

/// The music of the held call: whether the user shares some, who else does,
/// and what the others watch and hear.
pub fn music(
    models: &Entity<ViewModels>,
    own: SoundShareState,
    sharers: &[i64],
    others: &[VoiceWatching],
    cx: &mut App,
) {
    let mut status = models.read(cx).voice.read(cx).status().clone();
    let CallStatus::Held { media, .. } = &mut status else {
        return;
    };
    media.music = own;
    let sound = |n: &i64| SoundSource {
        user: user(*n),
        sound: SharedSound::Music,
    };
    media.shared_sounds = sharers.iter().map(sound).collect();
    media.watching = others.into();
    models.update(cx, |m, cx| {
        m.set_call_status(status, std::time::Instant::now(), cx);
    });
}

/// What the call knows about the others' keys: who, how far they are
/// trusted, and the safety number, which stands for the key too. The user
/// has the number `OWN1 OWN2`.
pub fn identities(
    models: &Entity<ViewModels>,
    peers: &[(i64, PeerTrust, Option<&str>)],
    cx: &mut App,
) {
    let mut status = models.read(cx).voice.read(cx).status().clone();
    let CallStatus::Held { media, .. } = &mut status else {
        return;
    };
    media.own_safety = Some(Arc::from("OWN1 OWN2"));
    let peers = peers.iter().map(|(who, trust, number)| {
        let peer = PeerSecurity {
            user: user(*who),
            trust: *trust,
            safety_number: number.map(Arc::from),
            key: number.map(Arc::from),
        };
        (peer.user, peer)
    });
    media.peers = Arc::new(peers.collect());
    models.update(cx, |m, cx| {
        m.set_call_status(status, std::time::Instant::now(), cx);
    });
}

/// The sound of `people` arrives in the call and does not decrypt.
pub fn not_decrypted(models: &Entity<ViewModels>, people: &[i64], cx: &mut App) {
    let people = people.iter().map(|n| user(*n)).collect();
    change_media(models, cx, |media| media.not_decrypted = people);
}

/// The call has no room yet, as `who` holds its key and does not answer.
pub fn waits_for(models: &Entity<ViewModels>, who: i64, cx: &mut App) {
    change_media(models, cx, |media| {
        media.state = Some(EngineState::Connecting);
        media.waits_for = Some(user(who));
    });
}

fn change_media(models: &Entity<ViewModels>, cx: &mut App, change: impl FnOnce(&mut CallMedia)) {
    let mut status = models.read(cx).voice.read(cx).status().clone();
    let CallStatus::Held { media, .. } = &mut status else {
        return;
    };
    change(media);
    models.update(cx, |m, cx| {
        m.set_call_status(status, std::time::Instant::now(), cx);
    });
}

/// [`call`] in `channel`.
pub fn call_in(
    models: &Entity<ViewModels>,
    session: SessionId,
    channel: i64,
    elapsed: std::time::Duration,
    cx: &mut App,
) {
    held(models, session, channel, elapsed, CameraState::Off, cx);
}

/// The sample user's call in `channel`.
fn held(
    models: &Entity<ViewModels>,
    session: SessionId,
    channel: i64,
    elapsed: std::time::Duration,
    camera: CameraState,
    cx: &mut App,
) {
    let owner = VoiceOwner {
        session_id: session,
        channel: id(channel, ChannelId::new),
        join_attempt: JoinAttempt(1),
        request_id: RequestId::from_random_bytes([1; 16]),
    };
    let media = CallMedia {
        state: Some(EngineState::Connected { secured: true }),
        was_connected: true,
        speaking: Arc::from([user(1)]),
        own_speaking: true,
        camera,
        ..CallMedia::default()
    };
    let started = std::time::Instant::now()
        .checked_sub(elapsed)
        .unwrap_or_else(std::time::Instant::now);
    models.update(cx, |m, cx| {
        m.set_call_status(
            CallStatus::Joining {
                session,
                channel: owner.channel,
                moved: false,
                resumes: Default::default(),
            },
            started,
            cx,
        );
        m.set_call_status(
            CallStatus::Held {
                owner,
                media,
                moved: false,
            },
            started,
            cx,
        );
    });
}

/// The call that rings on `session`: `(DM, who calls, until when)`, or none.
pub fn set_ring(
    models: &Entity<ViewModels>,
    session: SessionId,
    ring: Option<(i64, i64, std::time::Instant)>,
    cx: &mut App,
) {
    let incoming = ring.map(|(channel, from, until)| IncomingCall {
        channel: id(channel, ChannelId::new),
        from: user(from),
        username: Arc::from(person_name(from)),
        until,
    });
    let calls = CallsView {
        incoming,
        ..CallsView::default()
    };
    set_calls(models, session, calls, cx);
}

/// `session`'s DM calls, as core sends them.
pub fn set_calls(models: &Entity<ViewModels>, session: SessionId, calls: CallsView, cx: &mut App) {
    let calls = Arc::new(calls);
    let group = DeltaGroup::new(session, Rev(101), vec![DeltaKind::CallsChanged { calls }]);
    models.update(cx, |m, cx| m.apply_group(group, cx));
}

/// Who is in the voice channel `channel` of `session`, and nobody anywhere
/// else.
pub fn set_voice(
    models: &Entity<ViewModels>,
    session: SessionId,
    channel: i64,
    people: &[i64],
    cx: &mut App,
) {
    let roster = people.iter().map(|n| voice_state(channel, *n)).collect();
    let group = DeltaGroup::new(
        session,
        Rev(102),
        vec![DeltaKind::VoiceRosterChanged {
            roster,
            counts: RosterCounts::default(),
        }],
    );
    models.update(cx, |m, cx| m.apply_group(group, cx));
}

pub(super) fn voice_state(channel: i64, n: i64) -> VoiceStateRow {
    VoiceStateRow {
        channel_id: id(channel, ChannelId::new),
        user_id: user(n),
        muted: false,
        deafened: false,
        server_muted: false,
        server_deafened: false,
        camera: false,
        screenshare: false,
    }
}
