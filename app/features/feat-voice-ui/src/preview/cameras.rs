//! Which camera: the list above the arrow on a camera button.

use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Window, div,
};
use owncord_client::types::{DeviceInfo, DeviceKind};
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, MenuItem, MenuSide, Text, Theme, UserText};

use super::CameraPreview;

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
