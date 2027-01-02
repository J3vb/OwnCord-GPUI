//! The microphone check of the connection test: opens an input for a moment
//! outside any call and says whether sound arrives. Nothing is kept or sent.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

use owncord_voice_api::DeviceId;

use super::super::backend::{Backend, Direction, InputCallback, StreamHealth};
use super::super::host::with_shared_host;

/// How long the microphone has to send a first sound; a headset that
/// changes to its call profile takes most of a second.
const LISTEN: Duration = Duration::from_secs(2);

/// How often the wait looks.
const LOOK: Duration = Duration::from_millis(20);

/// What the check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MicProbe {
    /// The microphone works.
    Heard {
        /// The chosen one is gone; the system's default was checked.
        default_instead: bool,
    },
    /// It opened, and sent nothing but digital silence: muted at the device
    /// or kept away from apps by the system.
    Silent,
    /// The system lists no microphone.
    Missing,
    /// It did not open, or stopped at once.
    Failed,
    /// The system keeps it away from the app.
    Refused,
}

/// Checks `chosen`, or the default microphone when it is `None` or gone.
/// Blocks for up to two seconds plus the time the device takes to open; ends
/// early, without a result that counts, once `stop` is set.
#[must_use]
pub fn probe_microphone(chosen: Option<&DeviceId>, stop: &AtomicBool) -> MicProbe {
    with_shared_host(|host| probe_on(host, chosen, LISTEN, stop))
}

fn probe_on(
    host: &mut dyn Backend,
    chosen: Option<&DeviceId>,
    listen: Duration,
    stop: &AtomicBool,
) -> MicProbe {
    let devices = match host.list(Direction::Input) {
        Ok(devices) => devices,
        Err(e) => {
            tracing::warn!(target: "owncord_voice", error = %e, "microphone check: no device list");
            return MicProbe::Failed;
        }
    };
    let Some(default) = devices.first() else {
        return MicProbe::Missing;
    };
    let found = chosen.and_then(|id| devices.iter().find(|d| d.id == *id));
    let default_instead = chosen.is_some() && found.is_none();
    if stop.load(Ordering::Acquire) {
        return MicProbe::Silent;
    }
    let (sound, heard) = sync_channel(1);
    let health = Arc::new(StreamHealth::default());
    let stream = host.open_input(
        &found.unwrap_or(default).id,
        &mut |_rate| {
            let sound = sound.clone();
            let hear: InputCallback = Box::new(move |samples: &[f32], _channels| {
                if samples.iter().any(|s| *s != 0.0) {
                    let _ = sound.try_send(());
                }
            });
            Ok(hear)
        },
        Arc::clone(&health),
    );
    let _open = match stream {
        Ok(stream) => stream,
        Err(e) => {
            tracing::warn!(target: "owncord_voice", error = %e, "microphone check: did not open");
            return if health.refused() {
                MicProbe::Refused
            } else {
                MicProbe::Failed
            };
        }
    };
    let until = Instant::now() + listen;
    loop {
        if heard.recv_timeout(LOOK).is_ok() {
            return MicProbe::Heard { default_instead };
        }
        if health.failed() {
            return MicProbe::Failed;
        }
        if stop.load(Ordering::Acquire) || Instant::now() >= until {
            return MicProbe::Silent;
        }
    }
}

#[cfg(test)]
mod tests {
    use owncord_voice_api::{DeviceInfo, DeviceKind};

    use super::super::super::backend::{
        BackendError, Fault, InputFactory, OpenStream, OutputCallback,
    };
    use super::*;

    /// Inputs that call back once with `samples` when opened.
    struct Host {
        inputs: Vec<&'static str>,
        samples: [f32; 4],
        breaks: bool,
        opens: bool,
        kept_away: bool,
        opened: Vec<String>,
    }

    impl Default for Host {
        fn default() -> Self {
            Self {
                inputs: vec!["default", "headset"],
                samples: [0.0, 0.0, 0.1, 0.0],
                breaks: false,
                opens: true,
                kept_away: false,
                opened: Vec::new(),
            }
        }
    }

    impl Backend for Host {
        fn list(&mut self, _: Direction) -> Result<Vec<DeviceInfo>, BackendError> {
            Ok((self.inputs.iter().enumerate())
                .map(|(n, id)| DeviceInfo {
                    id: DeviceId(Arc::from(*id)),
                    kind: DeviceKind::AudioInput,
                    name: Arc::from(*id),
                    is_default: n == 0,
                    facing: None,
                })
                .collect())
        }

        fn open_input(
            &mut self,
            id: &DeviceId,
            data: InputFactory<'_>,
            health: Arc<StreamHealth>,
        ) -> Result<OpenStream, BackendError> {
            self.opened.push(id.0.to_string());
            if self.kept_away {
                health.refuse();
            }
            if !self.opens {
                return Err(BackendError("busy".into()));
            }
            data(48_000)?(&self.samples, 2);
            if self.breaks {
                health.report(Fault::Fatal);
            }
            Ok(Box::new(()))
        }

        fn open_output(
            &mut self,
            _: &DeviceId,
            _: OutputCallback,
            _: Arc<StreamHealth>,
        ) -> Result<OpenStream, BackendError> {
            Err(BackendError("no output here".into()))
        }
    }

    fn probe(host: &mut Host, chosen: Option<&str>) -> MicProbe {
        let chosen = chosen.map(|id| DeviceId(Arc::from(id)));
        probe_on(
            host,
            chosen.as_ref(),
            Duration::from_millis(30),
            &AtomicBool::new(false),
        )
    }

    #[test]
    fn the_chosen_microphone_is_checked_and_a_lost_one_falls_back() {
        let mut host = Host::default();
        let heard = |default_instead| MicProbe::Heard { default_instead };
        assert_eq!(probe(&mut host, Some("headset")), heard(false));
        assert_eq!(probe(&mut host, None), heard(false));
        assert_eq!(probe(&mut host, Some("unplugged")), heard(true));
        assert_eq!(host.opened, ["headset", "default", "default"]);
    }

    #[test]
    fn silence_a_break_and_a_refusal_are_told_apart() {
        let mut host = Host {
            samples: [0.0; 4],
            ..Host::default()
        };
        assert_eq!(probe(&mut host, None), MicProbe::Silent);
        host.breaks = true;
        assert_eq!(probe(&mut host, None), MicProbe::Failed);
        host.opens = false;
        assert_eq!(probe(&mut host, None), MicProbe::Failed);
        host.kept_away = true;
        assert_eq!(probe(&mut host, None), MicProbe::Refused);
        host.inputs.clear();
        assert_eq!(probe(&mut host, None), MicProbe::Missing);
    }

    #[test]
    fn a_stopped_check_leaves_the_microphone_alone() {
        let mut host = Host::default();
        let long = Duration::from_secs(600);
        let stop = AtomicBool::new(true);
        assert_eq!(probe_on(&mut host, None, long, &stop), MicProbe::Silent);
        assert!(host.opened.is_empty());
        host.samples = [0.0; 4];
        stop.store(false, Ordering::Release);
        std::thread::scope(|s| {
            let check = s.spawn(|| probe_on(&mut host, None, long, &stop));
            stop.store(true, Ordering::Release);
            assert_eq!(check.join().unwrap(), MicProbe::Silent, "ends early");
        });
    }
}
