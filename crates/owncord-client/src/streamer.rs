//! Streamer mode: while it is on, the app covers server addresses, invite
//! links, IP addresses, 2FA keys and recovery codes, and message notices leave
//! out who wrote and what. It is on because the user switched it on, or while
//! a reason holds: this device shares its screen, or a streaming program runs.
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/lib/prefs/streamerMode.ts`,
//! `Client/src/features/streamer-mode/streamerAuto.ts` and
//! `Client/src-tauri/src/game_activity/streaming.rs`.

use std::time::{Duration, Instant};

use owncord_platform::programs::{Program, running_programs};

/// Between two looks for a streaming program.
pub const OBS_POLL: Duration = Duration::from_secs(15);

/// How long it stays on by itself after the last reason went: a share that
/// drops and comes back, or a program not found once, must not uncover the
/// screen for a moment.
pub const HOLD: Duration = Duration::from_secs(10);

/// Whether other programs can be seen on this system.
pub const SEES_PROGRAMS: bool = cfg!(any(windows, target_os = "linux"));

/// The file names, lower case and without `.exe`, of the programs that count.
const STREAMING: [&str; 7] = [
    "obs",
    "obs64",
    "obs32",
    "streamlabs obs",
    "streamlabs desktop",
    "xsplit.core",
    "xsplit.broadcaster",
];

/// Whether OBS Studio, Streamlabs or XSplit runs; `false` when the system
/// does not say. Only yes or no leaves this module. Blocking: call it off the
/// UI thread.
#[must_use]
pub fn streaming_program_runs() -> bool {
    running_programs().is_some_and(|all| all.iter().any(streams))
}

fn streams(program: &Program) -> bool {
    program.paths.iter().any(|path| {
        let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let file = file.trim_end_matches(" (deleted)").to_lowercase();
        STREAMING.contains(&file.strip_suffix(".exe").unwrap_or(&file))
    })
}

/// What can turn it on by itself, and which of those the user wants.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reasons {
    /// This device shares its screen.
    pub sharing: bool,
    /// The user wants it on while they share.
    pub on_share: bool,
    /// A streaming program runs.
    pub obs: bool,
    /// The user wants it on while one runs.
    pub on_obs: bool,
}

impl Reasons {
    /// Whether one holds.
    #[must_use]
    pub const fn hold(self) -> bool {
        (self.sharing && self.on_share) || (self.obs && self.on_obs)
    }
}

/// The part that turns itself on and off.
#[derive(Debug, Clone, Copy, Default)]
pub struct Automatic {
    reasons: Reasons,
    on: bool,
    /// When it goes off, after the last reason went.
    until: Option<Instant>,
}

impl Automatic {
    /// Whether it is on.
    #[must_use]
    pub const fn on(&self) -> bool {
        self.on
    }

    /// What it goes by now.
    #[must_use]
    pub const fn reasons(&self) -> Reasons {
        self.reasons
    }

    /// When [`Self::update`] has to be called again, if nothing changes.
    #[must_use]
    pub const fn until(&self) -> Option<Instant> {
        self.until
    }

    /// Takes the reasons as they are `now`. A switch the user turned off
    /// counts at once; a reason that went by itself holds on for [`HOLD`].
    pub fn update(&mut self, reasons: Reasons, now: Instant) {
        let before = std::mem::replace(&mut self.reasons, reasons);
        if reasons.hold() {
            (self.on, self.until) = (true, None);
            return;
        }
        let switched_off =
            (before.on_share && !reasons.on_share) || (before.on_obs && !reasons.on_obs);
        if switched_off {
            (self.on, self.until) = (false, None);
        } else if self.on {
            let until = *self.until.get_or_insert(now + HOLD);
            if now >= until {
                (self.on, self.until) = (false, None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(path: &str) -> Program {
        Program {
            paths: vec![path.to_owned()],
            command: String::new(),
            started_at_ms: None,
        }
    }

    #[test]
    fn the_streaming_programs_count_on_both_systems() {
        for path in [
            r"C:\Program Files\obs-studio\bin\64bit\obs64.exe",
            r"C:\x\OBS32.exe",
            "/usr/bin/obs",
            "/usr/bin/obs (deleted)",
            "obs",
            r"C:\Users\u\Streamlabs OBS.exe",
            "Streamlabs Desktop.exe",
            "XSplit.Core.exe",
            "xsplit.broadcaster.exe",
        ] {
            assert!(streams(&program(path)), "{path}");
        }
        for path in [
            "obsidian.exe",
            "obs-browser-page.exe",
            "/opt/obs/helper",
            "obs64.dll",
            "mobs",
            "",
        ] {
            assert!(!streams(&program(path)), "{path}");
        }
    }

    const WANTED: Reasons = Reasons {
        sharing: false,
        on_share: true,
        obs: false,
        on_obs: true,
    };

    /// Edge case: the share drops and comes back during a reconnect.
    #[test]
    fn it_stays_on_through_a_short_gap() {
        let start = Instant::now();
        let sharing = Reasons {
            sharing: true,
            ..WANTED
        };
        let mut auto = Automatic::default();
        auto.update(WANTED, start);
        assert!(!auto.on());
        auto.update(sharing, start);
        assert!(auto.on());
        auto.update(WANTED, start);
        assert_eq!((auto.on(), auto.until()), (true, Some(start + HOLD)));
        auto.update(sharing, start + HOLD / 2);
        assert_eq!((auto.on(), auto.until()), (true, None));
        auto.update(WANTED, start + HOLD);
        auto.update(WANTED, start + HOLD * 3 / 2);
        assert!(auto.on(), "the time counts from the last gap");
        auto.update(WANTED, start + HOLD * 2);
        assert_eq!((auto.on(), auto.until()), (false, None));
    }

    #[test]
    fn a_switch_turned_off_counts_at_once_unless_another_reason_holds() {
        let now = Instant::now();
        let both = Reasons {
            sharing: true,
            obs: true,
            ..WANTED
        };
        let mut auto = Automatic::default();
        auto.update(both, now);
        auto.update(
            Reasons {
                on_obs: false,
                ..both
            },
            now,
        );
        assert!(auto.on(), "still sharing");
        auto.update(
            Reasons {
                on_obs: false,
                on_share: false,
                ..both
            },
            now,
        );
        assert_eq!((auto.on(), auto.until()), (false, None));
    }
}
