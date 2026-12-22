//! The app's own sounds as data, and their synthesis (D-231). No audio files
//! and no device here: the app plays them through [`SoundOut`].
//!
//! Ported from J3vb/OwnCord (AGPL-3.0): `Client/src/lib/media/soundTables.ts`
//! (the notes, value for value) and
//! `Client/src-tauri/src/native_voice/app_sound.rs` (`render`). "Modern"
//! builds each musical note from a voice, a few sine partials with a short
//! attack and release; "Classic" keeps the plain tones OwnCord played
//! before. A sound without a classic version plays its modern one in both.

use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::Duration;

use crate::settings::registry;

/// The rate of the samples [`Playback::render`] makes.
pub const SAMPLE_RATE: u32 = 48_000;

/// Every app sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppSound {
    /// A new message.
    Message,
    /// A message that mentions the user.
    Mention,
    /// The user, or someone in their call, joined it.
    Join,
    /// The user, or someone in their call, left it.
    Leave,
    /// A moderator moved the user to another channel.
    Moved,
    /// The user muted.
    Mute,
    /// The user unmuted.
    Unmute,
    /// The user deafened.
    Deafen,
    /// The user undeafened.
    Undeafen,
    /// The call's connection dropped.
    ConnectionLost,
    /// Somebody calls the user. Repeats every [`SoundStyle::ring_every`].
    Ring,
    /// The user's own call rings at the others. Repeats every
    /// [`SoundStyle::ringback_every`].
    Ringback,
    /// The user's own call ended without an answer.
    CallEnded,
    /// The push-to-talk key opened the microphone.
    TalkOn,
    /// The microphone closed again after it.
    TalkOff,
}

/// Which set of sounds plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SoundStyle {
    /// The musical ones.
    #[default]
    Modern,
    /// The plain tones.
    Classic,
}

impl SoundStyle {
    /// The style a `notifications.sound_style` value names.
    #[must_use]
    pub fn from_setting(value: &str) -> Self {
        if value == "classic" {
            Self::Classic
        } else {
            Self::Modern
        }
    }

    /// How often [`AppSound::Ring`] sounds while a call rings.
    #[must_use]
    pub const fn ring_every(self) -> Duration {
        match self {
            Self::Modern => Duration::from_millis(2_800),
            Self::Classic => Duration::from_secs(2),
        }
    }

    /// How often [`AppSound::Ringback`] sounds while the user's call rings.
    #[must_use]
    pub const fn ringback_every(self) -> Duration {
        Duration::from_secs(3)
    }
}

/// The sounds that share one switch in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SoundSwitch {
    /// [`AppSound::Message`].
    Message,
    /// [`AppSound::Mention`].
    Mention,
    /// [`AppSound::Ring`].
    Ring,
    /// [`AppSound::Ringback`] and [`AppSound::CallEnded`].
    Ringback,
    /// Joins, leaves and moves.
    JoinLeave,
    /// Mute and deafen, both ways.
    MuteDeafen,
    /// Push-to-talk, both ways.
    Talk,
    /// The call dropping, and coming back.
    Connection,
}

impl SoundSwitch {
    /// Every switch, in the order Settings shows them.
    pub const ALL: [Self; 8] = [
        Self::Message,
        Self::Mention,
        Self::Ring,
        Self::Ringback,
        Self::JoinLeave,
        Self::MuteDeafen,
        Self::Talk,
        Self::Connection,
    ];

