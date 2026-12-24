//! The microphones, speakers and cameras the Voice & video page offers. While
//! it shows, the list follows what is plugged in.

use std::time::Duration;

use gpui::{Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString};
use gpui::{Styled as _, Task, div, px};
use owncord_client::types::{DeviceInfo, DeviceKind};
use owncord_ui::{Button, ButtonKind, Key, MenuItem, Text, UserText};
use owncord_viewmodel::SettingsTab;

use crate::window::SettingsWindow;

/// How often the list is read; the engine looks for devices as often.
const EVERY: Duration = Duration::from_secs(2);

/// The devices, read while the page shows.
#[derive(Default)]
pub(crate) struct Devices {
    /// `None` until they were read since the page opened.
    list: Option<Vec<DeviceInfo>>,
    follow: Option<Task<()>>,
}

impl SettingsWindow {
    /// Starts and stops reading the list with the page.
    pub(crate) fn follow_devices(&mut self, cx: &mut Context<Self>) {
        if self.shown_tab(cx) != Some(SettingsTab::VoiceVideo) {
            self.devices = Devices::default();
        } else if self.devices.follow.is_none() {
            self.devices.follow = Some(cx.spawn(async move |this, cx| {
                while let Ok(read) = this.update(cx, |this, cx| this.actions.audio_devices(cx)) {
                    let list = read.await;
                    this.update(cx, |this, cx| this.devices_read(list, cx)).ok();
                    cx.background_executor().timer(EVERY).await;
                }
            }));
        }
    }

    fn devices_read(&mut self, list: Vec<DeviceInfo>, cx: &mut Context<Self>) {
        if self.devices.list.as_ref() == Some(&list) {
            return;
        }
        // One that was saved without its name gets it now.
        let store = self.actions.store();
        for d in &list {
            let (id, name) = store.device(d.kind);
            if *d.id.0 == *id && *d.name != *name {
                store.pick_device(d.kind, &id, &d.name).ok();
            }
        }
        self.devices.list = Some(list);
        cx.notify();
    }

    fn device(&self, kind: DeviceKind, id: &str) -> Option<&DeviceInfo> {
        let mut all = self.devices.list.iter().flatten();
        all.find(|d| d.kind == kind && *d.id.0 == *id)
    }

    /// The device the system uses for `kind` now.
    pub(crate) fn default_of(&self, kind: DeviceKind) -> Option<&DeviceInfo> {
        let mut all = self.devices.list.iter().flatten();
        all.find(|d| d.kind == kind && d.is_default)
    }

    /// Picks the device `id` (empty: the OS default) for `kind`.
    pub fn pick_device(&mut self, kind: DeviceKind, id: &str, cx: &mut Context<Self>) {
        let name = self.device(kind, id).map(|d| d.name.clone());
        // The OS gives short ids, so a refusal here only drops a pick nobody
        // can make.
        let store = self.actions.store();
        store.pick_device(kind, id, &name.unwrap_or_default()).ok();
        cx.notify();
    }

    /// The label of the device picked for `kind`.
    #[must_use]
    pub fn device_label(&self, kind: DeviceKind) -> SharedString {
        let (id, saved) = self.actions.store().device(kind);
        if id.is_empty() {
            return self.default_device(kind).resolve();
        }
        if let Some(d) = self.device(kind, &id) {
            return SharedString::from(d.name.to_string());
        }
        // The id says nothing to the user, so it never shows.
        let name = if saved.is_empty() {
            Text::new(Key::SettingsDevicePicked).resolve()
        } else {
            SharedString::from(saved)
        };
        // Until the list is read, the pick shows as it is saved.
        if self.devices.list.is_none() {
            return name;
        }
        Text::new(Key::SettingsDeviceMissing)
            .arg("name", name)
            .resolve()
    }

    /// The devices of `kind` as the menu offers them now.
    pub fn device_items(&self, kind: DeviceKind, cx: &Context<Self>) -> Vec<MenuItem> {
        let pick = |id: String| {
            let me = cx.entity().downgrade();
            move |_: &mut gpui::Window, cx: &mut gpui::App| {
                me.update(cx, |s, cx| s.pick_device(kind, &id, cx)).ok();
            }
        };
        let default = self.default_device(kind);
        let all = self.devices.list.iter().flatten();
        std::iter::once(MenuItem::new(default, pick(String::new())))
            .chain(all.filter(|d| d.kind == kind).map(|d| {
                let name = UserText::new(d.name.to_string());
                MenuItem::user(name, pick(d.id.0.to_string()))
            }))
            .collect()
    }

    pub(crate) fn device_picker(
        &self,
        kind: DeviceKind,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let id = match kind {
            DeviceKind::AudioInput => "settings-input-device",
            DeviceKind::AudioOutput => "settings-output-device",
            DeviceKind::Camera => "settings-camera-device",
        };
        div()
            .debug_selector(move || id.into())
            .max_w(px(320.))
            .child(
                Button::user(
                    id,
                    ButtonKind::Secondary,
                    UserText::new(self.device_label(kind)),
                )
                .caret()
                .with_menu(self.device_items(kind, cx)),
            )
    }
}
