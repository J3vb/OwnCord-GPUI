//! Files on their way out (UI-23, D-214): the app's uploads as the composers
//! and the message rows see them. The files themselves, their drafts and
//! their transfers live in `owncord_client::uploads`; here are what only a
//! view needs: thumbnails, refusals and the redraws.
//!
//! Two entities to observe: [`UploadBoard`] for the trays, and
//! [`UploadRows`] for the message lists, which moves only while a sent
//! message still uploads. Progress has no event of its own; while a file is
//! under way both follow it on a timer, and no timer runs otherwise.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Global, RenderImage, Subscription, Task};
use owncord_client::OutboxError;
use owncord_client::images::{BoxFuture, Fit};
use owncord_client::types::{ClientMessageId, ReplyTo, RowState, SessionId, UploadPolicy};
use owncord_client::uploads::{
    AddRefusal, Running, SendRefusal, UploadData, UploadFile, UploadId, UploadItem, Uploads,
    has_preview,
};
use owncord_ui::{MessageList, Text};
use owncord_viewmodel::DraftKey;

/// How often progress is redrawn while a file is under way.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// The box a thumbnail is decoded for: 64 px at 2.5x.
const THUMB: Fit = Fit {
    width: 160,
    height: 160,
};

/// Thumbnails made at once: a photo takes tens of megabytes meanwhile.
const DECODES: usize = 2;

/// What the views ask of the uploads: `owncord_client`'s [`Uploads`], or a
/// fake in tests. The methods are those of the same name there.
pub trait UploadActions: Send + Sync + 'static {
    /// Resolves with the change count once it is not `seen`; `None` when the
    /// uploads are gone.
    fn next_change(&self, seen: u64) -> BoxFuture<'static, Option<u64>>;
    /// Takes a file into a draft.
    ///
    /// # Errors
    ///
    /// [`AddRefusal`]; the draft is unchanged then.
    fn add(
        &self,
        at: DraftKey,
        file: UploadFile,
        policy: &UploadPolicy,
        can_attach: Option<bool>,
    ) -> Result<UploadId, AddRefusal>;
    /// The files of a draft.
    fn draft(&self, at: DraftKey) -> Vec<UploadItem>;
    /// Takes a file out of its draft.
    fn remove(&self, session: SessionId, id: UploadId);
    /// Uploads a failed file of a draft again.
    fn retry(&self, session: SessionId, id: UploadId);
    /// Marks a file of a draft as a spoiler or takes the mark off.
    fn toggle_spoiler(&self, session: SessionId, id: UploadId);
    /// Holds the files not sent yet against the server's new policy.
    fn apply_policy(&self, session: SessionId, policy: &UploadPolicy);
    /// Whether files are on their way.
    fn running(&self) -> Running;
    /// Sends the draft's files with `text`. Resolves with why the message
    /// was not taken, if it was not; its files are in the draft again then.
    ///
    /// # Errors
    ///
    /// [`SendRefusal`]; the draft is unchanged then.
    fn send(
        &self,
        at: DraftKey,
        text: String,
        reply: Option<ReplyTo>,
    ) -> Result<BoxFuture<'static, Result<(), OutboxError>>, SendRefusal>;
    /// Sends `file` as a message of its own, beside the draft. Resolves with
    /// whether the message was taken; when it was not, the file is in the
    /// draft.
    ///
    /// # Errors
    ///
    /// [`SendRefusal`]; nothing happened then.
    fn send_file(
        &self,
        at: DraftKey,
        file: UploadFile,
        policy: &UploadPolicy,
        reply: Option<ReplyTo>,
    ) -> Result<BoxFuture<'static, bool>, SendRefusal>;
    /// The files of a message that waits for them.
    fn sending(&self, session: SessionId, message: ClientMessageId) -> Vec<UploadItem>;
    /// Cancels the uploads of a message.
    fn cancel_send(&self, session: SessionId, message: ClientMessageId);
    /// Retries a failed message.
    fn resend(&self, session: SessionId, message: ClientMessageId);
    /// Drops a failed message and its files.
    fn discard_send(&self, session: SessionId, message: ClientMessageId);
}

