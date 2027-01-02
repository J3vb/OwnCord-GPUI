//! The `oc-audio` thread: it opens, switches, watches and closes the streams
//! as the shared state asks.

use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, PoisonError};
use std::time::Instant;

use owncord_voice_api::{DeviceId, DeviceInfo, DeviceStatus, MicPreview};

use super::backend::{Backend, BackendError, Direction, InputCallback, StreamHealth};
use super::capture::Sender;
use super::frames::{CHECK_EVERY, FOLLOW_EVERY};
use super::lane::{
    BREAK_WINDOW, Lane, MAX_BREAKS, Open, REFUSE_EXPIRY, SETTLE, break_delay, kind_of, resolve,
};
use super::system::{Shared, Wanted, lock};

/// Commands to the device thread. Wakes are coalesced (at most one is
/// queued), so the queue only ever holds a wake and the stop.
pub(super) const COMMANDS: usize = 4;

pub(super) enum Cmd {
    /// Look at the shared state again (wanted state, device list request).
    Wake,
    Stop,
}

pub(super) struct DeviceThread {
    backend: Box<dyn Backend>,
    shared: Arc<Shared>,
    wanted: Wanted,
    inputs: Vec<DeviceInfo>,
    outputs: Vec<DeviceInfo>,
    input: Lane,
    output: Lane,
}

