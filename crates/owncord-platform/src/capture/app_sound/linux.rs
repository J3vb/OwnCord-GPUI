//! The sound of other apps through PulseAudio, which PipeWire speaks too.
//! What an output plays has this app's own call in it and cannot be cleaned
//! afterwards, so each stream of the others is recorded apart and added up
//! here. After J3vb/OwnCord
//! `Client/src-tauri/src/native_voice/share_audio.rs` (AGPL-3.0).

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use pulseaudio::protocol::{
    AuthReply, ClientInfoList, Command, CommandReply, CreateRecordStreamReply, MAX_VERSION,
    SetClientNameReply, SinkInputInfoList,
};

use super::{App, Event, Sink, SoundProblem, Stop, Target};

mod mix;
mod select;
mod server;
#[cfg(test)]
mod tests;

use mix::Mix;
use select::{Listing, Sandbox, parent_of};
use server::{CONTROL, Fail, Packet, SOUND, Wire};

const TICK: Duration = Duration::from_millis(10);
/// Further behind than this, the clock starts again instead of giving many
/// blocks at once.
const MOST_BEHIND: Duration = Duration::from_millis(100);
/// For the answer to anything but the greeting.
const REPLY_WAIT: Duration = Duration::from_secs(2);

/// How often things are looked at again, and how long a greeting may take.
#[derive(Clone, Copy)]
struct Timing {
    /// The answer to the greeting of a new connection.
    hello: Duration,
    /// The streams: an app that starts playing is heard within this.
    list: Duration,
    /// A sound server that went away.
    connect: Duration,
}

const TIMING: Timing = Timing {
    hello: Duration::from_millis(500),
    list: Duration::from_secs(1),
    connect: Duration::from_secs(2),
};

pub(super) fn available() -> bool {
    ask(|_, _| Ok(())).is_ok()
}

pub(super) fn apps() -> Result<Vec<App>, SoundProblem> {
    ask(|link, out| Ok(link.listing(out)?.apps(std::process::id(), parent_of)))
}

/// Asks the server something on a connection of its own.
fn ask<T>(
    question: impl FnOnce(&mut Link, &mut Out<'_>) -> Result<T, Fail>,
) -> Result<T, SoundProblem> {
    let (stop, mut ignored): (_, Sink) = (Stop::default(), Box::new(|_| {}));
    let mut out = Out::new(&stop, &mut ignored);
    let answer = server::connect()
        .map_err(Fail::from)
        .and_then(|socket| Link::open(socket, &mut out, TIMING.hello))
        .and_then(|mut link| question(&mut link, &mut out));
    answer.map_err(|error| {
        tracing::info!(target: "owncord_platform", %error, "sound server not asked");
        match error {
            Fail::Io(_) => SoundProblem::Unsupported,
            Fail::Refused(_) | Fail::Unread(..) => SoundProblem::Failed,
        }
    })
}

pub(super) fn run(target: &Target, stop: &Stop, sink: &mut Sink) -> Result<(), SoundProblem> {
    run_with(TIMING, server::connect, target, stop, sink)
}

fn run_with(
    timing: Timing,
    mut connect: impl FnMut() -> io::Result<UnixStream>,
    target: &Target,
    stop: &Stop,
    sink: &mut Sink,
) -> Result<(), SoundProblem> {
    let mut out = Out::new(stop, sink);
    let mut started = false;
    while !stop.stopped() {
        let end = connect()
            .map_err(Fail::from)
            .and_then(|socket| Link::open(socket, &mut out, timing.hello))
            .and_then(|mut link| link.serve(&mut out, timing, target, &mut started));
        out.mix = Mix::default();
        if stop.stopped() {
            break;
        }
        match end {
            Ok(End::Stopped) => break,
            Ok(End::NoApp) => return Err(SoundProblem::Gone),
            Err(error) => {
                tracing::info!(target: "owncord_platform", %error, "sound server lost");
                if !started {
                    return Err(SoundProblem::Unsupported);
                }
            }
        }
        // It may start again: silence until then.
        out.idle(timing.connect);
    }
    Ok(())
}

/// What stays when the connection does not: the clock and what it gives.
struct Out<'a> {
    stop: &'a Stop,
    sink: &'a mut Sink,
    mix: Mix,
    next: Instant,
    /// Blocks are given from the first listing on.
    running: bool,
}

