//! The camera, share and music buttons while they are off: a press opens no
//! preview and no picker.

use owncord_client::types::{DeltaGroup, DeltaKind, Rev, ShareRights};

use super::*;

impl Call {
    fn status(&mut self, change: impl FnOnce(CallStatus) -> CallStatus) {
        self.vcx.update(|_, cx| {
            let status = change(self.models.read(cx).voice.read(cx).status().clone());
            self.models.update(cx, |m, cx| {
                m.set_call_status(status, std::time::Instant::now(), cx);
            });
        });
        self.vcx.run_until_parked();
    }

    fn rights(&mut self, rights: ShareRights) {
        self.status(|mut status| {
            if let CallStatus::Held { media, .. } = &mut status {
                media.rights = rights;
            }
            status
        });
    }

    /// Lounge takes `max` cameras and shared screens.
    fn video_limit(&mut self, max: u32) {
        let mut channels = fixtures::channels().to_vec();
        for c in &mut channels {
            if c.id == ChannelId::new(fixtures::LOUNGE).unwrap() {
                Arc::make_mut(c).voice.max_video = max;
            }
        }
        let channels = channels.into();
        let kinds = vec![DeltaKind::ChannelTreeChanged { channels }];
        let group = DeltaGroup::new(session(), Rev(60), kinds);
        self.vcx.update(|_, cx| {
            self.models.update(cx, |m, cx| m.apply_group(group, cx));
        });
        self.vcx.run_until_parked();
    }

    /// Which of the three open something.
    fn opens(&mut self) -> [bool; 3] {
        [
            ("call-camera", "camera-preview", "camera-cancel"),
            ("call-screen", "share-picker", "share-cancel"),
            ("call-music", "music-picker", "music-cancel"),
        ]
        .map(|(button, opens, cancel)| {
            self.click(button);
            let open = self.shown(opens);
            if open {
                self.click(cancel);
                assert!(!self.shown(opens));
            }
            open
        })
    }
}

#[gpui::test]
fn a_button_that_is_off_opens_nothing(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::Off, size(px(1200.), px(800.)));
    assert_eq!(c.opens(), [true; 3]);

    let none = ShareRights {
        camera: false,
        screen: false,
        sound: false,
    };
    c.rights(none);
    assert_eq!(c.opens(), [false; 3]);
    // "Share again" under a notice has no words of its own for that.
    c.vcx.update(|w, cx| {
        w.activate_window();
        w.dispatch_action(Box::new(feat_voice_ui::ShareAgain), cx);
    });
    c.vcx.run_until_parked();
    assert!(!c.shown("share-picker"));
    let said = c.vcx.update(|_, cx| owncord_ui::toast::shown(cx).pop());
    let why = "You don't have permission to share your screen here.";
    assert_eq!(said.unwrap().message, why);
    let camera = true;
    c.rights(ShareRights { camera, ..none });
    assert_eq!(c.opens(), [true, false, false]);
    c.rights(ShareRights::default());

    // Two cameras and a screen are on in Lounge; music is no video.
    c.video_limit(3);
    assert_eq!(c.opens(), [false, false, true]);
    c.video_limit(4);
    assert_eq!(c.opens(), [true; 3]);

    c.status(|_| CallStatus::Joining {
        session: session(),
        channel: ChannelId::new(fixtures::LOUNGE).unwrap(),
        moved: false,
        resumes: Default::default(),
    });
    assert_eq!(c.opens(), [false; 3]);
    assert_eq!(c.asked(), []);
}

/// What is on goes off, also when the right to it went or the channel is
/// full.
#[gpui::test]
fn what_is_on_can_always_go_off(cx: &mut TestAppContext) {
    let mut c = Call::open(cx, CameraState::On, size(px(1200.), px(800.)));
    c.video_limit(1);
    c.rights(ShareRights {
        camera: false,
        screen: false,
        sound: false,
    });
    c.click("call-camera");
    assert_eq!(c.asked(), [Asked::Camera(false)]);
}
