//! Playing a clip too long to hold decoded (D-494): the file stays in
//! memory as it came, and a thread decodes it a little ahead of the output
//! callback. The two meet in lock-free rings: samples, and [`Mark`]s for
//! where a jump starts and where the clip ends. The thread lives as long as
//! the callback does; a jump reads the file from its start again without
//! decoding, which needs no index and lands on the exact frame.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rtrb::{Consumer, Producer, RingBuffer};

use super::decode::{ClipError, Pcm, Reader, SharedBytes};
use super::play::{Jump, OUT_RATE, Playhead, mix};

/// The most channels a clip may have.
const MAX_CHANNELS: usize = 8;

/// The highest rate a clip may have; it says how much is decoded ahead, and
/// how much at a time to play it faster.
const MAX_RATE: u32 = 384_000;

/// The longest a clip may play, in seconds: a week. Its packets say how long
/// they last, whatever they hold.
const MAX_SECS: u64 = 7 * 24 * 60 * 60;

/// How far ahead the thread decodes, in seconds.
const AHEAD_SECS: usize = 2;

/// How long the thread sleeps when there is nothing to do.
const NAP: Duration = Duration::from_millis(20);

/// Marks on their way to the callback.
const MARKS: usize = 16;

/// A clip that is decoded while it plays.
#[derive(Debug)]
pub struct LongClip {
    file: SharedBytes,
    extension: Option<String>,
    rate: u32,
    channels: u16,
    frames: u64,
}

impl LongClip {
    /// Reads through `file` to learn its shape and length.
    pub(super) fn open(
        file: SharedBytes,
        extension: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<Self, ClipError> {
        let mut reader = Reader::open(file.clone(), extension)?;
        let mut pcm = Pcm::default();
        let mut frames = 0;
        while let Some(packet) = reader.packet()? {
            if cancel.load(Ordering::Relaxed) {
                return Err(ClipError::Cancelled);
            }
            // The first packets that give sound say what shape it has.
            if pcm.channels == 0 {
                reader.decode(&packet, &mut pcm)?;
            }
            frames = packet.end();
        }
        if pcm.channels == 0 {
            return Err(ClipError::Corrupt);
        }
        Ok(Self {
            file,
            extension: extension.map(str::to_owned),
            rate: pcm.rate,
            channels: pcm.channels,
            frames,
        })
    }

    /// Frames per second.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Channels per frame.
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Frames in the clip, as its packets say.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Whether this client plays that many channels at that rate for so long,
    /// decoded beforehand or not.
    pub(super) fn playable(&self) -> bool {
        usize::from(self.channels) <= MAX_CHANNELS
            && self.rate <= MAX_RATE
            && self.frames <= u64::from(self.rate) * MAX_SECS
    }
}

/// Where in the stream of samples something happens, counted in samples
/// since the output opened.
enum Mark {
    /// The samples from `at` on are the clip from `frame`, by `jump` if one
    /// was asked for.
    Start {
        at: u64,
        frame: u64,
        jump: Option<Jump>,
    },
    /// The clip ends at `at`.
    End { at: u64 },
}

/// Sound that is decoded while it plays.
pub(crate) trait Source: Send + Sync {
    /// Frames per second, up to [`MAX_RATE`].
    fn rate(&self) -> u32;
    /// Channels per frame, up to [`MAX_CHANNELS`].
    fn channels(&self) -> u16;
    /// Frames in all.
    fn frames(&self) -> u64;
    /// The sound from one of its frames on; `None` when it cannot be read.
    fn from(&self, frame: u64) -> Option<Box<dyn Stream>>;
}

/// The sound of a [`Source`] from a frame on.
pub(crate) trait Stream {
    /// Decodes some more into the empty `pcm`; `false` at the end.
    fn read(&mut self, pcm: &mut Pcm) -> Result<bool, ClipError>;
}

impl Source for LongClip {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn frames(&self) -> u64 {
        self.frames
    }

