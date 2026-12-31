//! `POST /api/v1/uploads` and `DELETE /api/v1/uploads/{id}` of the fake
//! server, and which files a `chat_send` attaches.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use owncord_core::connection::BoxFuture;
use owncord_core::{ApiError, UploadSource};
use owncord_proto::payloads::UploadReply;
use owncord_transport::{PicturePlace, TransportError, UploadBody, UploadError};
use serde_json::{Value, json};

use super::{FakeServer, State};

/// Where a scripted upload waits, or how it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadFault {
    /// Ends with this error after half of the body.
    Fail(UploadError),
    /// Stops after half of the body until [`FakeServer::release_uploads`].
    HoldBody,
    /// Has stored the file but holds the reply until
    /// [`FakeServer::release_uploads`].
    HoldReply,
}

#[derive(Debug, Default)]
pub(super) struct Uploads {
    /// Stored and not in a message: the JSON a message carries, and the bytes.
    staged: BTreeMap<String, (Value, Vec<u8>)>,
    faults: VecDeque<UploadFault>,
    names: Vec<String>,
    withdrawn: Vec<String>,
    pictures: Vec<(PicturePlace, Option<Vec<u8>>)>,
    picture_failures: VecDeque<UploadError>,
    next: u64,
    /// Uploads running now, and the most at once.
    running: usize,
    most_running: usize,
}

/// Counts an upload as running while it exists.
struct Running(FakeServer);

impl Running {
    fn new(server: &FakeServer) -> Self {
        let mut st = server.lock();
        st.uploads.running += 1;
        st.uploads.most_running = st.uploads.most_running.max(st.uploads.running);
        drop(st);
        server.touched();
        Self(server.clone())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.lock().uploads.running -= 1;
        self.0.touched();
    }
}

/// The upload routes; `viewer` is the user who calls them (`None`: nobody in
/// particular, whose group pictures are only noted).
struct FakeUploads {
    server: FakeServer,
    viewer: Option<i64>,
}

impl FakeServer {
    /// A picture of `width` x `height` by `author` that no connection hears
    /// of: only a read of the channel returns it. Its bytes are the caller's
    /// to serve.
    pub fn post_picture_unheard(&self, channel: i64, author: i64, (width, height): (u32, u32)) {
        let id = self.post_unheard(channel, author, "");
        let file = format!("00000000-0000-4000-8000-{id:012x}");
        let mut st = self.lock();
        if let Some(msg) = st.messages.get_mut(&channel).and_then(|m| m.get_mut(&id)) {
            msg["attachments"] = json!([{
                "id": file, "filename": "photo.png", "size": 500_000,
                "url": format!("/api/v1/files/{file}"), "mime": "image/png",
                "width": width, "height": height,
            }]);
        }
    }

    /// The upload routes of this server.
    pub fn uploads(&self) -> Arc<dyn UploadSource> {
        Arc::new(FakeUploads {
            server: self.clone(),
            viewer: None,
        })
    }

    /// The upload routes as user `viewer` calls them: a group's icon they
    /// remove is gone for its members.
    pub fn uploads_for(&self, viewer: i64) -> Arc<dyn UploadSource> {
        Arc::new(FakeUploads {
            server: self.clone(),
            viewer: Some(viewer),
        })
    }

    /// The next uploads follow `faults`, one each, in the order they start.
    pub fn script_uploads(&self, faults: impl IntoIterator<Item = UploadFault>) {
        self.lock().uploads.faults.extend(faults);
    }

    /// Lets every held upload go on.
    pub fn release_uploads(&self) {
        self.inner.upload_gate.send_modify(|n| *n += 1);
    }

    /// The ids of the files stored and not in a message.
    pub fn staged_uploads(&self) -> Vec<String> {
        self.lock().uploads.staged.keys().cloned().collect()
    }

    /// The bytes of a staged file.
    pub fn staged_bytes(&self, id: &str) -> Option<Vec<u8>> {
        self.lock().uploads.staged.get(id).map(|(_, b)| b.clone())
    }

    /// Forgets a staged file, as the server's sweep does.
    pub fn sweep_upload(&self, id: &str) {
        self.lock().uploads.staged.remove(id);
    }

    /// The file names of every upload that started, in order.
    pub fn upload_names(&self) -> Vec<String> {
        self.lock().uploads.names.clone()
    }

    /// The ids withdrawn so far, in order.
    pub fn withdrawn_uploads(&self) -> Vec<String> {
        self.lock().uploads.withdrawn.clone()
    }

    /// The profile pictures, banners and group icons set so far, in order;
    /// `None` for one removed.
    pub fn pictures(&self) -> Vec<(PicturePlace, Option<Vec<u8>>)> {
        self.lock().uploads.pictures.clone()
    }

    /// Refuses the next picture, set or removed, with `error`.
    pub fn fail_next_picture(&self, error: UploadError) {
        self.lock().uploads.picture_failures.push_back(error);
    }

    /// Uploads running now, and the most that ever ran at once.
    pub fn running_uploads(&self) -> (usize, usize) {
        let st = self.lock();
        (st.uploads.running, st.uploads.most_running)
    }

    /// The attachments of the stored message `id`.
    pub fn attachment_ids(&self, id: i64) -> Vec<String> {
        self.lock().attached(id)
    }
}