impl UploadActions for Uploads {
    fn next_change(&self, seen: u64) -> BoxFuture<'static, Option<u64>> {
        let mut changes = self.subscribe();
        Box::pin(async move { changes.wait_for(|n| *n != seen).await.ok().map(|n| *n) })
    }
    fn add(
        &self,
        at: DraftKey,
        file: UploadFile,
        policy: &UploadPolicy,
        can_attach: Option<bool>,
    ) -> Result<UploadId, AddRefusal> {
        self.add(at.session, at.channel, file, policy, can_attach)
    }
    fn draft(&self, at: DraftKey) -> Vec<UploadItem> {
        self.draft(at.session, at.channel)
    }
    fn remove(&self, session: SessionId, id: UploadId) {
        self.remove(session, id);
    }
    fn retry(&self, session: SessionId, id: UploadId) {
        self.retry(session, id);
    }
    fn toggle_spoiler(&self, session: SessionId, id: UploadId) {
        self.toggle_spoiler(session, id);
    }
    fn apply_policy(&self, session: SessionId, policy: &UploadPolicy) {
        self.apply_policy(session, policy);
    }
    fn running(&self) -> Running {
        self.running()
    }
    fn send(
        &self,
        at: DraftKey,
        text: String,
        reply: Option<ReplyTo>,
    ) -> Result<BoxFuture<'static, Result<(), OutboxError>>, SendRefusal> {
        let answer = self.send(at.session, at.channel, text, reply)?;
        Ok(Box::pin(async move {
            match answer.await {
                Ok(Err(why)) => Err(why),
                // No answer: the session ended, and its drafts with it.
                Ok(Ok(_)) | Err(_) => Ok(()),
            }
        }))
    }
    fn send_file(
        &self,
        at: DraftKey,
        file: UploadFile,
        policy: &UploadPolicy,
        reply: Option<ReplyTo>,
    ) -> Result<BoxFuture<'static, bool>, SendRefusal> {
        let answer = self.send_file(at.session, at.channel, file, policy, reply)?;
        Ok(Box::pin(async move { !matches!(answer.await, Ok(Err(_))) }))
    }
    fn sending(&self, session: SessionId, message: ClientMessageId) -> Vec<UploadItem> {
        self.sending(session, message)
    }
    fn cancel_send(&self, session: SessionId, message: ClientMessageId) {
        self.cancel_send(session, message);
    }
    fn resend(&self, session: SessionId, message: ClientMessageId) {
        self.resend(session, message);
    }
    fn discard_send(&self, session: SessionId, message: ClientMessageId) {
        self.discard_send(session, message);
    }
}

/// Moves while a sent message uploads.
pub struct UploadRows;

enum Thumb {
    Loading,
    Ready(Arc<RenderImage>),
    /// Not a picture this client decodes, or too large.
    None,
}

/// What the trays show besides the files.
#[derive(Default)]
pub struct UploadBoard {
    thumbs: HashMap<UploadId, (DraftKey, Thumb)>,
    /// The files whose thumbnail is made next, and how many are made now.
    undecoded: VecDeque<(UploadId, UploadData)>,
    decoding: usize,
    /// The refusal shown over a draft's tray.
    notices: HashMap<DraftKey, Text>,
    /// Files whose failure the user dismissed.
    pub dismissed: HashSet<UploadId>,
    /// Redraws the progress; runs only while a file is under way.
    progress: Option<Task<()>>,
    /// A sent message uploaded at the last change.
    messages: bool,
}

/// The one desk: what the trays ask of the app, and what they show.
#[derive(Clone)]
pub struct UploadDesk {
    /// What the app does with the files.
    pub actions: Arc<dyn UploadActions>,
    /// What the trays show besides the files.
    pub board: Entity<UploadBoard>,
    rows: Entity<UploadRows>,
}