    fn from(&self, frame: u64) -> Option<Box<dyn Stream>> {
        self.from(frame).map(|from| Box::new(from) as _)
    }
}

/// The output callback for `clip`, as [`super::fill`]. Starts the thread
/// that decodes; dropping the callback ends it.
pub(crate) fn fill(clip: Arc<dyn Source>, head: Arc<Playhead>) -> super::Fill {
    let channels = usize::from(clip.channels());
    let ahead = clip.rate() as usize * channels * AHEAD_SECS;
    let (samples, heard) = RingBuffer::new(ahead.max(channels));
    let (marks, seen) = RingBuffer::new(MARKS);
    let mut player = Player {
        samples: heard,
        marks: seen,
        channels,
        step: f64::from(clip.rate()) / f64::from(OUT_RATE),
        ..Player::new(clip.frames(), Arc::clone(&head))
    };
    let feeder = Feeder {
        clip,
        head,
        samples,
        marks,
        written: 0,
    };
    // Without a thread the rings are abandoned, which reads as the end.
    if let Err(error) = std::thread::Builder::new()
        .name("oc-clip-decode".into())
        .spawn(move || drop(catch_unwind(AssertUnwindSafe(move || feeder.run()))))
    {
        tracing::warn!(target: "owncord_client", %error, "no thread to decode a clip");
    }
    Box::new(move |out, channels| player.fill(out, channels))
}

/// The decoding side.
struct Feeder {
    clip: Arc<dyn Source>,
    head: Arc<Playhead>,
    samples: Producer<i16>,
    marks: Producer<Mark>,
    written: u64,
}

impl Feeder {
    fn run(mut self) {
        let channels = usize::from(self.clip.channels());
        let mut seen = self.head.jump();
        let mut goal = Some((seen.map_or_else(|| self.head.place(), Jump::frame), seen));
        let mut reader = None;
        // The shape the ring and the callback have.
        let mut pcm = Pcm {
            rate: self.clip.rate(),
            channels: self.clip.channels(),
            ..Pcm::default()
        };
        let mut sent = 0;
        while !self.samples.is_abandoned() {
            if let Some(jump) = self.head.jump().filter(|j| Some(*j) != seen) {
                seen = Some(jump);
                goal = Some((jump.frame(), seen));
            }
            if let Some((frame, jump)) = goal {
                let start = Mark::Start {
                    at: self.written,
                    frame,
                    jump,
                };
                if self.marks.push(start).is_err() {
                    std::thread::park_timeout(NAP);
                    continue;
                }
                goal = None;
                pcm.samples.clear();
                sent = 0;
                reader = self.clip.from(frame);
                if reader.is_none() {
                    self.end();
                }
                continue;
            }
            // Less than a whole frame is never sent.
            if pcm.samples.len().saturating_sub(sent) >= channels {
                let some = self.send(pcm.samples.get(sent..).unwrap_or_default());
                sent += some;
                if some == 0 {
                    std::thread::park_timeout(NAP);
                }
                continue;
            }
            let Some(from) = &mut reader else {
                std::thread::park_timeout(NAP);
                continue;
            };
            pcm.samples.clear();
            sent = 0;
            // What cannot be read any further ends there.
            if !matches!(from.read(&mut pcm), Ok(true)) {
                reader = None;
                self.end();
            }
        }
    }

    /// Hands over the whole frames of `from` that fit; returns how many
    /// samples that was.
    fn send(&mut self, from: &[i16]) -> usize {
        let channels = usize::from(self.clip.channels());
        let room = self.samples.slots().min(from.len());
        let whole = room - room % channels;
        let Ok(chunk) = self.samples.write_chunk_uninit(whole) else {
            return 0;
        };
        let sent = chunk.fill_from_iter(from.iter().copied());
        self.written += sent as u64;
        sent
    }

    fn end(&mut self) {
        let mut end = Mark::End { at: self.written };
        while let Err(rtrb::PushError::Full(back)) = self.marks.push(end) {
            if self.marks.is_abandoned() {
                return;
            }
            end = back;
            std::thread::park_timeout(NAP);
        }
    }
}

/// The clip from one of its frames on.
struct From {
    reader: Reader,
    frame: u64,
}

impl LongClip {
    fn from(&self, frame: u64) -> Option<From> {
        let reader = Reader::open(self.file.clone(), self.extension.as_deref()).ok()?;
        Some(From { reader, frame })
    }

