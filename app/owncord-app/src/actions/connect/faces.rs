//! What a server says about itself: its own name and its icon, kept for the
//! next start (`docs/decisions/D-246.md`), and how long it keeps messages. Asked with every health
//! check of the sign-in screen and once for each session. No token is sent.

use std::sync::Arc;

use gpui::{App, AppContext, AsyncApp, RenderImage};
use owncord_bridge::spawn_tokio;
use owncord_client::images::DecodedImage;
use owncord_client::platform::server_key_of;
use owncord_client::types::ServerInfo;
use owncord_ui::ServerPictures;

use crate::actions::connect::ClientConnect;

fn image(icon: DecodedImage) -> Arc<RenderImage> {
    Arc::new(RenderImage::new(vec![icon.into_frame()]))
}

impl ClientConnect {
    /// Gives the tab of the saved server `key` the name the list has now.
    pub(crate) fn name_tab(&self, key: &str, cx: &mut App) {
        let named = self.profiles.list().into_iter().find(|s| s.key == key);
        if let (Some(server), Some(servers)) = (named, &self.servers) {
            servers
                .update(cx, |list, cx| {
                    if list.rename(key, server.shown_name()) {
                        cx.notify();
                    }
                })
                .ok();
        }
    }

    /// Shows the kept icons of the saved servers, read off the UI thread.
    pub fn show_kept_icons(&self, cx: &App) {
        let kept: Vec<(String, String)> = self
            .profiles
            .list()
            .into_iter()
            .filter_map(|s| Some((s.key, s.icon?)))
            .collect();
        if kept.is_empty() {
            return;
        }
        let icons = Arc::clone(&self.icons);
        let read = cx.background_executor().spawn(async move {
            kept.into_iter()
                .filter_map(|(key, hash)| Some((icons.load(&key, &hash)?, key, hash)))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |cx| {
            for (icon, key, hash) in read.await {
                cx.update(|cx| ServerPictures::set(&key, &hash, Some(image(icon)), cx));
            }
        })
        .detach();
    }

    /// Asks the saved server `key` for its name and icon.
    pub fn ask_face(&self, key: &str, cx: &App) {
        let Some(address) = self
            .profiles
            .list()
            .into_iter()
            .find(|s| s.key == key)
            .map(|s| s.address)
        else {
            return;
        };
        let (this, asked) = (self.clone(), address.clone());
        let info = spawn_tokio(cx, async move {
            let flow = this.sign_ins.flow().await;
            let target = flow.target(&asked).ok()?;
            flow.server_info(&target).await.ok()
        });
        let this = self.clone();
        cx.spawn(async move |cx| {
            if let Ok(Some(info)) = info.await {
                this.learn(&address, &info, cx);
            }
        })
        .detach();
    }

    /// Keeps what the server at `address` says about itself: the name for
    /// its tab and its row, and the icon when its hash is another one than
    /// the one shown. A server that is not saved gets neither.
    pub(crate) fn learn(&self, address: &str, info: &ServerInfo, cx: &mut AsyncApp) {
        let Some(key) = server_key_of(address).map(|k| k.as_str().to_owned()) else {
            return;
        };
        if let Some(servers) = &self.servers {
            let days = info.retention.map(|r| r.messages_days);
            servers
                .update(cx, |list, cx| {
                    if list.set_retention(&key, days) {
                        cx.notify();
                    }
                })
                .ok();
        }
        let hash = info.icon_hash().map(str::to_owned);
        if let Some(epoch) = info.protocol_epoch {
            self.profiles
                .set_epoch(&key, epoch, owncord_viewmodel::time::now_unix());
        }
        let before = self.profiles.list().into_iter().find(|s| s.key == key);
        let Some(before) = before else { return };
        if self.profiles.set_face(&key, &info.name, hash.as_deref()) {
            if let Some(old) = before.icon.filter(|old| Some(old) != hash.as_ref()) {
                self.drop_icon(&key, old, cx);
            }
            cx.update(|cx| self.name_tab(&key, cx));
        }
        let Some(hash) = hash else {
            cx.update(|cx| ServerPictures::remove(&key, cx));
            return;
        };
        if cx.update(|cx| ServerPictures::has(&key, &hash, cx)) {
            return;
        }
        let (this, address, k, h) = (self.clone(), address.to_owned(), key.clone(), hash.clone());
        let got =
            cx.update(|cx| spawn_tokio(cx, async move { this.icon_of(&address, &k, &h).await }));
        let this = self.clone();
        cx.spawn(async move |cx| {
            let Ok(Some(answer)) = got.await else { return };
            // The server may have been removed, or say another hash by now.
            let wanted = this
                .profiles
                .list()
                .iter()
                .any(|s| s.key == key && s.icon.as_deref() == Some(&hash));
            if wanted {
                cx.update(|cx| ServerPictures::set(&key, &hash, answer.map(image), cx));
            } else {
                this.drop_icon(&key, hash, cx);
            }
        })
        .detach();
    }

    /// The icon `hash` of the server, kept or fetched. `None` when it could
    /// not be asked now; `Some(None)` when it is no picture.
    async fn icon_of(&self, address: &str, key: &str, hash: &str) -> Option<Option<DecodedImage>> {
        let (icons, k, h) = (Arc::clone(&self.icons), key.to_owned(), hash.to_owned());
        let kept = tokio::task::spawn_blocking(move || icons.load(&k, &h));
        if let Ok(Some(icon)) = kept.await {
            return Some(Some(icon));
        }
        let flow = self.sign_ins.flow().await;
        let bytes = flow.server_icon(&flow.target(address).ok()?).await.ok()?;
        let (icons, k, h) = (Arc::clone(&self.icons), key.to_owned(), hash.to_owned());
        tokio::task::spawn_blocking(move || icons.take(&k, &h, &bytes))
            .await
            .ok()
    }

    /// Deletes a kept icon off the UI thread.
    pub(crate) fn drop_icon(&self, key: &str, hash: String, cx: &impl AppContext) {
        let (icons, key) = (Arc::clone(&self.icons), key.to_owned());
        cx.background_spawn(async move { icons.remove(&key, &hash) })
            .detach();
    }
}