impl State {
    fn attached(&self, message: i64) -> Vec<String> {
        let list = self.find(message).map(|(_, m)| m["attachments"].clone());
        list.as_ref()
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|a| a["id"].as_str().map(str::to_owned))
            .collect()
    }

    /// Of the ids a repeated send names, those its stored `message` does not
    /// carry.
    pub(super) fn replay_skipped(&self, message: i64, ids: &Value) -> Vec<String> {
        let attached = self.attached(message);
        let ids = ids.as_array().into_iter().flatten();
        ids.filter_map(Value::as_str)
            .filter(|id| !attached.iter().any(|a| a == id))
            .map(str::to_owned)
            .collect()
    }

    /// Takes the staged files `ids` names into a message: what it carries,
    /// and the ids that are not there.
    pub(super) fn attach(&mut self, ids: &Value) -> (Vec<Value>, Vec<String>) {
        let (mut files, mut skipped) = (Vec::new(), Vec::new());
        let ids = ids.as_array().into_iter().flatten();
        for id in ids.filter_map(Value::as_str) {
            match self.uploads.staged.remove(id) {
                Some((file, _)) => files.push(file),
                None => skipped.push(id.to_owned()),
            }
        }
        (files, skipped)
    }
}

impl UploadSource for FakeUploads {
    fn upload(
        &self,
        name: String,
        mut body: UploadBody,
        sent: Arc<AtomicU64>,
    ) -> BoxFuture<'static, Result<UploadReply, UploadError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let _running = Running::new(&server);
            let voice = body.voice().cloned();
            let mut gate = server.inner.upload_gate.subscribe();
            let fault = {
                let mut st = server.lock();
                st.uploads.names.push(name.clone());
                st.uploads.faults.pop_front()
            };
            let mut bytes = Vec::new();
            let mut at_half = fault;
            while let Some(piece) = body.piece().await.map_err(|_| UploadError::File)? {
                let half = piece.len().div_ceil(2);
                for part in [&piece[..half], &piece[half..]] {
                    bytes.extend_from_slice(part);
                    let n = u64::try_from(part.len()).unwrap_or(u64::MAX);
                    sent.fetch_add(n, Ordering::Relaxed);
                    server.touched();
                    match at_half.take() {
                        Some(UploadFault::Fail(e)) => return Err(e),
                        Some(UploadFault::HoldBody) => {
                            let _ = gate.changed().await;
                        }
                        Some(UploadFault::HoldReply) | None => {}
                    }
                }
            }
            let reply = {
                let mut st = server.lock();
                st.uploads.next += 1;
                let id = format!("upload-{}", st.uploads.next);
                let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
                let (mime, width, height) = match &voice {
                    Some(_) => ("application/ogg", None, None),
                    None => ("image/png", Some(4), Some(3)),
                };
                let mut file = json!({
                    "id": id, "filename": name, "size": size,
                    "url": format!("/api/v1/files/{id}"), "mime": mime,
                });
                if let Some(note) = &voice {
                    file["duration_ms"] = note.duration_ms.into();
                    file["waveform"] = note.waveform.clone().into();
                } else {
                    file["width"] = width.into();
                    file["height"] = height.into();
                }
                st.uploads.staged.insert(id.clone(), (file, bytes));
                UploadReply {
                    id,
                    filename: name,
                    size,
                    mime: Some(mime.into()),
                    width,
                    height,
                    duration_ms: voice.as_ref().map(|v| v.duration_ms),
                    waveform: voice.map(|v| v.waveform),
                }
            };
            server.touched();
            if fault == Some(UploadFault::HoldReply) {
                let _ = gate.changed().await;
            }
            Ok(reply)
        })
    }

    fn withdraw(&self, id: String) -> BoxFuture<'static, Result<(), ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let found = {
                let mut st = server.lock();
                let found = st.uploads.staged.remove(&id).is_some();
                if found {
                    st.uploads.withdrawn.push(id);
                }
                found
            };
            server.touched();
            if found {
                Ok(())
            } else {
                Err(ApiError::Transport(TransportError::Http {
                    status: 404,
                    api_code: None,
                }))
            }
        })
    }

    fn set_picture(
        &self,
        place: PicturePlace,
        body: Option<UploadBody>,
    ) -> BoxFuture<'static, Result<(), UploadError>> {
        let (server, viewer) = (self.server.clone(), self.viewer);
        Box::pin(async move {
            let bytes = match body {
                Some(mut body) => {
                    let mut all = Vec::new();
                    while let Some(piece) = body.piece().await.map_err(|_| UploadError::File)? {
                        all.extend_from_slice(&piece);
                    }
                    Some(all)
                }
                None => None,
            };
            {
                let mut st = server.lock();
                if let Some(error) = st.uploads.picture_failures.pop_front() {
                    return Err(error);
                }
                if let (Some(viewer), PicturePlace::GroupIcon(channel), None) =
                    (viewer, place, &bytes)
                {
                    st.remove_group_icon(viewer, channel)
                        .map_err(|(status, _)| UploadError::Refused(status))?;
                }
                st.uploads.pictures.push((place, bytes));
            }
            server.touched();
            Ok(())
        })
    }
}