    /// Decodes the whole clip, giving `take` whole frames at a time until it
    /// says stop. `None` when it stopped or the file cannot be read.
    pub(super) fn read_all(&self, mut take: impl FnMut(&[i16]) -> bool) -> Option<()> {
        let work = AssertUnwindSafe(|| {
            let mut from = self.from(0)?;
            let mut pcm = Pcm {
                rate: self.rate,
                channels: self.channels,
                ..Pcm::default()
            };
            while matches!(from.read(&mut pcm), Ok(true)) {
                if !take(&pcm.samples) {
                    return None;
                }
                pcm.samples.clear();
            }
            Some(())
        });
        catch_unwind(work).ok().flatten()
    }
}

impl Stream for From {
    /// Decodes the next packet into the empty `pcm`; `false` at the end.
    fn read(&mut self, pcm: &mut Pcm) -> Result<bool, ClipError> {
        // A decoder needs the packets just before the first one it is
        // heard on (Opus asks for 80 ms, MP3 for a few frames).
        let warm = u64::from(pcm.rate.max(OUT_RATE)) / 5;
        loop {
            let Some(packet) = self.reader.packet()? else {
                return Ok(false);
            };
            if packet.end().saturating_add(warm) <= self.frame {
                continue;
            }
            self.reader.decode(&packet, pcm)?;
            let early = self.frame.saturating_sub(packet.start);
            let early = usize::try_from(early).unwrap_or(usize::MAX);
            let early = early.saturating_mul(usize::from(pcm.channels));
            pcm.samples.drain(..early.min(pcm.samples.len()));
            return Ok(true);
        }
    }
}

/// The callback's side: no locks, no allocation.
struct Player {
    head: Arc<Playhead>,
    samples: Consumer<i16>,
    marks: Consumer<Mark>,
    channels: usize,
    step: f64,
    frames: u64,
    /// Samples taken from the ring.
    read: u64,
    /// Where the clip ends, once the thread got there.
    end: Option<u64>,
    /// The two frames the output is between, and how far it is.
    pair: [[i16; MAX_CHANNELS]; 2],
    have: usize,
    part: f64,
    /// The place of the first of them in the clip.
    at: u64,
    /// The clip's last frame is in `pair`.
    last: bool,
}

/// What the ring gave.
enum Next {
    Frame([i16; MAX_CHANNELS]),
    /// Nothing yet.
    Dry,
    End,
}

impl Player {
    fn new(frames: u64, head: Arc<Playhead>) -> Self {
        Self {
            at: head.place(),
            head,
            samples: RingBuffer::new(0).1,
            marks: RingBuffer::new(0).1,
            channels: 1,
            step: 1.,
            frames,
            read: 0,
            end: None,
            pair: [[0; MAX_CHANNELS]; 2],
            have: 0,
            part: 0.,
            last: false,
        }
    }

    fn follow_marks(&mut self) {
        while let Ok(mark) = self.marks.pop() {
            match mark {
                Mark::End { at } => self.end = Some(at),
                Mark::Start { at, frame, jump } => {
                    // The thread wrote all of these before it marked.
                    let old = at.saturating_sub(self.read);
                    let old = usize::try_from(old).unwrap_or(usize::MAX);
                    if let Ok(chunk) = self.samples.read_chunk(old) {
                        chunk.commit_all();
                    }
                    // The last callback may have read on past the mark: the
                    // frames of the new part that it holds are still to be
                    // heard.
                    let over = self.read.saturating_sub(at) / self.channels as u64;
                    let held = over.min(self.have as u64);
                    self.read = self.read.max(at);
                    self.end = None;
                    if held < self.have as u64 {
                        self.have = held as usize;
                        self.part = 0.;
                    }
                    self.last = false;
                    self.at = frame.saturating_add(over - held);
                    self.head.landed(self.at, jump);
                }
            }
        }
    }

    fn next(&mut self) -> Next {
        if self.samples.slots() < self.channels {
            let over = self.end == Some(self.read) || self.samples.is_abandoned();
            return if over { Next::End } else { Next::Dry };
        }
        let mut frame = [0; MAX_CHANNELS];
        for s in frame.iter_mut().take(self.channels) {
            *s = self.samples.pop().unwrap_or_default();
        }
        self.read += self.channels as u64;
        Next::Frame(frame)
    }

    /// Brings `pair` to where the output is; what is in the way if not.
    fn move_on(&mut self) -> Result<(), Next> {
        while self.have < 2 || self.part >= 1. {
            let next = match self.next() {
                Next::Frame(frame) => frame,
                Next::End if self.have > 0 && !self.last => {
                    self.last = true;
                    self.pair[1]
                }
                stop => return Err(stop),
            };
            // The newest frame is always the second one.
            self.pair = [self.pair[1], next];
            if self.have < 2 {
                self.have += 1;
            } else {
                self.part -= 1.;
                self.at += 1;
            }
        }
        Ok(())
    }

