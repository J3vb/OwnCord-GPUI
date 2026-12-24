//! The user's files without a server.

use std::future::poll_fn;
use std::sync::Mutex;
use std::task::{Poll, Waker};

use owncord_client::account::BoxFuture;
use owncord_client::my_uploads::{
    StorageUsage, UploadQuery, UploadSort, UploadState, UploadedFile, UploadsApi, UploadsError,
    UploadsReply,
};
use owncord_client::types::{Attachment, ChannelId};

/// Files per page here, so few files make several pages.
const PAGE: usize = 2;

#[derive(Default)]
struct State {
    /// Newest first.
    files: Vec<UploadedFile>,
    queries: Vec<UploadQuery>,
    removed: Vec<String>,
    fail_list: bool,
    fail_remove: Option<UploadsError>,
    held: bool,
    wakers: Vec<Waker>,
}

/// Lists and removes what [`Self::file`] put in.
#[derive(Default)]
pub struct FakeUploads(Mutex<State>);

impl FakeUploads {
    pub fn file(&self, id: &str, name: &str, size: u64, state: UploadState, channel: Option<i64>) {
        self.0.lock().unwrap().files.push(UploadedFile {
            attachment: Attachment {
                id: id.to_owned(),
                filename: name.to_owned(),
                size,
                mime_type: (name.rsplit_once('.'))
                    .filter(|(_, ext)| matches!(*ext, "png" | "gif"))
                    .map(|(_, ext)| format!("image/{ext}")),
                url: None,
                width: None,
                height: None,
                duration_ms: None,
                waveform: None,
            },
            uploaded_at: "2026-12-18 10:00:00".to_owned(),
            channel_id: channel.and_then(ChannelId::new),
            state,
            removable: !matches!(state, UploadState::Avatar),
        });
    }

    pub fn fail_list(&self, on: bool) {
        self.0.lock().unwrap().fail_list = on;
    }

    pub fn fail_remove(&self, e: Option<UploadsError>) {
        self.0.lock().unwrap().fail_remove = e;
    }

    /// Listings are worked out at once but wait for [`Self::release`].
    pub fn hold(&self) {
        self.0.lock().unwrap().held = true;
    }

    pub fn release(&self) {
        let mut s = self.0.lock().unwrap();
        s.held = false;
        s.wakers.drain(..).for_each(Waker::wake);
    }

    pub fn queries(&self) -> Vec<UploadQuery> {
        self.0.lock().unwrap().queries.clone()
    }

    pub fn removed(&self) -> Vec<String> {
        self.0.lock().unwrap().removed.clone()
    }
}

impl UploadsApi for FakeUploads {
    fn usage(&self) -> BoxFuture<'_, Result<StorageUsage, UploadsError>> {
        let used_bytes = (self.0.lock().unwrap().files.iter())
            .map(|f| f.attachment.size)
            .sum();
        Box::pin(std::future::ready(Ok(StorageUsage {
            used_bytes,
            quota_bytes: 1000,
        })))
    }

    fn list(&self, query: UploadQuery) -> BoxFuture<'_, Result<UploadsReply, UploadsError>> {
        let mut s = self.0.lock().unwrap();
        let mut files: Vec<UploadedFile> = (s.files.iter())
            .filter(|f| f.attachment.filename.contains(&query.name))
            .cloned()
            .collect();
        if query.sort == UploadSort::Largest {
            files.sort_by_key(|f| std::cmp::Reverse(f.attachment.size));
        }
        // The cursor is the last file listed, so removing moves nothing.
        let from = query.cursor.as_ref().map_or(0, |c| {
            files
                .iter()
                .position(|f| f.attachment.id == *c)
                .map_or(0, |i| i + 1)
        });
        let items: Vec<_> = files.iter().skip(from).take(PAGE).cloned().collect();
        let next_cursor = (from + PAGE < files.len())
            .then(|| items.last().map(|f| f.attachment.id.clone()))
            .flatten();
        let fail = s.fail_list;
        s.queries.push(query);
        drop(s);
        Box::pin(async move {
            poll_fn(|cx| {
                let mut s = self.0.lock().unwrap();
                if s.held {
                    s.wakers.push(cx.waker().clone());
                    return Poll::Pending;
                }
                Poll::Ready(())
            })
            .await;
            if fail {
                return Err(UploadsError::Failed);
            }
            Ok(UploadsReply { items, next_cursor })
        })
    }

    fn remove(&self, id: String) -> BoxFuture<'_, Result<(), UploadsError>> {
        let mut s = self.0.lock().unwrap();
        let answer = match s.fail_remove {
            Some(e) => Err(e),
            None => {
                s.files.retain(|f| f.attachment.id != id);
                Ok(())
            }
        };
        s.removed.push(id);
        Box::pin(std::future::ready(answer))
    }
}
