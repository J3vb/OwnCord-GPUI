//! The synthetic screen that is shared: all one colour, then all another,
//! each for half a second. It sits in the engine's `Screens` seam and gives
//! pictures as a card that does not scale does, so the colours, the size and
//! everything after them are the real stack's. It can also stand for a
//! graphics card that makes video, with clips of the same colours.

mod ready;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use owncord_voice::screen::{
    Event, Output, Picture, Pixels, Request, RunningScreen, ScreenProblem, Screens, Shape, Size,
    Tell,
};
use owncord_voice_api::{PictureSize, ScreenSource, ShareableScreen};
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;

/// The size of the screen.
const SCREEN: Size = Size {
    width: 1600,
    height: 900,
};

/// Its colours, blue, green and red: ones that a viewer with other video
/// colours than ours shows visibly wrong.
const COLOURS: [[u8; 4]; 2] = [[60, 170, 40, 0], [30, 140, 230, 0]];

/// Screens that show the colours, whichever is asked for.
#[derive(Debug)]
pub struct ColourScreen {
    /// Where the pictures are made.
    pub runs_on: Handle,
    /// There is a graphics card that makes H.264.
    pub makes_video: bool,
    /// What the last capture was asked for.
    pub gives: Arc<Mutex<Option<Output>>>,
}

/// What the capture is asked for while it runs.
struct Asked {
    shape: Mutex<Shape>,
    key: Mutex<bool>,
}

/// A running capture; ends when it is dropped.
struct Showing {
    task: JoinHandle<()>,
    asked: Arc<Asked>,
}

impl Drop for Showing {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl RunningScreen for Showing {
    fn set_shape(&self, shape: Shape) {
        *self
            .asked
            .shape
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = shape;
    }

    fn set_cursor(&self, _: bool) {}

    fn silent_for(&self) -> Duration {
        Duration::ZERO
    }

    fn keyframe(&self) {
        *self
            .asked
            .key
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
    }
}

/// The screen made to fit; its sides are 16:9, as every box here.
fn fitted(shape: &Shape) -> Size {
    let height = SCREEN.height.min(shape.max.height);
    Size {
        width: height * 16 / 9,
        height,
    }
}

impl Screens for ColourScreen {
    fn makes_video(&self) -> bool {
        self.makes_video
    }

    fn list(&self) -> Result<Vec<ShareableScreen>, ScreenProblem> {
        Ok(vec![ShareableScreen {
            source: ScreenSource::Screen { monitor: 1 },
            title: Arc::from(""),
            number: 1,
            size: PictureSize {
                width: SCREEN.width,
                height: SCREEN.height,
            },
            refresh: None,
        }])
    }

    fn start(
        &self,
        request: Request,
        mut tell: Tell,
    ) -> Result<Box<dyn RunningScreen>, ScreenProblem> {
        *self.gives.lock().unwrap_or_else(PoisonError::into_inner) = Some(request.output);
        let asked = Arc::new(Asked {
            shape: Mutex::new(request.shape),
            key: Mutex::default(),
        });
        let now = asked.clone();
        let mut encoder = (request.output == Output::Video).then(ready::Encoder::default);
        let show = async move {
            let pixels = (SCREEN.width * SCREEN.height) as usize;
            let screens = COLOURS.map(|colour| colour.repeat(pixels));
            let begun = Instant::now();
            let mut tick = tokio::time::interval(Duration::from_millis(66));
            tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                let half_seconds = begun.elapsed().as_millis() / 500;
                let colour = usize::from(half_seconds % 2 == 1);
                if let Some(encoder) = &mut encoder {
                    tell(Event::Encoded(encoder.picture(colour, &now)));
                    continue;
                }
                let bgra = &screens[colour];
                let size = fitted(&now.shape.lock().unwrap_or_else(PoisonError::into_inner));
                tell(Event::Picture(Picture {
                    pixels: Pixels::Bgra {
                        bgra,
                        stride: SCREEN.width as usize * 4,
                        size: SCREEN,
                    },
                    size,
                    at: Instant::now(),
                    repeat: false,
                }));
            }
        };
        let task = self.runs_on.spawn(show);
        Ok(Box::new(Showing { task, asked }))
    }
}