impl<'a> Out<'a> {
    fn new(stop: &'a Stop, sink: &'a mut Sink) -> Self {
        Self {
            stop,
            sink,
            mix: Mix::default(),
            next: Instant::now() + TICK,
            running: false,
        }
    }

    /// Gives every block that is due.
    fn give(&mut self) {
        let now = Instant::now();
        while now >= self.next {
            self.next += TICK;
            if now > self.next + MOST_BEHIND {
                self.next = now + TICK;
            }
            if self.running {
                let block = self.mix.next();
                (self.sink)(Event::Sound(&block));
            }
        }
    }

    fn idle(&mut self, most: Duration) {
        let end = Instant::now() + most;
        while !self.stop.stopped() && Instant::now() < end {
            self.give();
            let until = self.next.min(end);
            self.stop
                .wait(until.saturating_duration_since(Instant::now()));
        }
    }
}

enum End {
    Stopped,
    /// The app to record is not there.
    NoApp,
}

/// A stream that is recorded.
struct Recorded {
    channel: u32,
    /// Bytes of a sample whose rest is in the next packet.
    rest: Vec<u8>,
}

/// One connection and what it records.
struct Link {
    wire: Wire,
    /// By the number of the stream.
    recorded: BTreeMap<u32, Recorded>,
    /// Streams the server refused to record, to say it once.
    refused: BTreeSet<u32>,
}

impl Link {
    fn open(socket: UnixStream, out: &mut Out<'_>, hello: Duration) -> Result<Self, Fail> {
        let mut link = Self {
            wire: Wire::new(socket)?,
            recorded: BTreeMap::new(),
            refused: BTreeSet::new(),
        };
        let until = Instant::now() + hello;
        let reply: AuthReply = link.ask_until(out, &server::hello(), until)?;
        link.wire.version = reply.version.min(MAX_VERSION);
        let _: SetClientNameReply = link.ask_until(out, &server::name(), until)?;
        Ok(link)
    }

    /// Waits for one packet, at most until the next block is due. Sound is
    /// queued here; anything else is given back.
    fn step(&mut self, out: &mut Out<'_>) -> io::Result<Option<Packet>> {
        out.give();
        let packet = self.wire.next(out.next)?;
        out.give();
        match packet {
            Some(packet) if packet.channel != CONTROL => {
                self.sound(out, &packet);
                Ok(None)
            }
            other => Ok(other),
        }
    }

    fn sound(&mut self, out: &mut Out<'_>, packet: &Packet) {
        let recorded = self.recorded.iter_mut();
        let Some((stream, recorded)) = recorded
            .into_iter()
            .find(|(_, r)| r.channel == packet.channel)
        else {
            return;
        };
        recorded.rest.extend_from_slice(packet.payload());
        let (samples, rest) = recorded.rest.as_chunks::<4>();
        out.mix.push(
            *stream,
            samples
                .iter()
                .map(|&[a, b, c, d]| [i16::from_le_bytes([a, b]), i16::from_le_bytes([c, d])]),
        );
        recorded.rest = rest.to_vec();
    }

    /// Something the server says of its own accord.
    fn told(&mut self, out: &mut Out<'_>, command: &Command) {
        if let Command::RecordStreamKilled(channel) = command {
            // The next listing records it again when it is still there.
            self.recorded.retain(|stream, recorded| {
                let stays = recorded.channel != *channel;
                if !stays {
                    out.mix.remove(*stream);
                }
                stays
            });
        }
    }

    fn ask<T: CommandReply>(&mut self, out: &mut Out<'_>, command: &Command) -> Result<T, Fail> {
        self.ask_until(out, command, Instant::now() + REPLY_WAIT)
    }

