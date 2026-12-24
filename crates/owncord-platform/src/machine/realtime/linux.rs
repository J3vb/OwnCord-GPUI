//! Linux: the soft `RLIMIT_RTPRIO` goes to 0.
//!
//! libwebrtc asks for `SCHED_FIFO` on every thread it starts, the video
//! encoders included, and gets it wherever the session's limit allows it
//! (distributions tuned for sound do, most desktops do not). A screen share
//! then brings PipeWire's realtime module in, which may ask RTKit for help,
//! and RTKit caps `RLIMIT_RTTIME` at 200 ms for the whole process. From then
//! on the kernel ends the process once a realtime thread runs that long
//! without sleeping, which a software encoder does.
//!
//! With the limit at 0 libwebrtc's threads stay on the normal scheduler, as
//! they do on a default desktop. PipeWire's own thread gets its priority from
//! RTKit or the portal, which need no limit here. Only the soft limit moves,
//! so a program started from the app can raise it again.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src-tauri/src/realtime_limits.rs`.

use std::io;

pub(super) fn refuse() -> Option<String> {
    Some(match lower() {
        Ok((0, hard)) => format!("off already, {} allowed", amount(hard)),
        Ok((soft, hard)) => format!("{} of {} lowered to 0", amount(soft), amount(hard)),
        Err(e) => format!("not changed: {e}"),
    })
}

/// The soft and the hard limit as they were.
fn lower() -> io::Result<(libc::rlim_t, libc::rlim_t)> {
    let was = limit()?;
    if was.rlim_cur > 0 {
        let next = libc::rlimit { rlim_cur: 0, ..was };
        // SAFETY: setrlimit(2) reads the struct it is given.
        if unsafe { libc::setrlimit(libc::RLIMIT_RTPRIO, &raw const next) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok((was.rlim_cur, was.rlim_max))
}

fn limit() -> io::Result<libc::rlimit> {
    let mut now = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit(2) fills the struct it is given.
    if unsafe { libc::getrlimit(libc::RLIMIT_RTPRIO, &raw mut now) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(now)
}

fn amount(value: libc::rlim_t) -> String {
    if value == libc::RLIM_INFINITY {
        "unlimited".to_owned()
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The limit is the whole process's, so one test owns it.
    #[test]
    fn the_soft_limit_goes_to_zero_and_the_hard_one_stays() {
        let before = limit().unwrap();
        assert_eq!(lower().unwrap(), (before.rlim_cur, before.rlim_max));
        let after = limit().unwrap();
        assert_eq!((after.rlim_cur, after.rlim_max), (0, before.rlim_max));
        // Nothing is left to lower the second time.
        assert_eq!(lower().unwrap(), (0, before.rlim_max));
        assert!(refuse().unwrap().starts_with("off already"));
    }
}