impl DeviceThread {
    pub(super) fn new(backend: Box<dyn Backend>, shared: Arc<Shared>) -> Self {
        Self {
            backend,
            shared,
            wanted: Wanted::default(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            input: Lane::default(),
            output: Lane::default(),
        }
    }

    /// One turn per wake, and every [`CHECK_EVERY`] while a call runs or a
    /// stream is open; between calls it sleeps until woken.
    pub(super) fn run(mut self, inbox: &Receiver<Cmd>) {
        self.refresh();
        let mut follow_at = Instant::now() + FOLLOW_EVERY;
        loop {
            // Cleared before reading: a change made after this wakes again.
            self.shared.wake.store(false, Ordering::Release);
            if self.shared.refresh.swap(false, Ordering::AcqRel) {
                self.refresh();
            }
            let mut follow = self.sync();
            let now = Instant::now();
            self.recover(now);
            if self.wanted.active() && now >= follow_at {
                follow_at = now + FOLLOW_EVERY;
                self.refresh();
                follow = true;
            }
            self.apply(follow, now);
            self.watch(now);
            self.shared.control().flush();
            let busy =
                self.wanted.active() || self.input.open.is_some() || self.output.open.is_some();
            let cmd = if busy {
                inbox.recv_timeout(CHECK_EVERY)
            } else {
                inbox.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match cmd {
                Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(Cmd::Wake) | Err(RecvTimeoutError::Timeout) => {}
            }
        }
        // Capture first: its sender must not outlive the call's sink.
        self.input.open = None;
        self.output.open = None;
    }

    /// Takes the wanted state. A new call or a new choice forgives earlier
    /// failures; a new choice also lists devices again. Returns whether the
    /// running streams should follow their selection now.
    fn sync(&mut self) -> bool {
        let before = std::mem::replace(&mut self.wanted, self.shared.wanted());
        // A microphone stream never outlives what it was opened for: the
        // settings' level, or one call.
        if self.wanted.call != before.call {
            self.input.open = None;
        }
        // By name: the end of the call before may have gone unseen.
        if self.wanted.call.is_some() && self.wanted.call != before.call {
            self.input.forgive();
            self.output.forgive();
        }
        if self.wanted.preview != before.preview && self.wanted.call.is_none() {
            if before.preview == MicPreview::Off {
                self.input.forgive();
            }
            if self.wanted.preview == MicPreview::Hear {
                self.output.forgive();
            }
        }
        let input = before.selection.input != self.wanted.selection.input;
        let output = before.selection.output != self.wanted.selection.output;
        if input {
            self.input.forgive();
        }
        if output {
            self.output.forgive();
        }
        // What was reported stays, so that it is taken back once one works.
        let asked = before.mic_asks != self.wanted.mic_asks;
        if asked {
            self.input.retry();
        }
        if input || output || asked {
            self.refresh();
        }
        input || output
    }

    /// Lists both directions and publishes the list. A host that does not
    /// answer keeps the last list. A refused device that left the list is
    /// forgotten, so it is tried again when it returns. On a new connection
    /// to the sound server both streams are opened anew.
    fn refresh(&mut self) {
        let ticket = self.shared.asked.load(Ordering::SeqCst);
        if let Ok(list) = self.backend.list(Direction::Input) {
            self.inputs = list;
        }
        if let Ok(list) = self.backend.list(Direction::Output) {
            self.outputs = list;
        }
        if self.backend.renewed() {
            for lane in [&mut self.input, &mut self.output] {
                lane.open = None;
                lane.retry();
            }
        }
        for (lane, listed) in [
            (&mut self.input, &self.inputs),
            (&mut self.output, &self.outputs),
        ] {
            lane.refused.retain(|d| listed.iter().any(|l| l.id == *d));
        }
        let all: Arc<[DeviceInfo]> = self.inputs.iter().chain(&self.outputs).cloned().collect();
        *self
            .shared
            .devices
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = all;
        *lock(&self.shared.served) = ticket;
        self.shared.listed.notify_all();
    }

    fn want(&self, direction: Direction) -> bool {
        match direction {
            // In a call its own rules hold: a mute closes the microphone
            // whoever watches it.
            Direction::Input => match self.wanted.call {
                Some(_) => self.wanted.capture,
                None => self.wanted.preview != MicPreview::Off,
            },
            Direction::Output => {
                self.wanted.call.is_some() || self.wanted.preview == MicPreview::Hear
            }
        }
    }

    fn lane(&mut self, direction: Direction) -> &mut Lane {
        match direction {
            Direction::Input => &mut self.input,
            Direction::Output => &mut self.output,
        }
    }

    /// The device `direction` should be on: its selection resolved among
    /// the listed devices not refused. The flag says it is a fallback.
    fn target(&self, direction: Direction) -> Option<(DeviceId, bool)> {
        let (selected, listed, lane) = match direction {
            Direction::Input => (
                self.wanted.selection.input.as_ref(),
                &self.inputs,
                &self.input,
            ),
            Direction::Output => (
                self.wanted.selection.output.as_ref(),
                &self.outputs,
                &self.output,
            ),
        };
        let usable: Vec<DeviceInfo> = listed
            .iter()
            .filter(|d| !lane.refused.contains(&d.id))
            .cloned()
            .collect();
        resolve(selected, &usable)
    }

    /// Brings both streams to the wanted state. `follow` also moves a
    /// running stream to the device its selection resolves to now (a new
    /// choice, a moved default, a chosen device that came back). The output
    /// first: a microphone that does not answer takes five seconds. The
    /// device a stream leaves is noted, for [`Self::opened_on`]: one that was
    /// unplugged need not have reported it, as a sound server moves the
    /// stream to another device without a word.
    fn apply(&mut self, follow: bool, now: Instant) {
        for direction in [Direction::Output, Direction::Input] {
            let wanted = self.want(direction);
            let open = self.lane(direction).open.as_ref().map(|o| o.device.clone());
            match (wanted, open) {
                (false, Some(on)) => {
                    let lane = self.lane(direction);
                    lane.open = None;
                    lane.left = Some(on);
                }
                // The speaker does not wait for the user's answer.
                (true, None) if direction == Direction::Input && self.backend.asking() => {}
                (true, None) => self.open(direction, now),
                (true, Some(on))
                    if follow && self.target(direction).is_some_and(|(t, _)| t != on) =>
                {
                    self.lane(direction).left = Some(on);
                    self.open(direction, now);
                }
                _ => {}
            }
        }
    }

    /// Closes a stream the host reported broken. It is reopened (on its
    /// device or the fallback) after a delay that doubles with each break;
    /// a device that breaks [`MAX_BREAKS`] times within [`BREAK_WINDOW`] is
    /// given up.
    fn recover(&mut self, now: Instant) {
        let mut broke = false;
        for direction in [Direction::Input, Direction::Output] {
            let lane = self.lane(direction);
            let Some(device) = lane
                .open
                .as_ref()
                .filter(|o| o.health.failed() || o.sender.as_ref().is_some_and(Sender::ended))
                .map(|o| o.device.clone())
            else {
                continue;
            };
            lane.open = None;
            lane.left = Some(device.clone());
            if lane.broke_on.as_ref() != Some(&device) {
                lane.broke_on = Some(device.clone());
                lane.breaks.clear();
            }
            lane.breaks
                .retain(|t| now.duration_since(*t) < BREAK_WINDOW);
            lane.breaks.push(now);
            let breaks = lane.breaks.len();
            if breaks >= MAX_BREAKS {
                if lane.warn.ready(now) {
                    tracing::warn!(target: "owncord_voice", ?direction, "audio stream keeps stopping; using another device");
                }
                lane.refused.push(device);
                lane.broke_on = None;
                lane.breaks.clear();
                lane.retry_at = None;
            } else {
                if lane.warn.ready(now) {
                    tracing::info!(target: "owncord_voice", ?direction, breaks, "audio stream stopped; reopening");
                }
                lane.retry_at = Some(now + break_delay(breaks));
            }
            broke = true;
        }
        if broke {
            self.refresh();
        }
    }

    /// Logs glitches (at most once a minute per direction) and reports a
    /// failed direction working once its stream has run for [`SETTLE`]. A
    /// microphone test can be heard once both are open.
    fn watch(&mut self, now: Instant) {
        let call = self.wanted.call;
        let both = self.input.open.is_some() && self.output.open.is_some();
        if both && call.is_none() && self.wanted.preview == MicPreview::Hear {
            self.shared.hear_self.set_failed(false);
        }
        for direction in [Direction::Input, Direction::Output] {
            let lane = self.lane(direction);
            let Some(open) = lane.open.as_mut() else {
                continue;
            };
            let glitches = open.health.glitches();
            if glitches > open.glitches && lane.glitch_note.ready(now) {
                tracing::info!(
                    target: "owncord_voice",
                    ?direction,
                    glitches = glitches - open.glitches,
                    "audio stream glitches"
                );
                open.glitches = glitches;
            }
            let ran = now.duration_since(open.since);
            if ran >= BREAK_WINDOW {
                lane.breaks.clear();
            }
            if ran >= SETTLE && std::mem::take(&mut lane.reported) {
                self.shared
                    .report(call, kind_of(direction), DeviceStatus::Working);
            }
        }
    }

    /// Tells the engine once that `direction` has no working device; the
    /// system may keep them away from the app (`refused`).
    fn report_failed(&mut self, direction: Direction, refused: bool) {
        let status = match direction {
            Direction::Input if self.inputs.is_empty() => DeviceStatus::Missing,
            Direction::Output if self.outputs.is_empty() => DeviceStatus::Missing,
            _ if refused => DeviceStatus::Refused,
            _ => DeviceStatus::Failed,
        };
        let call = self.wanted.call;
        if call.is_none() && self.wanted.preview == MicPreview::Hear {
            self.shared.hear_self.set_failed(true);
        }
        let lane = self.lane(direction);
        lane.left = None;
        if !std::mem::replace(&mut lane.reported, true) {
            self.shared.report(call, kind_of(direction), status);
        }
    }

    /// Takes note that `direction` now plays on `device`, and tells the
    /// engine when that is not the user's doing: the device before went
    /// away or was given up and this one was not chosen, or the chosen one
    /// is not there or does not open (said once).
    /// A lane that had failed is reported working instead, later.
    fn opened_on(&mut self, direction: Direction, device: &DeviceId) {
        let usable = |lane: &Lane, listed: &[DeviceInfo], d: &DeviceId| {
            listed.iter().any(|l| l.id == *d) && !lane.refused.contains(d)
        };
        let (selected, listed, lane) = match direction {
            Direction::Input => (&self.wanted.selection.input, &self.inputs, &mut self.input),
            Direction::Output => (
                &self.wanted.selection.output,
                &self.outputs,
                &mut self.output,
            ),
        };
        let gone = lane.left.take().is_some_and(|d| {
            d != *device && selected.as_ref() != Some(device) && !usable(lane, listed, &d)
        });
        let passed_over = selected
            .clone()
            .filter(|s| s != device && !usable(lane, listed, s));
        let news = passed_over.is_some() && passed_over != lane.passed_over;
        lane.passed_over = passed_over;
        if (gone || news) && !lane.reported {
            self.shared
                .report(self.wanted.call, kind_of(direction), DeviceStatus::Switched);
        }
    }

    /// Opens `direction` on the device it should be on, then on the next
    /// usable one while opening fails; each device that fails is refused.
    /// Stops at the device already playing for the lane. With nothing
    /// playing, refusals lapse after [`REFUSE_EXPIRY`].
    /// Capture closes the old stream first (two would both send); playout
    /// opens the new one first, so a device that fails to open leaves sound
    /// playing. Waits out a reopen delay; reports once when nothing opens.
    fn open(&mut self, direction: Direction, now: Instant) {
        let lane = self.lane(direction);
        if lane.retry_at.is_some_and(|at| now < at) {
            return;
        }
        lane.retry_at = None;
        // Nothing plays for this lane: refusals lapse after a while, so a
        // device that was only briefly unavailable is used again.
        if lane.open.is_none() && lane.expire_at.is_some_and(|at| now >= at) {
            lane.expire_at = None;
            lane.refused.clear();
            if lane.warn.ready(now) {
                tracing::info!(target: "owncord_voice", ?direction, "trying audio devices again");
            }
        }
        if direction == Direction::Input {
            lane.open = None;
        }
        let mut refused = false;
        while let Some((device, fell_back)) = self.target(direction) {
            // Already playing there: keep that stream.
            if self
                .lane(direction)
                .open
                .as_ref()
                .is_some_and(|o| o.device == device)
            {
                self.opened_on(direction, &device);
                return;
            }
            if fell_back && self.lane(direction).warn.ready(now) {
                tracing::info!(target: "owncord_voice", ?direction, "chosen audio device unavailable; using the default");
            }
            let health = Arc::new(StreamHealth::default());
            match self.open_on(direction, &device, health.clone(), now) {
                Ok(open) => {
                    if direction == Direction::Input {
                        self.shared.mic_opens.fetch_add(1, Ordering::Relaxed);
                    }
                    let lane = self.lane(direction);
                    lane.open = Some(open);
                    lane.expire_at = None;
                    self.opened_on(direction, &device);
                    return;
                }
                Err(e) => {
                    refused |= health.refused();
                    let lane = self.lane(direction);
                    if lane.warn.ready(now) {
                        tracing::warn!(target: "owncord_voice", ?direction, error = %e, "audio device did not open");
                    }
                    lane.refused.push(device);
                }
            }
        }
        let lane = self.lane(direction);
        if lane.open.is_none() {
            if lane.expire_at.is_none() {
                lane.expire_at = Some(now + REFUSE_EXPIRY);
            }
            self.report_failed(direction, refused);
        }
    }

    fn open_on(
        &mut self,
        direction: Direction,
        device: &DeviceId,
        health: Arc<StreamHealth>,
        now: Instant,
    ) -> Result<Open, BackendError> {
        let (sender, stream) = match direction {
            Direction::Input => {
                let capture = self.shared.capture.clone();
                let mut sender = None;
                let stream = self.backend.open_input(
                    device,
                    &mut |rate| {
                        // Asked once the host knows the stream's rate; the
                        // sender thread ends if the stream then fails to open.
                        let (s, mut front) = Sender::start(&capture, rate).map_err(BackendError)?;
                        sender = Some(s);
                        let callback: InputCallback = Box::new(move |data, channels| {
                            front.on_input(data, channels);
                        });
                        Ok(callback)
                    },
                    health.clone(),
                )?;
                (sender, stream)
            }
            Direction::Output => {
                let mixer = self.shared.mixer.clone();
                let stream = self.backend.open_output(
                    device,
                    Box::new(move |out, channels| mixer.render(out, channels)),
                    health.clone(),
                )?;
                (None, stream)
            }
        };
        Ok(Open {
            device: device.clone(),
            health,
            since: now,
            glitches: 0,
            sender,
            stream: Some(stream),
        })
    }
}
