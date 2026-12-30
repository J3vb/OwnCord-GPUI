//! `Uploads`: the files of unsent messages, and the messages sent while
//! their files still upload (D-213).
//!
//! Ported from the current client (J3vb/OwnCord,
//! `Client/src/features/messaging/composer/{inputAttachments,inputSend,inputShared}.ts`,
//! `sendQueue.ts`, `attachmentTtl.ts` and `spoilerAttachment.ts`).
//!
//! - A draft's files belong to (session, conversation), not to a view: they
//!   and their running uploads survive a channel switch. A thread and a DM
//!   are conversations with an id of their own.
//! - [`Uploads::send`] moves the draft's files to a message that shows as
//!   pending at once and goes out, once, when every file has a fresh upload
//!   id and the session is connected. The first failed upload stops the rest
//!   and fails the row; [`Uploads::retry_send`] uploads only what is
//!   missing.
//! - The server forgets an unsent upload after a while. An id past
//!   five sixths of that time is never sent: its file goes up again.
//! - A file no message will carry (removed, replaced, discarded with its
//!   message, or landed too late) is withdrawn from the server.
//! - A session's end drops everything it had; what was uploaded and not sent
//!   is left to the server's own sweep.
//!
//! Tasks: one per running upload, one per message on its way, one per
//! withdrawal, all ended by the session's token. One `std::sync::Mutex`,
//! never held across an await and never while taking another lock.

mod coming;
mod file;
mod post;
mod send;

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use owncord_core::connection::BoxFuture;
use owncord_core::{SessionHandle, UploadSource, WallClock};
use owncord_proto::payloads::{Attachment, UploadPolicy, UploadReply};
use owncord_proto::{ChannelId, ClientMessageId, SessionId};
use owncord_transport::{PicturePlace, UploadBody, UploadError};
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;

pub use coming::{Arrival, Coming};
pub use file::{
    Bitmap, LONG_TEXT_FILE, UploadData, UploadFile, has_preview, is_spoiler_name, plain_name,
    takes_long_text,
};
use file::{refusal, toggled_spoiler_name, trusted_for_ms};
pub use post::PostFiles;
use send::Send;

/// Most files on one message (the server refuses more).
pub const MAX_ATTACHMENTS: usize = 10;

/// Uploads one session runs at once (the server's limit per user).
const MAX_PARALLEL: usize = 10;

/// The wait before an upload the server had no room for starts again, when it
/// named no time.
const DEFAULT_PAUSE: Duration = Duration::from_secs(10);

/// The shortest and the longest such wait, whatever the server named: it
/// counts uploads over one minute.
const PAUSE_BOUNDS: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(60));

/// One file of a draft or of a message on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UploadId(u64);

#[cfg(feature = "test-support")]
impl UploadId {
    /// An id for a fake of the uploads.
    pub fn fake(n: u64) -> Self {
        Self(n)
    }
}

/// Why a file has no upload.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UploadFailure {
    /// Over this server's limit of `max` bytes; nothing was sent.
    #[error("the file is larger than {max} bytes")]
    TooLarge {
        /// The limit in bytes.
        max: u64,
    },
    /// This server does not take the extension (empty: a name without
    /// one); nothing was sent.
    #[error("the file type is blocked")]
    BlockedType {
        /// The extension, lowercase.
        extension: String,
    },
    /// The transfer failed or the server refused it.
    #[error(transparent)]
    Upload(#[from] UploadError),
    /// The program it was pasted from did not hand it over, and is not asked
    /// again.
    #[error("the file never came")]
    NeverCame,
    /// Stopped with the rest of its message.
    #[error("the upload was cancelled")]
    Cancelled,
    /// The message went out without it: the server no longer had the file.
    #[error("the file was not attached")]
    NotAttached,
}

impl UploadFailure {
    /// Whether trying again can help: not for a file this server does not
    /// take, or one that is not there.
    pub fn can_retry(&self) -> bool {
        !matches!(
            self,
            Self::TooLarge { .. }
                | Self::BlockedType { .. }
                | Self::NeverCame
                | Self::Upload(UploadError::TooLarge | UploadError::BlockedType)
        )
    }
}

/// How far a file is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadState {
    /// Not started: other uploads go first, or the server asked to wait.
    Waiting,
    /// On its way.
    Uploading {
        /// Bytes sent so far.
        sent: u64,
        /// Bytes in all.
        total: u64,
    },
    /// On the server.
    Done,
    /// Not on the server.
    Failed(UploadFailure),
}