    /// Its setting.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Message => registry::SOUND_MESSAGE,
            Self::Mention => registry::SOUND_MENTION,
            Self::Ring => registry::SOUND_RING,
            Self::Ringback => registry::SOUND_RINGBACK,
            Self::JoinLeave => registry::SOUND_JOIN_LEAVE,
            Self::MuteDeafen => registry::SOUND_MUTE_DEAFEN,
            Self::Talk => registry::SOUND_TALK,
            Self::Connection => registry::SOUND_CONNECTION,
        }
    }

    /// What its play button plays, in order.
    #[must_use]
    pub const fn preview(self) -> &'static [AppSound] {
        use AppSound::{
            CallEnded, ConnectionLost, Deafen, Join, Leave, Mention, Message, Moved, Mute, Ring,
            Ringback, TalkOff, TalkOn, Undeafen, Unmute,
        };
        match self {
            Self::Message => &[Message],
            Self::Mention => &[Mention],
            Self::Ring => &[Ring],
            Self::Ringback => &[Ringback, CallEnded],
            Self::JoinLeave => &[Join, Leave, Moved],
            Self::MuteDeafen => &[Mute, Unmute, Deafen, Undeafen],
            Self::Talk => &[TalkOn, TalkOff],
            // Coming back sounds as a join.
            Self::Connection => &[ConnectionLost, Join],
        }
    }
}

/// One sound to play.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playback {
    /// The sound.
    pub sound: AppSound,
    /// In this style.
    pub style: SoundStyle,
    /// How loud, 0 to 1; 1 is the sounds' own level.
    pub volume: f32,
}

/// Plays app sounds on an output device.
pub trait SoundOut: Send + Sync {
    /// Plays `playback` once on the output device `device` (the
    /// `voice.output_device` setting; empty or gone: the default). Returns
    /// at once, with an id for [`Self::stop`]; making the samples
    /// ([`Playback::render`]) takes milliseconds, so it is not done here.
    fn play(&self, playback: Playback, device: &str) -> u64;

    /// Cuts sound `id`; one that ended is left alone.
    fn stop(&self, id: u64);
}

