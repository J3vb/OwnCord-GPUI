//! Which camera: the list above the arrow on a camera button.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, Window, div,
};
use owncord_client::SettingValue;
use owncord_client::settings::registry;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, Key, MenuItem, MenuSide, Text, UserText};

use super::CameraPreview;
use crate::actions::CallActions;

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
        let now = picked(&self.actions);
        let entry = |label: Option<&str>, id: &str| {
            let (store, id) = (store.clone(), std::sync::Arc::<str>::from(id));
            let on = *id == *now;
            let pick = move |_: &mut Window, _: &mut App| {
                // An id the OS gave is short and plain, so it is taken.
                let value = SettingValue::Text(id.clone());
                store.set(registry::CAMERA_DEVICE, value).ok();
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
            .chain(self.cameras.iter().map(|d| entry(Some(&d.name), &d.id.0)))
            .collect()
    }

    pub(super) fn camera_name(&self) -> SharedString {
        let now = picked(&self.actions);
        match self.cameras.iter().find(|d| *d.id.0 == *now) {
            Some(d) => UserText::new(d.name.to_string()).0,
            None => Text::new(Key::CallCameraDefault).resolve(),
        }
    }
}

/// The arrow on a camera button: lists the cameras above it.
pub fn camera_arrow(preview: &Entity<CameraPreview>) -> AnyElement {
    let (items, reload) = (preview.downgrade(), preview.downgrade());
    div()
        .debug_selector(|| "camera-arrow".into())
        .child(
            Button::icon(
                "camera-arrow",
                IconName::ChevronUp,
                Text::new(Key::CallCameraPick),
            )
            .tiny()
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

/// The id of the camera the settings name; empty for the default one.
fn picked(actions: &Rc<dyn CallActions>) -> std::sync::Arc<str> {
    match actions.store().get(registry::CAMERA_DEVICE) {
        Some(SettingValue::Text(id)) => id,
        _ => std::sync::Arc::from(""),
    }
}