/// One file as a view shows it.
#[derive(Debug, Clone)]
pub struct UploadItem {
    /// Names it in the calls of [`Uploads`].
    pub id: UploadId,
    /// The file name it has on the server ([`is_spoiler_name`] tells
    /// whether it is a spoiler).
    pub name: String,
    /// The file itself, for a thumbnail.
    pub data: UploadData,
    /// How far it is.
    pub state: UploadState,
}

/// Why a file was not taken into a draft. A file of a type or size the
/// server does not take is taken in, as failed (UI-23 shows its tile).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AddRefusal {
    /// The session ended.
    #[error("no live session")]
    NoSession,
    /// This server takes no uploads.
    #[error("uploads are disabled on this server")]
    Disabled,
    /// The user may not attach files in this channel.
    #[error("no permission to attach files here")]
    NotAllowed,
    /// The draft already has [`MAX_ATTACHMENTS`] files.
    #[error("too many files on one message")]
    TooMany,
}

/// Whether files are on their way ([`Uploads::running`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Running {
    /// Files of a draft.
    pub drafts: bool,
    /// Files of a sent message.
    pub messages: bool,
}

/// Why [`Uploads::send`] left the draft as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SendRefusal {
    /// The session ended.
    #[error("no live session")]
    NoSession,
    /// The draft has no files: send it as an ordinary message.
    #[error("the draft has no files")]
    NoFiles,
    /// A file failed: retry or remove it first.
    #[error("a file is not uploaded")]
    FailedFile,
    /// More than [`MAX_ATTACHMENTS`] files.
    #[error("too many files on one message")]
    TooMany,
    /// The text is too long.
    #[error("the message is too long")]
    TooLong,
    /// The session's command queue is full.
    #[error("busy")]
    Busy,
}

#[derive(Debug)]
enum Status {
    Waiting,
    Uploading,
    /// Uploaded at this device's `at_ms`.
    Done {
        reply: UploadReply,
        at_ms: u64,
    },
    Failed(UploadFailure),
}

/// A copy on the server under the name before a spoiler change.
struct Copy {
    name: String,
    reply: UploadReply,
    at_ms: u64,
}

struct Item {
    channel: ChannelId,
    /// The message it went with; `None` while it is in the draft.
    send: Option<u64>,
    file: UploadFile,
    max_bytes: u64,
    trusted_ms: u64,
    status: Status,
    total: u64,
    sent: Arc<AtomicU64>,
    /// The run whose result counts; an older one's file is withdrawn.
    run: u64,
    cancel: CancellationToken,
    /// The last copy under another name, withdrawn once the new one is
    /// there: a failed upload loses nothing, and changing back takes it up.
    replaces: Option<Copy>,
}

impl Item {
    /// A file of a draft that has not started.
    fn new(
        channel: ChannelId,
        file: UploadFile,
        policy: &UploadPolicy,
        cancel: CancellationToken,
    ) -> Self {
        Self {
            channel,
            send: None,
            file,
            max_bytes: policy.max_upload_bytes,
            trusted_ms: trusted_for_ms(policy),
            status: Status::Waiting,
            total: 0,
            sent: Arc::default(),
            run: 0,
            cancel,
            replaces: None,
        }
    }

    /// As the row of its message shows it while it uploads.
    fn shown(&self) -> Attachment {
        Attachment {
            id: String::new(),
            filename: self.file.name.clone(),
            size: self.file.data.known_size().unwrap_or(self.total),
            mime_type: None,
            url: None,
            width: None,
            height: None,
            duration_ms: None,
            waveform: None,
        }
    }

    fn view(&self, id: UploadId) -> UploadItem {
        UploadItem {
            id,
            name: self.file.name.clone(),
            data: self.file.data.clone(),
            state: match &self.status {
                Status::Waiting => UploadState::Waiting,
                Status::Uploading => UploadState::Uploading {
                    sent: self.sent.load(Ordering::Relaxed).min(self.total),
                    total: self.total,
                },
                Status::Done { .. } => UploadState::Done,
                Status::Failed(f) => UploadState::Failed(f.clone()),
            },
        }
    }

    /// Why `policy` does not take the file, as far as its size is known.
    fn refused_by(&self, policy: &UploadPolicy) -> Option<UploadFailure> {
        let size = self.file.data.known_size().unwrap_or(self.total);
        refusal(&self.file.name, size, policy)
    }

