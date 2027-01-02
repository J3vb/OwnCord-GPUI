//! Which camera: the list above the arrow on a camera button, and the other
//! side of a phone.
//! The rule for the other side is that of
//! `Client/src/features/voice/cameraFlip.ts` of J3vb/OwnCord (AGPL-3.0).

use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Window, div,
};
use owncord_client::types::{DeviceInfo, DeviceKind, Facing};
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, MenuItem, MenuSide, Text, Theme, UserText};

use super::CameraPreview;
use crate::follow::camera_on;

impl CameraPreview {
    /// Reads the list of cameras again.
    pub fn reload_cameras(&mut self, cx: &mut Context<Self>) {
        let read = self.actions.cameras(cx);
        cx.spawn(async move |this, cx| {
            let cameras = read.await;
            this.update(cx, |p, cx| {
                p.cameras = cameras;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The menu with every camera, the one in use ticked.
    pub fn camera_items(&self) -> Vec<MenuItem> {
        let store = self.actions.store();
        let now = self.actions.store().device(DeviceKind::Camera).0;
        let entry = |label: Option<&str>, id: &str| {
            let (store, on) = (store.clone(), *id == *now);
            let (id, name) = (id.to_owned(), label.unwrap_or_default().to_owned());
            let pick = move |_: &mut Window, _: &mut App| {
                // An id the OS gave is short and plain, so it is taken.
                store.pick_device(DeviceKind::Camera, &id, &name).ok();
            };
            match label {
                Some(name) => MenuItem::user(UserText::new(name.to_owned()), pick),
                None => MenuItem::new(Text::new(Key::CallCameraDefault), pick),
            }
            .picked(on)
        };
        if self.cameras.is_empty() {
            return vec![MenuItem::new(Text::new(Key::CallCameraNone), |_, _| {}).disabled(true)];
        }
        std::iter::once(entry(None, ""))
            .chain(self.cameras.iter().enumerate().map(|(at, d)| {
                let name = named(d, at);
                entry(Some(&name), &d.id.0)
            }))
            .collect()
    }

    /// The camera on the other side of a phone: the first one that faces the
    /// other way than the one in use. The default one, and one the list does
    /// not have, count as the front one, which is what a phone opens.
    fn other_side(&self) -> Option<&DeviceInfo> {
        let now = self.actions.store().device(DeviceKind::Camera).0;
        let now = self.cameras.iter().find(|c| *c.id.0 == *now);
        let to = match now.and_then(|c| c.facing) {
            Some(Facing::Back) => Facing::Front,
            _ => Facing::Back,
        };
        self.cameras.iter().find(|c| c.facing == Some(to))
    }

    /// Whether the camera is on and can go to the other side of the phone.
    pub(crate) fn can_flip(&self, cx: &App) -> bool {
        let has = |side| self.cameras.iter().any(|c| c.facing == Some(side));
        camera_on(&self.models, cx) && has(Facing::Front) && has(Facing::Back)
    }

    /// Goes from the front camera to the back one, or back.
    pub(crate) fn flip(&self) {
        if let Some(camera) = self.other_side() {
            // An id the OS gave is short and plain, so it is taken.
            (self.actions.store())
                .pick_device(DeviceKind::Camera, &camera.id.0, &camera.name)
                .ok();
        }
    }

    pub(super) fn camera_name(&self) -> SharedString {
        let now = self.actions.store().device(DeviceKind::Camera).0;
        match self.cameras.iter().enumerate().find(|c| *c.1.id.0 == *now) {
            Some((at, d)) => UserText::new(named(d, at)).0,
            None => Text::new(Key::CallCameraDefault).resolve(),
        }
    }
}

/// What the camera `at` this place in the list is called.
fn named(camera: &DeviceInfo, at: usize) -> String {
    if camera.name.trim().is_empty() {
        let number = Text::new(Key::CallCameraNumber).arg("n", (at + 1).to_string());
        return number.resolve().to_string();
    }
    camera.name.to_string()
}

/// The narrow button beside a camera button of `height`: lists the cameras
/// above it.
pub fn camera_arrow(
    preview: &Entity<CameraPreview>,
    (width, height): (f32, f32),
    cx: &App,
) -> AnyElement {
    let (items, reload) = (preview.downgrade(), preview.downgrade());
    div()
        .debug_selector(|| "camera-arrow".into())
        .child(
            Button::icon(
                "camera-arrow",
                IconName::ChevronUp,
                Text::new(Key::CallCameraPick),
            )
            .boxed(height, Theme::of(cx).colors.bg_input, cx)
            .slim(width)
            .with_menu_at(
                MenuSide::Above,
                move |cx| {
                    items
                        .read_with(cx, |p, _| p.camera_items())
                        .unwrap_or_default()
                },
                move |open, _, cx| {
                    // The next opening shows what is there now.
                    if open {
                        reload.update(cx, |p, cx| p.reload_cameras(cx)).ok();
                    }
                },
            ),
        )
        .into_any_element()
}