/// One note: a sine that fades exponentially from `gain` to `end_gain`.
#[derive(Debug, Clone, PartialEq)]
struct Note {
    /// Seconds from the start of the sound.
    at: f32,
    /// Seconds until the fade ends.
    duration: f32,
    gain: f32,
    end_gain: f32,
    /// Seconds the gain takes to rise from 0.
    attack: f32,
    /// Seconds the gain takes to fall from `end_gain` to 0 after `duration`.
    release: f32,
    hz: f32,
    /// A second frequency, and how it is reached.
    then: Option<Then>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Then {
    /// Steps to `hz` after `at` seconds.
    Step { at: f32, hz: f32 },
    /// Slides to `hz` over the first `at` seconds.
    Glide { at: f32, hz: f32 },
}

/// An instrument.
struct Voice {
    attack: f32,
    release: f32,
    /// The end gain as a share of the start gain.
    tail: f32,
    /// `(frequency ratio, level, share of the note's length)`.
    partials: &'static [(f32, f32, f32)],
}

const GLASS: Voice = Voice {
    attack: 0.002,
    release: 0.01,
    tail: 0.001,
    partials: &[
        (1., 1., 1.),
        (2., 0.42, 0.7),
        (3., 0.2, 0.5),
        (4., 0.09, 0.35),
    ],
};
const MALLET: Voice = Voice {
    attack: 0.003,
    release: 0.008,
    tail: 0.001,
    partials: &[
        (1., 1., 1.),
        (2., 0.3, 0.6),
        (3., 0.08, 0.4),
        (4., 0.16, 0.32),
    ],
};
const SOFT: Voice = Voice {
    attack: 0.018,
    release: 0.05,
    tail: 0.75,
    partials: &[(1., 1., 1.), (2., 0.14, 1.)],
};
const TICK: Voice = Voice {
    attack: 0.001,
    release: 0.004,
    tail: 0.01,
    partials: &[(1., 1., 1.), (2., 0.25, 0.7)],
};

const C4: f32 = 261.63;
const E4: f32 = 329.63;
const G4: f32 = 392.;
const A4: f32 = 440.;
const C5: f32 = 523.25;
const E5: f32 = 659.25;
const G5: f32 = 783.99;
const C6: f32 = 1_046.5;
const D6: f32 = 1_174.66;
const E6: f32 = 1_318.51;

/// A phrase of `(hz, at, duration)` played by `voice` at gain `g`.
fn phrase(voice: &Voice, g: f32, pitches: &[(f32, f32, f32)]) -> Vec<Note> {
    pitches
        .iter()
        .flat_map(|&(hz, at, duration)| {
            voice.partials.iter().map(move |&(ratio, level, len)| Note {
                at,
                duration: duration * len,
                gain: g * level,
                end_gain: g * level * voice.tail,
                attack: voice.attack,
                release: voice.release,
                hz: hz * ratio,
                then: None,
            })
        })
        .collect()
}

/// A pitch that glides up in 70 ms and pops.
fn bubble(duration: f32, gain: f32, from: f32, to: f32) -> Note {
    Note {
        at: 0.,
        duration,
        gain,
        end_gain: gain * 0.001,
        attack: 0.004,
        release: 0.008,
        hz: from,
        then: Some(Then::Glide { at: 0.07, hz: to }),
    }
}

fn modern(sound: AppSound) -> Vec<Note> {
    match sound {
        AppSound::Message => vec![
            bubble(0.16, 0.42, 420., 860.),
            bubble(0.1, 0.42 * 0.22, 840., 1_720.),
        ],
        AppSound::Mention => phrase(&GLASS, 0.236, &[(G5, 0., 0.3), (D6, 0.11, 0.6)]),
        AppSound::Join => phrase(&MALLET, 0.205, &[(C5, 0., 0.24), (G5, 0.1, 0.36)]),
        AppSound::Leave => phrase(&MALLET, 0.203, &[(G5, 0., 0.24), (C5, 0.1, 0.36)]),
        AppSound::Moved => phrase(&MALLET, 0.232, &[(E5, 0., 0.2), (E5, 0.11, 0.3)]),
        AppSound::Mute => phrase(&MALLET, 0.21, &[(E5, 0., 0.16), (C5, 0.075, 0.24)]),
        AppSound::Unmute => phrase(&MALLET, 0.206, &[(C5, 0., 0.16), (E5, 0.075, 0.24)]),
        AppSound::Deafen => phrase(&MALLET, 0.326, &[(E4, 0., 0.2), (C4, 0.085, 0.3)]),
        AppSound::Undeafen => phrase(&MALLET, 0.317, &[(C4, 0., 0.2), (E4, 0.085, 0.3)]),
        AppSound::ConnectionLost => phrase(
            &MALLET,
            0.317,
            &[(E5, 0., 0.3), (C5, 0.16, 0.3), (A4, 0.32, 0.5)],
        ),
        AppSound::Ring => phrase(
            &MALLET,
            0.247,
            &[
                (G5, 0., 0.3),
                (C6, 0.14, 0.3),
                (E6, 0.28, 0.34),
                (C6, 0.42, 0.3),
                (G5, 0.56, 0.3),
                (C6, 0.7, 0.3),
                (E6, 0.84, 0.75),
            ],
        ),
        AppSound::Ringback => phrase(&SOFT, 0.086, &[(A4, 0., 0.36), (A4, 0.5, 0.36)]),
        AppSound::CallEnded => phrase(
            &SOFT,
            0.156,
            &[(G4, 0., 0.11), (G4, 0.22, 0.11), (G4, 0.44, 0.11)],
        ),
        AppSound::TalkOn => phrase(&TICK, 0.168, &[(1_250., 0., 0.035)]),
        AppSound::TalkOff => phrase(&TICK, 0.182, &[(940., 0., 0.035)]),
    }
}

/// A plain sine note.
fn plain(at: f32, duration: f32, gain: f32, hz: f32) -> Note {
    Note {
        at,
        duration,
        gain,
        end_gain: 0.01,
        attack: 0.,
        release: 0.,
        hz,
        then: None,
    }
}

/// `None` for a sound that has no classic version.
fn classic(sound: AppSound) -> Option<Vec<Note>> {
    let tones: &[(f32, f32)] = match sound {
        AppSound::Message | AppSound::Mention => {
            return Some(vec![Note {
                then: Some(Then::Step { at: 0.1, hz: 600. }),
                ..plain(0., 0.2, 0.3, 800.)
            }]);
        }
        AppSound::Join => &[(523., 0.), (784., 0.09)],
        AppSound::Leave => &[(784., 0.), (523., 0.09)],
        AppSound::Moved => &[(659., 0.), (659., 0.09)],
        AppSound::Mute => &[(392., 0.)],
        AppSound::Unmute => &[(587., 0.)],
        AppSound::Deafen => &[(330., 0.)],
        AppSound::Undeafen => &[(494., 0.)],
        AppSound::Ring => {
            return Some(vec![
                plain(0., 0.16, 0.25, 660.),
                plain(0.18, 0.16, 0.25, 880.),
            ]);
        }
        AppSound::Ringback => return Some(vec![plain(0., 0.5, 0.12, 440.)]),
        AppSound::ConnectionLost | AppSound::CallEnded | AppSound::TalkOn | AppSound::TalkOff => {
            return None;
        }
    };
    Some(
        tones
            .iter()
            .map(|&(hz, at)| plain(at, 0.12, 0.2, hz))
            .collect(),
    )
}

fn notes(style: SoundStyle, sound: AppSound) -> Vec<Note> {
    match style {
        SoundStyle::Classic => classic(sound).unwrap_or_else(|| modern(sound)),
        SoundStyle::Modern => modern(sound),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the notes above are all shorter than two seconds"
)]
fn samples_of(seconds: f32) -> usize {
    (seconds.max(0.) * SAMPLE_RATE as f32).round() as usize
}

fn end_of(notes: &[Note]) -> f32 {
    notes
        .iter()
        .map(|n| n.at + n.duration + n.release)
        .fold(0., f32::max)
}

/// The gain `t` seconds into the note: a linear rise over `attack`, an
/// exponential fade to `end_gain`, a linear fall over `release`.
fn envelope(note: &Note, t: f32) -> f32 {
    if t < note.attack {
        return note.gain * t / note.attack;
    }
    if t <= note.duration || note.release <= 0. {
        let fade = (t - note.attack) / (note.duration - note.attack);
        return note.gain * (note.end_gain / note.gain).powf(fade);
    }
    (note.end_gain * (1. - (t - note.duration) / note.release)).max(0.)
}

fn frequency(note: &Note, t: f32) -> f64 {
    let hz = match note.then {
        Some(Then::Step { at, hz }) if t >= at => hz,
        Some(Then::Glide { at, hz }) => note.hz * (hz / note.hz).powf((t / at).min(1.)),
        _ => note.hz,
    };
    f64::from(hz)
}

impl Playback {
    /// How long it sounds.
    #[must_use]
    pub fn length(&self) -> Duration {
        Duration::from_secs_f32(end_of(&notes(self.style, self.sound)))
    }