    /// Whether the server surely still has it.
    fn fresh(&self, now_ms: u64) -> bool {
        matches!(&self.status, Status::Done { at_ms, .. }
            if now_ms.saturating_sub(*at_ms) < self.trusted_ms)
    }

    /// Ends its run and hands over the ids to withdraw.
    fn stop(&mut self) -> Vec<String> {
        self.cancel.cancel();
        self.run += 1;
        let mut ids: Vec<String> = self
            .replaces
            .take()
            .map(|c| c.reply.id)
            .into_iter()
            .collect();
        if let Status::Done { reply, .. } = &self.status {
            ids.push(reply.id.clone());
        }
        ids
    }
}

struct Live {
    source: Arc<dyn UploadSource>,
    session: SessionHandle,
    clock: Arc<dyn WallClock>,
    cancel: CancellationToken,
    permits: Arc<Semaphore>,
    /// By id, so in the order they were added.
    items: BTreeMap<UploadId, Item>,
    sends: BTreeMap<u64, Send>,
}

impl Live {
    fn draft(&self, channel: ChannelId) -> impl Iterator<Item = (UploadId, &Item)> {
        self.items
            .iter()
            .filter(move |(_, i)| i.channel == channel && i.send.is_none())
            .map(|(id, i)| (*id, i))
    }

    fn of_send(&self, send: u64) -> impl Iterator<Item = (UploadId, &Item)> {
        self.items
            .iter()
            .filter(move |(_, i)| i.send == Some(send))
            .map(|(id, i)| (*id, i))
    }
}

struct Inner {
    sessions: Mutex<HashMap<SessionId, Live>>,
    changed: watch::Sender<u64>,
    runtime: tokio::runtime::Handle,
    next: AtomicU64,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, HashMap<SessionId, Live>> {
        self.sessions.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tick(&self) {
        self.changed.send_modify(|n| *n = n.wrapping_add(1));
    }

    fn next_id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// Withdraws `ids` in the background. Best effort: the server's sweep
    /// takes what is left.
    fn withdraw(&self, live: &Live, ids: Vec<String>) {
        for id in ids {
            let call = live.source.withdraw(id);
            let cancel = live.cancel.clone();
            // detached: ends with the call or the session; the server's sweep takes what is
            // left.
            self.runtime.spawn(async move {
                // Cancel safety: the loser is dropped for good.
                tokio::select! {
                    () = cancel.cancelled() => {}
                    r = call => if r.is_err() {
                        tracing::debug!("an unsent upload was not withdrawn");
                    }
                }
            });
        }
    }

    /// Starts (again) the upload of `id`. `first` is withdrawn before the
    /// file goes up, so a user near their quota has room for it.
    fn start(
        self: &Arc<Self>,
        session: SessionId,
        live: &mut Live,
        id: UploadId,
        first: Option<String>,
    ) {
        let cancel = live.cancel.child_token();
        let Some(item) = live.items.get_mut(&id) else {
            return;
        };
        item.cancel.cancel();
        item.cancel = cancel.clone();
        item.run += 1;
        item.status = Status::Waiting;
        item.sent = Arc::default();
        let job = Job {
            inner: Arc::clone(self),
            session,
            id,
            run: item.run,
            file: item.file.clone(),
            max_bytes: item.max_bytes,
            sent: Arc::clone(&item.sent),
            source: Arc::clone(&live.source),
            permits: Arc::clone(&live.permits),
            cancel,
            ended: live.cancel.clone(),
        };
        // detached: ends with the upload or its cancel; after a panic the file stays
        // "uploading" until the user cancels it.
        self.runtime.spawn(job.run(first));
    }
}

/// One upload under way.
struct Job {
    inner: Arc<Inner>,
    session: SessionId,
    id: UploadId,
    run: u64,
    file: UploadFile,
    max_bytes: u64,
    sent: Arc<AtomicU64>,
    source: Arc<dyn UploadSource>,
    permits: Arc<Semaphore>,
    cancel: CancellationToken,
    /// The session's end.
    ended: CancellationToken,
}

impl Job {
    async fn run(self, mut first: Option<String>) {
        loop {
            let result = self.attempt(&mut first).await;
            if let Some(id) = first.take() {
                self.give_back(id);
            }
            let Some(result) = result else {
                return;
            };
            let Err(UploadFailure::Upload(UploadError::RateLimited { retry_after })) = result
            else {
                return self.settle(result);
            };
            self.sent.store(0, Ordering::Relaxed);
            self.update(|item| item.status = Status::Waiting);
            let (least, most) = PAUSE_BOUNDS;
            let pause = retry_after.unwrap_or(DEFAULT_PAUSE).clamp(least, most);
            // Cancel safety: nothing of the file is on the server.
            tokio::select! {
                () = self.cancel.cancelled() => return,
                () = tokio::time::sleep(pause) => {}
            }
        }
    }

