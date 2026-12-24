//! A join the user takes back before its answer.

use super::*;

const RIGHT: &str = "open sesame";

impl Setup {
    /// Asks for channel 11 with `password`, which the server holds.
    async fn asks_with(&self, password: &str) {
        let before = self.sent("voice_join");
        self.server
            .script(|x| x.voice_passwords = vec![(11, RIGHT)]);
        let password = SecretString::from(password.to_owned());
        (self.h)
            .join_voice_with_password(self.sid, ch(11), password)
            .unwrap();
        until("asked", || self.sent("voice_join") == before + 1).await;
    }
}

/// The call the user is in goes on, whatever the server made of the join.
#[tokio::test(start_paused = true)]
async fn a_join_taken_back_keeps_the_call() {
    for (password, connects, answers) in [("a guess", 1, true), (RIGHT, 2, true), (RIGHT, 1, false)]
    {
        let s = Setup::held().await;
        s.server.script(|x| {
            x.hold_voice_joins = answers;
            x.swallow_joins = !answers;
        });
        s.asks_with(password).await;
        s.h.cancel_voice_join(s.sid, ch(11));
        // Again, or for another channel: nothing waits for it any more.
        s.h.cancel_voice_join(s.sid, ch(11));
        until("sent", || s.sent("voice_join") == 3).await;
        s.server.release_voice_joins();
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert_eq!((s.held_in(), s.on_server()), (Some(ch(10)), Some(10)));
        assert_eq!((s.connects(), s.sent("voice_leave")), (connects, 0));
        assert_eq!(s.notices(), []);
        s.h.shutdown().await;
    }
}

/// Also when the server let that call go already, and the token is due.
#[tokio::test(start_paused = true)]
async fn a_join_taken_back_before_its_token_returns_to_the_call() {
    let s = Setup::held().await;
    s.server.script(|x| x.hold_voice_tokens = true);
    s.asks_with(RIGHT).await;
    until("let go", || s.held_in().is_none()).await;
    s.h.cancel_voice_join(s.sid, ch(11));
    s.server.script(|x| x.hold_voice_tokens = false);
    s.server.release_voice_tokens();
    until("back", || s.held_in() == Some(ch(10))).await;
    tokio::time::sleep(Duration::from_secs(30)).await;
    assert_eq!((s.held_in(), s.on_server()), (Some(ch(10)), Some(10)));
    assert_eq!(s.notices(), []);
    s.h.shutdown().await;
}

/// Out of no call the user is in none, and a call on another server goes on.
#[tokio::test(start_paused = true)]
async fn a_join_taken_back_ends_in_no_call_there() {
    for elsewhere in [false, true] {
        let s = Setup::new().await;
        let other = FakeServer::new();
        other.add_account(A, 7, "me");
        let conn = MemConnector::new(other.clone());
        let second = sign_in(&s.h, "two", &other, &conn, &s.clock).await;
        if elsewhere {
            s.h.join_voice(second, ch(10)).unwrap();
            until("held", || s.connects() == 1).await;
        }
        s.server.script(|x| x.hold_voice_joins = true);
        s.asks_with(RIGHT).await;
        s.h.cancel_voice_join(s.sid, ch(11));
        s.server.release_voice_joins();
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert_eq!(s.on_server(), None);
        assert_eq!(s.connects(), usize::from(elsewhere));
        assert_eq!(
            (s.idle(), other.call_of_token(A)),
            if elsewhere {
                (false, Some(10))
            } else {
                (true, None)
            }
        );
        assert_eq!(s.notices(), []);
        s.h.shutdown().await;
    }
}
