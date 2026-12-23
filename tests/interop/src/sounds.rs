//! The synthetic app that plays: a capture of it gives a tone on the left and
//! another on the right. It sits in the engine's `AppSounds` seam, so the
//! track the sound is published on and everything after it is the real stack.

use std::time::Duration;

use owncord_voice::app_sound::{AppSounds, SoundProblem, Tell, Told};
use owncord_voice_api::{SoundApp, SoundTarget};
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;

use crate::tone::StereoTone;

/// What the app plays on the left.
pub const LEFT_HZ: f64 = 990.0;
/// What it plays on the right.
pub const RIGHT_HZ: f64 = 1320.0;

/// Captures that give the two tones, whatever the target.
#[derive(Debug)]
pub struct ToneApp(pub Handle);

/// A running capture; ends when it is dropped.
struct Playing(JoinHandle<()>);

impl Drop for Playing {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl AppSounds for ToneApp {
    fn apps(&self) -> Result<Vec<SoundApp>, SoundProblem> {
        Ok(Vec::new())
    }

    fn start(
        &self,
        _target: &SoundTarget,
        mut tell: Tell,
    ) -> Result<Box<dyn Send + Sync>, SoundProblem> {
        let play = async move {
            tell(Told::Started);
            let mut tones = StereoTone::new(LEFT_HZ, RIGHT_HZ);
            let mut tick = tokio::time::interval(Duration::from_millis(10));
            tick.set_missed_tick_behavior(MissedTickBehavior::Burst);
            loop {
                tick.tick().await;
                tell(Told::Sound(&tones.next_block()));
            }
        };
        Ok(Box::new(Playing(self.0.spawn(play))))
    }
}