    /// Uploads the file once; `None` when it was cancelled before the server
    /// could have it. Takes `first` once that was withdrawn.
    async fn attempt(
        &self,
        first: &mut Option<String>,
    ) -> Option<Result<UploadReply, UploadFailure>> {
        // Cancel safety: nothing was sent yet; all of it may be dropped.
        let ready = tokio::select! {
            () = self.cancel.cancelled() => return None,
            r = self.prepare(first) => r,
        };
        let (body, _permit) = match ready {
            Ok(r) => r,
            Err(f) => return Some(Err(f)),
        };
        let total = body.size();
        self.update(|item| {
            item.total = total;
            item.status = Status::Uploading;
        });
        let mut upload = self
            .source
            .upload(self.file.name.clone(), body, Arc::clone(&self.sent));
        // Cancel safety: a cancelled upload is dropped only while part of
        // the file is still here. Once all of it went out the server may
        // have stored it, so its answer is awaited and the file withdrawn.
        let result = tokio::select! {
            biased;
            r = &mut upload => r,
            () = self.cancel.cancelled() => {
                if self.sent.load(Ordering::Relaxed) < total {
                    return None;
                }
                tokio::select! {
                    () = self.ended.cancelled() => return None,
                    r = upload => r,
                }
            }
        };
        Some(result.map_err(UploadFailure::Upload))
    }

    /// Opens the file, checks its size, frees the old copy's space and
    /// waits for a turn.
    async fn prepare(
        &self,
        first: &mut Option<String>,
    ) -> Result<
        (
            owncord_transport::UploadBody,
            tokio::sync::OwnedSemaphorePermit,
        ),
        UploadFailure,
    > {
        let body = self.file.data.open().await?;
        if body.size() > self.max_bytes {
            return Err(UploadFailure::TooLarge {
                max: self.max_bytes,
            });
        }
        if let Some(id) = first.clone() {
            // Best effort, as every withdrawal.
            let _ = self.source.withdraw(id).await;
            *first = None;
        }
        let permit = Arc::clone(&self.permits)
            .acquire_owned()
            .await
            .map_err(|_| UploadFailure::Cancelled)?;
        Ok((body, permit))
    }

    /// Withdraws the old copy when the upload ended before it did.
    fn give_back(&self, id: String) {
        if let Some(live) = self.inner.lock().get(&self.session) {
            self.inner.withdraw(live, vec![id]);
        }
    }

    /// Changes the item, if this run still counts.
    fn update(&self, f: impl FnOnce(&mut Item)) {
        let mut sessions = self.inner.lock();
        let item = sessions
            .get_mut(&self.session)
            .and_then(|l| l.items.get_mut(&self.id))
            .filter(|i| i.run == self.run);
        if let Some(item) = item {
            f(item);
        }
        drop(sessions);
        self.inner.tick();
    }

    fn settle(&self, result: Result<UploadReply, UploadFailure>) {
        let mut sessions = self.inner.lock();
        let Some(live) = sessions.get_mut(&self.session) else {
            return;
        };
        let at_ms = live.clock.now_ms();
        let item = live.items.get_mut(&self.id).filter(|i| i.run == self.run);
        let withdraw = match (item, result) {
            (Some(item), Ok(reply)) => {
                item.status = Status::Done { reply, at_ms };
                item.replaces.take().map(|c| c.reply.id)
            }
            (Some(item), Err(f)) => {
                item.status = Status::Failed(f);
                None
            }
            // Removed or replaced while it finished.
            (None, Ok(reply)) => Some(reply.id),
            (None, Err(_)) => None,
        };
        self.inner.withdraw(live, withdraw.into_iter().collect());
        drop(sessions);
        self.inner.tick();
    }
}

/// The uploads of every live session. Cheap to clone; methods never block.
#[derive(Clone)]
pub struct Uploads {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Uploads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Uploads").finish_non_exhaustive()
    }
}

impl Uploads {
    pub(crate) fn new(runtime: tokio::runtime::Handle) -> Self {
        Self {
            inner: Arc::new(Inner {
                sessions: Mutex::default(),
                changed: watch::channel(0).0,
                runtime,
                next: AtomicU64::new(1),
            }),
        }
    }