    /// The sound as mono samples at [`SAMPLE_RATE`]. Each note keeps its
    /// phase, so a step or a glide does not click; the notes are summed and
    /// clamped.
    #[must_use]
    pub fn render(&self) -> Arc<[f32]> {
        let volume = if self.volume.is_finite() {
            self.volume.clamp(0., 1.)
        } else {
            1.
        };
        let notes = notes(self.style, self.sound);
        let mut out = vec![0_f32; samples_of(end_of(&notes)) + 1];
        for note in &notes {
            let mut phase = 0_f64;
            for (i, o) in out
                .iter_mut()
                .skip(samples_of(note.at))
                .take(samples_of(note.duration + note.release))
                .enumerate()
            {
                let t = i as f32 / SAMPLE_RATE as f32;
                #[expect(clippy::cast_possible_truncation, reason = "a sine is within -1..=1")]
                let sine = phase.sin() as f32;
                *o += sine * envelope(note, t) * volume;
                phase = (phase + TAU * frequency(note, t) / f64::from(SAMPLE_RATE)) % TAU;
            }
        }
        for s in &mut out {
            *s = s.clamp(-1., 1.);
        }
        out.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [AppSound; 15] = [
        AppSound::Message,
        AppSound::Mention,
        AppSound::Join,
        AppSound::Leave,
        AppSound::Moved,
        AppSound::Mute,
        AppSound::Unmute,
        AppSound::Deafen,
        AppSound::Undeafen,
        AppSound::ConnectionLost,
        AppSound::Ring,
        AppSound::Ringback,
        AppSound::CallEnded,
        AppSound::TalkOn,
        AppSound::TalkOff,
    ];

    fn render(style: SoundStyle, sound: AppSound, volume: f32) -> Arc<[f32]> {
        Playback {
            sound,
            style,
            volume,
        }
        .render()
    }

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0., |m, s| m.max(s.abs()))
    }