    fn ask_until<T: CommandReply>(
        &mut self,
        out: &mut Out<'_>,
        command: &Command,
        until: Instant,
    ) -> Result<T, Fail> {
        let number = self.wire.send(command)?;
        loop {
            if out.stop.stopped() {
                return Err(io::Error::from(io::ErrorKind::Interrupted).into());
            }
            if Instant::now() >= until {
                return Err(io::Error::from(io::ErrorKind::TimedOut).into());
            }
            let Some(packet) = self.step(out)? else {
                continue;
            };
            match packet.command(self.wire.version) {
                Some((n, Command::Reply)) if n == number => {
                    return packet.reply(self.wire.version);
                }
                Some((n, Command::Error(error))) if n == number => {
                    return Err(Fail::Refused(error.to_string()));
                }
                Some((_, other)) => self.told(out, &other),
                None => {}
            }
        }
    }

    fn listing(&mut self, out: &mut Out<'_>) -> Result<Listing, Fail> {
        let streams: SinkInputInfoList = self.ask(out, &Command::GetSinkInputInfoList)?;
        let clients: ClientInfoList = self.ask(out, &Command::GetClientInfoList)?;
        Ok(Listing { streams, clients })
    }

    /// Records exactly the `wanted` streams.
    fn follow(&mut self, out: &mut Out<'_>, wanted: &BTreeSet<u32>) -> Result<(), Fail> {
        let gone: Vec<_> = self
            .recorded
            .iter()
            .filter(|(stream, _)| !wanted.contains(stream))
            .map(|(stream, recorded)| (*stream, recorded.channel))
            .collect();
        for (stream, channel) in gone {
            self.wire.send(&Command::DeleteRecordStream(channel))?;
            self.recorded.remove(&stream);
            out.mix.remove(stream);
        }
        self.refused.retain(|stream| wanted.contains(stream));
        for &stream in wanted {
            if self.recorded.contains_key(&stream) {
                continue;
            }
            match self.ask::<CreateRecordStreamReply>(out, &server::record(stream)) {
                Ok(reply)
                    if reply.sample_spec == SOUND
                        && !server::is_microphone(reply.sink_name.as_deref()) =>
                {
                    out.mix.add(stream);
                    let recorded = Recorded {
                        channel: reply.channel,
                        rest: Vec::new(),
                    };
                    self.recorded.insert(stream, recorded);
                }
                Ok(reply) => {
                    self.wire
                        .send(&Command::DeleteRecordStream(reply.channel))?;
                    self.refuse(stream, "another format or source");
                }
                // The app went in between, or it may not be recorded.
                Err(Fail::Refused(why)) => self.refuse(stream, &why),
                // The server may have made it all the same.
                Err(Fail::Unread(error, made)) => {
                    if let Some(channel) = made {
                        self.wire.send(&Command::DeleteRecordStream(channel))?;
                    }
                    self.refuse(stream, &error.to_string());
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn refuse(&mut self, stream: u32, why: &str) {
        if self.refused.insert(stream) {
            tracing::info!(target: "owncord_platform", stream, why, "stream not recorded");
        }
    }

    fn serve(
        &mut self,
        out: &mut Out<'_>,
        timing: Timing,
        target: &Target,
        started: &mut bool,
    ) -> Result<End, Fail> {
        let me = std::process::id();
        let sandbox = match target {
            Target::Window { process, .. } => Sandbox::of(*process),
            Target::Everything | Target::App(_) => None,
        };
        let mut look = Instant::now();
        while !out.stop.stopped() {
            if Instant::now() >= look {
                match self.listing(out) {
                    Ok(listing) => {
                        if !*started {
                            if let Target::App(id) = target
                                && !listing.apps(me, parent_of).iter().any(|a| a.id == *id)
                            {
                                return Ok(End::NoApp);
                            }
                            *started = true;
                            (out.sink)(Event::Started);
                            out.running = true;
                        }
                        let wanted = listing.wanted(target, sandbox.as_ref(), me, parent_of);
                        self.follow(out, &wanted)?;
                    }
                    // The next one may do.
                    Err(Fail::Refused(why)) if *started => {
                        tracing::debug!(target: "owncord_platform", why, "streams not listed");
                    }
                    Err(error) => return Err(error),
                }
                look = Instant::now() + timing.list;
            }
            if let Some(packet) = self.step(out)?
                && let Some((_, command)) = packet.command(self.wire.version)
            {
                self.told(out, &command);
            }
        }
        Ok(End::Stopped)
    }
}
