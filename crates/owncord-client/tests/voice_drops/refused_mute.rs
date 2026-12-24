//! The user's own mute or deafen that the server does not take.

use super::*;

impl Setup {
    /// Refuses the last frame of `kind` with `code`.
    fn refuse(&self, kind: &str, code: &str) {
        let frames = self.server.client_frames_of(A, kind);
        let id = &frames.last().unwrap()["id"];
        let why = json!({"code": code, "message": "refused"});
        let frame = json!({"type": "error", "id": id, "payload": why});
        self.server.inject_to(A, &frame.to_string());
    }
}

/// The others would see the old state until the next change, so it goes
/// again: as long as it came too fast, a few times when the server failed,
/// and not when it is not the user's to change.
#[tokio::test(start_paused = true)]
async fn a_refused_mute_is_sent_again() {
    let mute: fn(&ClientHandle, bool) = ClientHandle::set_voice_muted;
    let deafen: fn(&ClientHandle, bool) = ClientHandle::set_voice_deafened;
    for (kind, set) in [("voice_mute", mute), ("voice_deafen", deafen)] {
        for (code, refusals, frames) in [
            ("RATE_LIMITED", 6, 7),
            ("INTERNAL", 4, 4),
            ("FORBIDDEN", 1, 1),
        ] {
            let s = Setup::held().await;
            set(&s.h, true);
            for n in 1..=refusals {
                until("sent", || s.sent(kind) == n).await;
                s.refuse(kind, code);
            }
            tokio::time::sleep(Duration::from_secs(10)).await;
            assert_eq!(s.sent(kind), frames, "{kind} {code}");
            // Changed back in time, the server has it right.
            if code == "RATE_LIMITED" {
                s.refuse(kind, code);
                tokio::time::sleep(Duration::from_millis(100)).await;
                set(&s.h, false);
                tokio::time::sleep(Duration::from_secs(10)).await;
                assert_eq!(s.sent(kind), frames, "{kind}");
            }
            s.h.shutdown().await;
        }
    }
}