impl Global for UploadDesk {}

/// Starts the composers' uploads; before this there are no attach buttons.
pub fn init_uploads(actions: Arc<dyn UploadActions>, cx: &mut App) {
    let rows = cx.new(|_| UploadRows);
    let board = cx.new(|_| UploadBoard::default());
    let weak = board.downgrade();
    let source = Arc::clone(&actions);
    cx.spawn(async move |cx| {
        let mut seen = 0;
        while let Some(now) = source.next_change(seen).await {
            seen = now;
            if weak.update(cx, UploadBoard::moved).is_err() {
                break;
            }
        }
    })
    .detach();
    cx.set_global(UploadDesk {
        actions,
        board,
        rows,
    });
}

impl UploadDesk {
    /// The desk, once uploads were started.
    pub fn get(cx: &App) -> Option<Self> {
        cx.try_global::<Self>().cloned()
    }

    /// Shows `text` over the tray of `at`.
    pub fn refuse(&self, at: DraftKey, text: Text, cx: &mut App) {
        self.board.update(cx, |b, cx| {
            b.notices.insert(at, text);
            cx.notify();
        });
    }

    /// Takes the refusal over the tray of `at` away.
    pub fn clear_notice(&self, at: DraftKey, cx: &mut App) {
        if self.board.read(cx).notices.contains_key(&at) {
            self.board.update(cx, |b, cx| {
                b.notices.remove(&at);
                cx.notify();
            });
        }
    }
}

impl UploadBoard {
    /// The refusal shown over the tray of `at`.
    pub fn notice(&self, at: DraftKey) -> Option<&Text> {
        self.notices.get(&at)
    }