    #[test]
    fn every_sound_is_short_heard_and_ends_quietly() {
        for sound in ALL {
            for style in [SoundStyle::Modern, SoundStyle::Classic] {
                let s = render(style, sound, 1.);
                let name = format!("{style:?} {sound:?}");
                assert!(s.iter().all(|x| x.is_finite()), "{name}");
                assert!((0.05..0.9).contains(&peak(&s)), "{name}: {}", peak(&s));
                let length = Playback {
                    sound,
                    style,
                    volume: 1.,
                }
                .length();
                assert!(length < Duration::from_secs(2), "{name}");
                assert_eq!(samples_of(length.as_secs_f32()) + 1, s.len(), "{name}");
                let tail = &s[s.len() - 24..];
                assert!(peak(tail) < 0.02, "{name} ends with a click");
            }
        }
    }

    #[test]
    fn the_volume_scales_the_samples() {
        let full = render(SoundStyle::Modern, AppSound::Join, 1.);
        let half = render(SoundStyle::Modern, AppSound::Join, 0.5);
        assert!((peak(&full) - 2. * peak(&half)).abs() < 1e-4);
        assert!(peak(&render(SoundStyle::Modern, AppSound::Join, 0.)) == 0.);
        // A broken value plays at the normal level, never louder.
        assert_eq!(
            peak(&render(SoundStyle::Modern, AppSound::Join, f32::NAN)),
            peak(&full)
        );
        assert_eq!(
            peak(&render(SoundStyle::Modern, AppSound::Join, 9.)),
            peak(&full)
        );
    }

    /// The pitch by counting upward zero crossings over `at..at + len` s.
    fn pitch(samples: &[f32], at: f32, len: f32) -> f32 {
        let part = &samples[samples_of(at)..samples_of(at + len)];
        let ups = part.windows(2).filter(|w| w[0] <= 0. && w[1] > 0.).count();
        ups as f32 / len
    }

    #[test]
    fn a_step_and_a_glide_reach_their_second_pitch() {
        let old = render(SoundStyle::Classic, AppSound::Message, 1.);
        assert!((pitch(&old, 0., 0.1) - 800.).abs() < 15.);
        assert!((pitch(&old, 0.1, 0.1) - 600.).abs() < 15.);
        let glide = Note {
            end_gain: 0.4,
            ..bubble(0.2, 0.4, 420., 860.)
        };
        assert!((frequency(&glide, 0.) - 420.).abs() < 0.1);
        assert!((frequency(&glide, 0.035) - 601.).abs() < 1.);
        assert!((frequency(&glide, 0.07) - 860.).abs() < 0.1);
        assert!((frequency(&glide, 0.2) - 860.).abs() < 0.1);
    }

    #[test]
    fn a_sound_without_a_classic_version_is_the_same_in_both_styles() {
        for sound in ALL {
            let same = notes(SoundStyle::Classic, sound) == notes(SoundStyle::Modern, sound);
            let modern_only = matches!(
                sound,
                AppSound::ConnectionLost
                    | AppSound::CallEnded
                    | AppSound::TalkOn
                    | AppSound::TalkOff
            );
            assert_eq!(same, modern_only, "{sound:?}");
        }
        assert_eq!(SoundStyle::from_setting("classic"), SoundStyle::Classic);
        assert_eq!(SoundStyle::from_setting("?"), SoundStyle::Modern);
    }
}
