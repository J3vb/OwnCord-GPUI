#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use livekit::webrtc::prelude::{VideoBuffer, VideoFrame};
use tokio::sync::mpsc;

use super::fake::{COLOURS, FakeCameras};
use super::system::infos;
use super::*;

fn size(width: u32, height: u32) -> PictureSize {
    PictureSize { width, height }
}

fn request(quality: CameraQuality) -> CaptureRequest {
    CaptureRequest {
        device: Some(DeviceId("cam-1".into())),
        quality,
        away: false,
    }
}

/// Reports the size and first bytes of every picture.
struct Sink(mpsc::UnboundedSender<(PictureSize, [u8; 3])>);

impl PictureSink for Sink {
    fn picture(&self, frame: &VideoFrame<I420Buffer>) {
        let (y, u, v) = frame.buffer.data();
        let of = size(frame.buffer.width(), frame.buffer.height());
        let _ = self.0.send((of, [y[0], u[0], v[0]]));
    }
}

async fn reaches(capture: &mut Capture, want: impl Fn(CaptureState) -> bool) -> CaptureState {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let state = capture.state();
            if want(state) {
                return state;
            }
            capture.changed().await;
        }
    })
    .await
    .expect("the state in time")
}

async fn join(thread: Option<JoinHandle<()>>) {
    let thread = thread.expect("a thread");
    tokio::task::spawn_blocking(move || thread.join().unwrap())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_capture_opens_the_chosen_camera_and_sends_its_pictures() {
    let cameras = FakeCameras::default();
    let mut capture = Capture::start(Arc::new(cameras.clone()), request(CameraQuality::Low), None);
    let (tx, mut rx) = mpsc::unbounded_channel();
    capture.send_to(Some(Arc::new(Sink(tx))));
    let state = reaches(&mut capture, |s| s != CaptureState::Opening).await;
    assert_eq!(state, CaptureState::Running(size(640, 360)));
    let (of, colour) = rx.recv().await.unwrap();
    assert_eq!(of, size(640, 360));
    assert!(COLOURS.contains(&colour));
    let asked = CameraRequest {
        device: Some("cam-1".into()),
        width: 640,
        height: 360,
        fps: 15,
    };
    assert_eq!(cameras.opened(), [asked]);
    join(capture.end()).await;
    assert_eq!(cameras.open_now(), 0);
}

/// Another quality opens the same device again: only after the first capture
/// let go of it, or the camera would be busy.
#[tokio::test]
async fn a_new_capture_waits_until_the_old_one_let_go() {
    struct OneAtATime(FakeCameras);
    impl Cameras for OneAtATime {
        fn list(&self) -> Vec<DeviceInfo> {
            Vec::new()
        }
        fn open(&self, request: &CameraRequest) -> Result<Box<dyn CameraReader>, CameraError> {
            if self.0.open_now() > 0 {
                return Err(CameraError::Busy);
            }
            self.0.open(request)
        }
    }
    let cameras = FakeCameras::default();
    let one: Arc<dyn Cameras> = Arc::new(OneAtATime(cameras.clone()));
    let mut first = Capture::start(one.clone(), request(CameraQuality::Low), None);
    reaches(&mut first, |s| s != CaptureState::Opening).await;
    let mut second = Capture::start(one, request(CameraQuality::Medium), first.end());
    let state = reaches(&mut second, |s| s != CaptureState::Opening).await;
    assert_eq!(state, CaptureState::Running(size(1280, 720)));
    join(second.end()).await;
}

#[tokio::test]
async fn a_camera_that_cannot_be_used_or_goes_away_says_why() {
    let cameras = FakeCameras::default();
    cameras.refuse(Some(CameraError::Busy));
    let start = || {
        Capture::start(
            Arc::new(cameras.clone()),
            request(CameraQuality::Medium),
            None,
        )
    };
    let ended = |s| matches!(s, CaptureState::Ended(_));
    let mut capture = start();
    let state = reaches(&mut capture, ended).await;
    assert_eq!(state, CaptureState::Ended(CameraProblem::Busy));
    cameras.refuse(None);
    let mut capture = start();
    reaches(&mut capture, |s| matches!(s, CaptureState::Running(_))).await;
    cameras.end(Some(CameraError::Gone));
    let state = reaches(&mut capture, ended).await;
    assert_eq!(state, CaptureState::Ended(CameraProblem::Stopped));
}

/// No camera opens before the user's answer, and it opens by itself after it.
#[tokio::test]
async fn a_capture_waits_while_the_user_is_asked() {
    let cameras = FakeCameras::default();
    cameras.ask(true);
    let start = || Capture::start(Arc::new(cameras.clone()), request(CameraQuality::Low), None);
    let mut answered = start();
    reaches(&mut answered, |s| s == CaptureState::Asking).await;
    let mut stopped = start();
    reaches(&mut stopped, |s| s == CaptureState::Asking).await;
    join(stopped.end()).await;
    assert_eq!(cameras.opened(), []);
    cameras.ask(false);
    reaches(&mut answered, |s| matches!(s, CaptureState::Running(_))).await;
    join(answered.end()).await;
    assert_eq!(cameras.opened().len(), 1);
}

#[test]
fn no_answer_counts_as_a_no() {
    let cameras = FakeCameras::default();
    cameras.ask(true);
    let (told, state) = watch::channel(CaptureState::Opening);
    let job = Job {
        cameras: Arc::new(cameras.clone()),
        request: request(CameraQuality::Low),
        outlets: Arc::default(),
        stop: Arc::default(),
        told,
    };
    let answer = job.allowed(Duration::from_millis(1));
    assert_eq!(answer, Err(CaptureState::Ended(CameraProblem::Denied)));
    assert_eq!(*state.borrow(), CaptureState::Asking);
    cameras.ask(false);
    assert_eq!(job.allowed(Duration::ZERO), Ok(true));
}

#[test]
fn a_faster_camera_is_thinned_out_evenly() {
    let start = Instant::now();
    let taken = |camera_fps: u32, fps: u32| {
        let mut pace = Pace::new(fps);
        (0..camera_fps * 2)
            .filter(|i| pace.takes(start + Duration::from_secs(1) * *i / camera_fps))
            .count()
    };
    assert_eq!(taken(30, 30), 60);
    assert_eq!(taken(60, 30), 60);
    assert_eq!(taken(30, 15), 30);
    assert_eq!(taken(24, 30), 48);
    // After a pause, no burst to catch up.
    let mut pace = Pace::new(10);
    let at = |ms| start + Duration::from_millis(ms);
    assert!(pace.takes(at(0)));
    assert!(pace.takes(at(1000)));
    assert!(!pace.takes(at(1010)));
    assert!(pace.takes(at(1100)));
}

#[test]
fn a_picture_keeps_its_shape_in_even_numbers() {
    let box720 = size(1280, 720);
    for (sent, want) in [
        (size(1280, 720), size(1280, 720)),
        (size(1920, 1080), size(1280, 720)),
        (size(640, 480), size(640, 480)),
        (size(1600, 1200), size(960, 720)),
        (size(641, 481), size(640, 480)),
        (size(4000, 3), size(1280, 2)),
        (size(720, 1280), size(720, 1280)),
        (size(1080, 1920), size(720, 1280)),
        (size(1200, 1600), size(720, 960)),
    ] {
        assert_eq!(fitted(sent, box720), want, "{sent:?}");
    }
}

#[test]
fn both_kinds_of_colour_planes_come_out_alike() {
    // 5 by 3 with padded rows; the last row of each plane has no padding.
    let y: Vec<u8> = (0..6 * 2 + 5).collect();
    let uv = [1, 2, 3, 4, 5, 6, 0, 0, 7, 8, 9, 10, 11, 12];
    let (u, v) = ([1, 3, 5, 0, 7, 9, 11], [2, 4, 6, 0, 8, 10, 12]);
    let frame = |chroma| CameraFrame {
        width: 5,
        height: 3,
        y: &y,
        y_stride: 6,
        chroma,
        full_range: false,
    };
    let planar = Chroma::Planar {
        u: &u,
        u_stride: 4,
        v: &v,
        v_stride: 4,
    };
    let pairs = Chroma::Interleaved {
        uv: &uv,
        uv_stride: 8,
    };
    // Read before the shape is made even, which scales.
    for chroma in [planar, pairs] {
        let mut out = I420Buffer::new(5, 3);
        let (y_to, u_to, v_to) = out.strides();
        copy(&frame(chroma), &mut out);
        let (to_y, to_u, to_v) = out.data();
        assert_eq!(to_y[y_to as usize * 2..][..5], [12, 13, 14, 15, 16]);
        assert_eq!(to_u[u_to as usize..][..3], [7, 9, 11]);
        assert_eq!(to_v[v_to as usize..][..3], [8, 10, 12]);
    }
}

#[test]
fn the_list_tells_cameras_apart_and_leaves_infrared_sensors_out() {
    let device = |id: &str, name: &str, infrared| owncord_platform::camera::CameraDevice {
        id: id.into(),
        name: name.into(),
        infrared,
        facing: None,
    };
    let listed = |found| -> Vec<(String, String, bool)> {
        let list: Vec<DeviceInfo> = infos(found);
        list.iter()
            .map(|d| (d.id.0.to_string(), d.name.to_string(), d.is_default))
            .collect()
    };
    let is = |id: &str, name: &str, first| (id.to_owned(), name.to_owned(), first);
    let laptop = "Integrated_Webcam_FHD: Integrat";
    assert_eq!(
        listed(vec![
            device("a", laptop, false),
            device("b", "C920", false),
            device("c", "C920", false),
            device("d", laptop, true),
        ]),
        [
            is("a", laptop, true),
            is("b", "C920 (1)", false),
            is("c", "C920 (2)", false),
        ]
    );
    // Better than no camera at all.
    assert_eq!(
        listed(vec![device("d", laptop, true)]),
        [is("d", laptop, true)]
    );
}

#[test]
fn a_phone_s_cameras_say_which_way_they_look() {
    use owncord_platform::camera::{CameraDevice, Facing as Side};
    use owncord_voice_api::Facing;
    let sides = [Some(Side::Front), Some(Side::Back), None];
    let found = sides.map(|facing| CameraDevice {
        id: "id".into(),
        name: "Camera".into(),
        infrared: false,
        facing,
    });
    let said: Vec<_> = infos(found.into()).iter().map(|d| d.facing).collect();
    assert_eq!(said, [Some(Facing::Front), Some(Facing::Back), None]);
}

/// Black and white of a JPEG camera are those of video for the others, and
/// grey stays without a colour.
#[test]
fn a_picture_in_full_range_is_made_to_the_range_of_video() {
    let taken = |y: u8, uv: [u8; 2], full_range| {
        let frame = CameraFrame {
            width: 2,
            height: 2,
            y: &[y; 4],
            y_stride: 2,
            chroma: Chroma::Interleaved {
                uv: &uv,
                uv_stride: 2,
            },
            full_range,
        };
        let picture = i420(&frame, size(1280, 720)).unwrap();
        let (y, u, v) = picture.data();
        (y[0], [u[0], v[0]])
    };
    assert_eq!(taken(0, [128, 128], true), (16, [128, 128]));
    assert_eq!(taken(255, [0, 255], true), (235, [16, 240]));
    assert_eq!(taken(128, [128, 128], true), (126, [128, 128]));
    assert_eq!(taken(235, [16, 240], false), (235, [16, 240]));
}