    /// The uploads changed: redraws, and starts or ends the progress timer.
    fn moved(&mut self, cx: &mut Context<Self>) {
        let Some(desk) = UploadDesk::get(cx) else {
            return;
        };
        let running = desk.actions.running();
        self.forget_gone(&desk, cx);
        cx.notify();
        // The last file of a message changes its row once more.
        if running.messages || std::mem::replace(&mut self.messages, running.messages) {
            desk.rows.update(cx, |_, cx| cx.notify());
        }
        if running == Running::default() {
            self.progress = None;
        } else if self.progress.is_none() {
            let timer = cx.background_executor().clone();
            self.progress = Some(cx.spawn(async move |this, cx| {
                loop {
                    timer.timer(PROGRESS_EVERY).await;
                    let running = desk.actions.running();
                    if running.messages {
                        desk.rows.update(cx, |_, cx| cx.notify());
                    }
                    if running.drafts && this.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            }));
        }
    }

    /// Lets go of the thumbnails of files that left their draft.
    fn forget_gone(&mut self, desk: &UploadDesk, cx: &mut Context<Self>) {
        if self.thumbs.is_empty() && self.dismissed.is_empty() {
            return;
        }
        let drafts: HashSet<DraftKey> = self.thumbs.values().map(|(at, _)| *at).collect();
        let kept: HashSet<UploadId> = drafts
            .into_iter()
            .flat_map(|at| desk.actions.draft(at))
            .map(|i| i.id)
            .collect();
        self.dismissed.retain(|id| kept.contains(id));
        self.thumbs.retain(|id, (_, thumb)| {
            let keep = kept.contains(id);
            if !keep && let Thumb::Ready(image) = thumb {
                cx.drop_image(Arc::clone(image), None);
            }
            keep
        });
    }

    /// The thumbnail of `item`, decoded off the UI thread on first use;
    /// `None` until it is there, or for a file that has none.
    pub fn thumb(
        &mut self,
        at: DraftKey,
        item: &UploadItem,
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        if let Some((_, thumb)) = self.thumbs.get(&item.id) {
            return match thumb {
                Thumb::Ready(image) => Some(Arc::clone(image)),
                Thumb::Loading | Thumb::None => None,
            };
        }
        if !has_preview(&item.name) {
            self.thumbs.insert(item.id, (at, Thumb::None));
            return None;
        }
        if !item.data.is_here() {
            // Its upload starts when it is, which draws this again.
            return None;
        }
        self.thumbs.insert(item.id, (at, Thumb::Loading));
        self.undecoded.push_back((item.id, item.data.clone()));
        self.decode_next(cx);
        None
    }

    /// Makes the thumbnails that wait, [`DECODES`] at a time.
    fn decode_next(&mut self, cx: &mut Context<Self>) {
        while self.decoding < DECODES {
            let Some((id, data)) = self.undecoded.pop_front() else {
                return;
            };
            if !self.thumbs.contains_key(&id) {
                // It left its draft while it waited.
                continue;
            }
            self.decoding += 1;
            let image = cx.background_executor().spawn(async move {
                let image = data.preview(THUMB)?;
                Some(Arc::new(RenderImage::new(vec![image.into_frame()])))
            });
            cx.spawn(async move |this, cx| {
                let image = image.await;
                drop(this.update(cx, |b, cx| {
                    if let Some((_, thumb)) = b.thumbs.get_mut(&id) {
                        *thumb = image.map_or(Thumb::None, Thumb::Ready);
                        cx.notify();
                    }
                    b.decoding = b.decoding.saturating_sub(1);
                    b.decode_next(cx);
                }));
            })
            .detach();
        }
    }
}

/// The files at `paths`; one without a file name is left out.
pub fn files_at(paths: impl IntoIterator<Item = PathBuf>) -> Vec<UploadFile> {
    paths.into_iter().filter_map(UploadFile::at).collect()
}

/// Redraws `list` while one of its messages uploads. A list without such a
/// row is left alone.
pub fn follow_rows<T: 'static>(
    list: &Entity<MessageList>,
    cx: &mut Context<T>,
) -> Option<Subscription> {
    let rows = UploadDesk::get(cx)?.rows;
    let list = list.downgrade();
    Some(cx.observe(&rows, move |_, _, cx| {
        drop(list.update(cx, |l, cx| {
            let window = l.window().read(cx);
            let uploads = |r: &owncord_viewmodel::WindowRow| {
                r.row.state != RowState::Delivered && !r.row.attachments.is_empty()
            };
            if window.rows().iter().any(uploads) {
                cx.notify();
            }
        }));
    }))
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use owncord_client::types::ChannelId;
    use owncord_client::uploads::UploadState;

    use super::*;

    /// Ten photos dropped at once: two are decoded at a time, one taken out
    /// while it waits not at all, and every other one in the end.
    #[gpui::test]
    fn thumbnails_are_made_two_at_a_time(cx: &mut TestAppContext) {
        let board = cx.new(|_| UploadBoard::default());
        let at = DraftKey {
            session: SessionId::new(1).unwrap(),
            channel: ChannelId::new(1).unwrap(),
        };
        let item = |n| UploadItem {
            id: UploadId::fake(n),
            name: format!("{n}.png"),
            data: UploadData::Bytes(b"no picture".to_vec().into()),
            state: UploadState::Waiting,
        };
        board.update(cx, |b, cx| {
            for n in 0..10 {
                assert!(b.thumb(at, &item(n), cx).is_none());
                assert!(b.thumb(at, &item(n), cx).is_none(), "drawn again");
            }
            assert_eq!((b.decoding, b.undecoded.len()), (2, 8));
            b.thumbs.remove(&UploadId::fake(5));
        });
        cx.run_until_parked();
        board.update(cx, |b, _| {
            assert_eq!((b.decoding, b.undecoded.len()), (0, 0));
            assert_eq!(b.thumbs.len(), 9);
            assert!(b.thumbs.values().all(|(_, t)| matches!(t, Thumb::None)));
        });
    }
}
