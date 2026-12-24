//! Keeps this process's own threads off realtime scheduling (Linux). After
//! J3vb/OwnCord `Client/src-tauri/src/realtime_limits.rs` (AGPL-3.0).
//!
//! libwebrtc asks for `SCHED_FIFO` on every thread it starts, the video
//! encoders included, and gets it wherever the session's `RLIMIT_RTPRIO`
//! allows (distributions tuned for audio grant it, most do not). A shared
//! screen on Wayland then loads PipeWire's realtime module into the process,
//! which can cap `RLIMIT_RTTIME` at 200 ms for all of it. From then on the
//! kernel ends the process, with no signal a handler sees, once a realtime
//! thread runs that long without sleeping, as a software encoder does.
//!
//! With a soft `RLIMIT_RTPRIO` of 0 libwebrtc's request is refused, and its
//! threads run as they do on any other desktop. PipeWire still makes its own
//! data thread realtime through RTKit or the desktop portal, which need no
//! limit here. The hard limit stays, so a program started from the app can
//! raise the soft one again.

#[cfg(target_os = "linux")]
pub use linux::{drop_realtime_priority, realtime_limits};

/// See the Linux one: nothing to do elsewhere.
#[cfg(not(target_os = "linux"))]
pub fn drop_realtime_priority() {}

/// See the Linux one.
#[cfg(not(target_os = "linux"))]
#[must_use]
pub fn realtime_limits() -> Option<String> {
    None
}

#[cfg(target_os = "linux")]
mod linux {
    use std::io;
    use std::sync::OnceLock;

    /// What [`drop_realtime_priority`] found and did.
    static AT_START: OnceLock<Outcome> = OnceLock::new();

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Outcome {
        /// The soft limit was 0 already.
        AlreadyOff { hard: libc::rlim_t },
        Lowered {
            soft: libc::rlim_t,
            hard: libc::rlim_t,
        },
        /// The errno of the failed call.
        Failed(Option<i32>),
    }

    fn limit(resource: libc::__rlimit_resource_t) -> Result<libc::rlimit, Option<i32>> {
        let mut now = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit(2) fills the struct it is given.
        if unsafe { libc::getrlimit(resource, &raw mut now) } != 0 {
            return Err(io::Error::last_os_error().raw_os_error());
        }
        Ok(now)
    }

    /// What to set in place of `now`; `None` when that is there already.
    fn without_soft(now: libc::rlimit) -> Option<libc::rlimit> {
        (now.rlim_cur != 0).then_some(libc::rlimit {
            rlim_cur: 0,
            rlim_max: now.rlim_max,
        })
    }

    fn lower() -> Outcome {
        let now = match limit(libc::RLIMIT_RTPRIO) {
            Ok(now) => now,
            Err(errno) => return Outcome::Failed(errno),
        };
        let (soft, hard) = (now.rlim_cur, now.rlim_max);
        let Some(next) = without_soft(now) else {
            return Outcome::AlreadyOff { hard };
        };
        // SAFETY: setrlimit(2) reads the struct; lowering a soft limit needs
        // no rights.
        if unsafe { libc::setrlimit(libc::RLIMIT_RTPRIO, &raw const next) } != 0 {
            return Outcome::Failed(io::Error::last_os_error().raw_os_error());
        }
        Outcome::Lowered { soft, hard }
    }

    /// Lowers the soft limit of realtime priority to 0. For the start of
    /// `main`, before there is another thread. When it fails the process stays
    /// as it was.
    pub fn drop_realtime_priority() {
        AT_START.get_or_init(lower);
    }

    fn amount(value: libc::rlim_t) -> String {
        if value == libc::RLIM_INFINITY {
            "unlimited".into()
        } else {
            value.to_string()
        }
    }

    fn describe(outcome: Option<Outcome>, rttime: Result<libc::rlimit, Option<i32>>) -> String {
        let rtprio = match outcome {
            None => "not changed".into(),
            Some(Outcome::AlreadyOff { hard }) => format!("0/{}", amount(hard)),
            Some(Outcome::Lowered { soft, hard }) => {
                format!("{}/{} lowered to 0", amount(soft), amount(hard))
            }
            Some(Outcome::Failed(errno)) => {
                let errno = errno.map_or("unknown".into(), |e| e.to_string());
                format!("not changed (errno {errno})")
            }
        };
        let rttime = rttime.map_or("unknown".into(), |l| {
            format!("{}/{}", amount(l.rlim_cur), amount(l.rlim_max))
        });
        format!("rtprio={rtprio}, rttime_us={rttime}")
    }

    /// The limits as `soft/hard`, for the log.
    #[must_use]
    pub fn realtime_limits() -> Option<String> {
        let outcome = AT_START.get().copied();
        Some(describe(outcome, limit(libc::RLIMIT_RTTIME)))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_soft_limit_drops_to_zero_and_the_hard_limit_stays() {
            // Most systems a test runs on grant nothing to begin with.
            let granted = libc::rlimit {
                rlim_cur: 95,
                rlim_max: 99,
            };
            let next = without_soft(granted).unwrap();
            assert_eq!((next.rlim_cur, next.rlim_max), (0, 99));
            assert!(without_soft(next).is_none());

            let before = limit(libc::RLIMIT_RTPRIO).unwrap();
            let (soft, hard) = (before.rlim_cur, before.rlim_max);
            let first = lower();
            let after = limit(libc::RLIMIT_RTPRIO).unwrap();
            assert_eq!((after.rlim_cur, after.rlim_max), (0, hard));
            if soft == 0 {
                assert_eq!(first, Outcome::AlreadyOff { hard });
            } else {
                assert_eq!(first, Outcome::Lowered { soft, hard });
            }
            // Nothing is left to lower.
            assert_eq!(lower(), Outcome::AlreadyOff { hard });
        }

        #[test]
        fn the_log_says_what_was_found_and_done() {
            let rttime = |soft, hard| {
                Ok(libc::rlimit {
                    rlim_cur: soft,
                    rlim_max: hard,
                })
            };
            let lowered = Outcome::Lowered { soft: 99, hard: 99 };
            let any = rttime(libc::RLIM_INFINITY, libc::RLIM_INFINITY);
            assert_eq!(
                describe(Some(lowered), any),
                "rtprio=99/99 lowered to 0, rttime_us=unlimited/unlimited"
            );
            let off = Outcome::AlreadyOff { hard: 0 };
            assert_eq!(
                describe(Some(off), rttime(200_000, 200_000)),
                "rtprio=0/0, rttime_us=200000/200000"
            );
            assert_eq!(
                describe(Some(Outcome::Failed(Some(1))), Err(None)),
                "rtprio=not changed (errno 1), rttime_us=unknown"
            );
            assert_eq!(
                describe(None, Err(None)),
                "rtprio=not changed, rttime_us=unknown"
            );
        }
    }
}