    pub(crate) fn open_session(
        &self,
        handle: SessionHandle,
        source: Arc<dyn UploadSource>,
        clock: Arc<dyn WallClock>,
    ) {
        let live = Live {
            source,
            clock,
            cancel: CancellationToken::new(),
            permits: Arc::new(Semaphore::new(MAX_PARALLEL)),
            items: BTreeMap::new(),
            sends: BTreeMap::new(),
            session: handle,
        };
        self.inner.lock().insert(live.session.id(), live);
    }

    /// Ends the session's uploads and forgets its drafts and messages.
    pub(crate) fn end_session(&self, session: SessionId) {
        let ended = self.inner.lock().remove(&session);
        if let Some(live) = ended {
            live.cancel.cancel();
            self.inner.tick();
        }
    }

    /// Counts up on every change but progress: while a file is
    /// [`UploadState::Uploading`], read its progress on a timer.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.inner.changed.subscribe()
    }

    /// Sends `picture` as the signed-in user's or a group's picture at
    /// `place`, or removes the one there with `None`. The new address comes
    /// with the server's own event. The session's end ends it.
    pub fn set_picture(
        &self,
        session: SessionId,
        place: PicturePlace,
        picture: Option<Arc<[u8]>>,
    ) -> BoxFuture<'static, Result<(), UploadError>> {
        let call = self.inner.lock().get(&session).map(|live| {
            let call = live
                .source
                .set_picture(place, picture.map(UploadBody::bytes));
            (call, live.cancel.clone())
        });
        let Some((call, ended)) = call else {
            return Box::pin(async { Err(UploadError::Network) });
        };
        let running = self.inner.runtime.spawn(async move {
            // Cancel safety: nobody is left to hear the answer.
            tokio::select! {
                () = ended.cancelled() => Err(UploadError::Network),
                r = call => r,
            }
        });
        Box::pin(async move { running.await.unwrap_or(Err(UploadError::Network)) })
    }

    /// Takes `file` into the draft of `channel` (a channel, DM or thread)
    /// and starts its upload. `policy` is the server's
    /// (`ServerPolicies::upload`), `can_attach` the channel's
    /// (`ChannelRow::can_attach`).
    ///
    /// # Errors
    ///
    /// [`AddRefusal`]; the draft is unchanged then.
    pub fn add(
        &self,
        session: SessionId,
        channel: ChannelId,
        file: UploadFile,
        policy: &UploadPolicy,
        can_attach: Option<bool>,
    ) -> Result<UploadId, AddRefusal> {
        let mut sessions = self.inner.lock();
        let live = sessions.get_mut(&session).ok_or(AddRefusal::NoSession)?;
        if policy.max_upload_bytes == 0 {
            return Err(AddRefusal::Disabled);
        }
        if can_attach == Some(false) {
            return Err(AddRefusal::NotAllowed);
        }
        let refused = file.refused_by(policy);
        // A tile that can only be removed takes no place of a file.
        let taken = live
            .draft(channel)
            .filter(|(_, i)| !matches!(&i.status, Status::Failed(f) if !f.can_retry()))
            .count();
        if refused.is_none() && taken >= MAX_ATTACHMENTS {
            return Err(AddRefusal::TooMany);
        }
        let id = UploadId(self.inner.next_id());
        let start = refused.is_none();
        let mut item = Item::new(channel, file, policy, live.cancel.child_token());
        if let Some(why) = refused {
            item.status = Status::Failed(why);
        }
        live.items.insert(id, item);
        if start {
            self.inner.start(session, live, id, None);
        }
        drop(sessions);
        self.inner.tick();
        Ok(id)
    }

    /// Holds every file not sent yet against `policy`, the server's new one:
    /// a file it refuses now fails and is withdrawn from the server, and one
    /// of a draft that only the old one refused goes up.
    pub fn apply_policy(&self, session: SessionId, policy: &UploadPolicy) {
        let mut sessions = self.inner.lock();
        let Some(live) = sessions.get_mut(&session) else {
            return;
        };
        let (mut gone, mut again) = (Vec::new(), Vec::new());
        for (id, item) in &mut live.items {
            if item.send.is_some_and(|s| send::released(&live.sends, s)) {
                continue;
            }
            item.trusted_ms = trusted_for_ms(policy);
            if policy.max_upload_bytes > 0 {
                item.max_bytes = policy.max_upload_bytes;
            }
            let was_refused = matches!(
                &item.status,
                Status::Failed(UploadFailure::TooLarge { .. } | UploadFailure::BlockedType { .. })
            );
            match item.refused_by(policy) {
                Some(why) => {
                    gone.extend(item.stop());
                    item.status = Status::Failed(why);
                }
                None if was_refused && item.send.is_none() => again.push(*id),
                // The user retries a sent message.
                None if was_refused => item.status = Status::Failed(UploadFailure::Cancelled),
                None => {}
            }
        }
        self.inner.withdraw(live, gone);
        for id in again {
            self.inner.start(session, live, id, None);
        }
        drop(sessions);
        self.inner.tick();
    }

    /// Whether files of drafts and of sent messages are on their way, in any
    /// session: what a view that shows progress has to redraw.
    pub fn running(&self) -> Running {
        let mut running = Running::default();
        for item in self.inner.lock().values().flat_map(|l| l.items.values()) {
            if matches!(item.status, Status::Uploading) {
                match item.send {
                    Some(_) => running.messages = true,
                    None => running.drafts = true,
                }
            }
        }
        running
    }

    /// The files in the draft of `channel`, in the order they were added.
    pub fn draft(&self, session: SessionId, channel: ChannelId) -> Vec<UploadItem> {
        self.inner
            .lock()
            .get(&session)
            .map(|l| l.draft(channel).map(|(id, i)| i.view(id)).collect())
            .unwrap_or_default()
    }

    /// Takes a file out of its draft: its upload ends, and what the server
    /// has of it is withdrawn.
    pub fn remove(&self, session: SessionId, id: UploadId) {
        self.with_draft_item(session, id, |inner, live| {
            if let Some(mut item) = live.items.remove(&id) {
                inner.withdraw(live, item.stop());
            }
        });
    }

    /// Uploads a failed file of a draft again; nothing happens for one that
    /// did not fail or whose failure is final ([`UploadFailure::can_retry`]).
    pub fn retry(&self, session: SessionId, id: UploadId) {
        self.with_draft_item(session, id, |inner, live| {
            let again = live
                .items
                .get(&id)
                .is_some_and(|i| matches!(&i.status, Status::Failed(f) if f.can_retry()));
            if again {
                inner.start(session, live, id, None);
            }
        });
    }

    /// Marks a file of a draft as a spoiler, or takes the mark off. The mark
    /// is part of the name (`SPOILER_`), so the file goes up again under the
    /// new one; the old copy is withdrawn once that has landed. Changing back
    /// before that takes the old copy up again.
    pub fn toggle_spoiler(&self, session: SessionId, id: UploadId) {
        self.with_draft_item(session, id, |inner, live| {
            let Some(item) = live.items.get_mut(&id) else {
                return;
            };
            let name = toggled_spoiler_name(&item.file.name);
            let before = std::mem::replace(&mut item.file.name, name);
            if let Some(old) = item.replaces.take_if(|c| c.name == item.file.name) {
                item.cancel.cancel();
                item.run += 1;
                item.status = Status::Done {
                    reply: old.reply,
                    at_ms: old.at_ms,
                };
                return;
            }
            if let Status::Done { reply, at_ms } = &item.status {
                item.replaces = Some(Copy {
                    name: before,
                    reply: reply.clone(),
                    at_ms: *at_ms,
                });
            }
            if !matches!(item.status, Status::Failed(_)) {
                inner.start(session, live, id, None);
            }
        });
    }

    fn with_draft_item(
        &self,
        session: SessionId,
        id: UploadId,
        f: impl FnOnce(&Arc<Inner>, &mut Live),
    ) {
        let mut sessions = self.inner.lock();
        let live = sessions
            .get_mut(&session)
            .filter(|l| l.items.get(&id).is_some_and(|i| i.send.is_none()));
        if let Some(live) = live {
            f(&self.inner, live);
        }
        drop(sessions);
        self.inner.tick();
    }

    /// The files of a message on its way (`MessageRow::client_message_id`
    /// of a pending or failed row), while it waits for them; empty for any
    /// other message.
    pub fn sending(&self, session: SessionId, message: ClientMessageId) -> Vec<UploadItem> {
        let sessions = self.inner.lock();
        let Some(live) = sessions.get(&session) else {
            return Vec::new();
        };
        send::find(live, message)
            .map(|s| live.of_send(s).map(|(id, i)| i.view(id)).collect())
            .unwrap_or_default()
    }
}