    fn fill(&mut self, out: &mut [f32], channels: usize) {
        // Looked at before the marks: all of its marks are there by then.
        let alone = self.samples.is_abandoned();
        self.follow_marks();
        // What the ring holds is from before a jump that is still to come.
        let waits = self.head.jump().is_some();
        if waits && alone {
            // Nothing will make it: the thread is gone. The next output has
            // a new one, which starts at the jump.
            self.head.pause();
        }
        if channels == 0 || waits || !self.head.is_playing() {
            out.fill(0.);
            return;
        }
        let gain = self.head.gain();
        let mut frames = out.chunks_mut(channels);
        for frame in frames.by_ref() {
            match self.move_on() {
                Ok(()) => {}
                Err(stop) => {
                    frame.fill(0.);
                    if matches!(stop, Next::End) {
                        self.at = self.frames;
                        self.head.ended();
                    }
                    break;
                }
            }
            let [a, b] = &self.pair;
            for (c, o) in frame.iter_mut().enumerate() {
                *o = mix(a, b, self.channels, channels, c, self.part as f32) * gain;
            }
            self.part += self.step;
        }
        frames.for_each(|f| f.fill(0.));
        if self.head.is_playing() {
            self.head.reached(self.at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Rings = (Player, Producer<i16>, Producer<Mark>);

    fn player(head: &Arc<Playhead>) -> Rings {
        let (samples, heard) = RingBuffer::new(100);
        let (marks, seen) = RingBuffer::new(MARKS);
        let player = Player {
            samples: heard,
            marks: seen,
            ..Player::new(1_000, Arc::clone(head))
        };
        (player, samples, marks)
    }

    fn start(at: u64, head: &Playhead) -> Mark {
        let jump = head.jump();
        let frame = jump.map_or(0, Jump::frame);
        Mark::Start { at, frame, jump }
    }

    #[test]
    fn a_jump_without_a_thread_pauses_and_is_kept() {
        let head = Arc::new(Playhead::over(1_000, OUT_RATE));
        let (mut player, samples, marks) = player(&head);
        drop((samples, marks));
        head.seek_to(0.5);
        head.play();
        player.fill(&mut [1.; 4], 1);
        assert!(!head.is_playing());
        assert_eq!(head.place(), 500);
    }

    #[test]
    fn an_older_jump_to_the_same_place_does_not_stand_in_for_the_last() {
        let head = Arc::new(Playhead::over(1_000, OUT_RATE));
        let (mut player, _samples, mut marks) = player(&head);
        for to in [0.5, 0.2] {
            head.seek_to(to);
            assert!(marks.push(start(0, &head)).is_ok());
        }
        head.seek_to(0.5);
        head.play();
        player.fill(&mut [0.; 4], 1);
        assert_eq!(head.jump().map(Jump::frame), Some(500), "still to come");
        assert!(marks.push(start(0, &head)).is_ok());
        player.fill(&mut [0.; 4], 1);
        assert_eq!((head.jump(), head.place()), (None, 500));
    }

    /// The callback read the first samples before it saw the mark they start
    /// at: the one it holds but did not play yet is still heard.
    #[test]
    fn a_mark_seen_late_leaves_no_sample_out() {
        let head = Arc::new(Playhead::over(1_000, OUT_RATE));
        let (mut player, mut samples, mut marks) = player(&head);
        for s in 1..20 {
            assert!(samples.push(s).is_ok());
        }
        head.play();
        let mut heard = [0.; 6];
        let (first, rest) = heard.split_at_mut(1);
        player.fill(first, 1);
        assert!(marks.push(start(0, &head)).is_ok());
        player.fill(rest, 1);
        assert_eq!(heard.map(|s| (s * 32_768.) as i16), [1, 2, 3, 4, 5, 6]);
    }

    /// The ring is all but empty when a jump comes: the callback reads the
    /// new samples before it sees their mark.
    #[test]
    fn samples_read_before_their_mark_count() {
        let head = Arc::new(Playhead::over(1_000, OUT_RATE));
        let (mut player, mut samples, mut marks) = player(&head);
        for s in 0..20 {
            assert!(samples.push(s).is_ok());
        }
        head.play();
        player.fill(&mut [0.; 8], 1);
        let read = player.read;
        assert!(read > 4);
        head.seek_to(0.5);
        assert!(marks.push(start(4, &head)).is_ok());
        player.follow_marks();
        // The last two are held: one was heard, the other comes next.
        assert_eq!((player.read, head.place()), (read, 500 + read - 4 - 2));
        let mut next = [0.; 1];
        player.fill(&mut next, 1);
        assert_eq!((next[0] * 32_768.) as u64, read - 1);
    }
}
