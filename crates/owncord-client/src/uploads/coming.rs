//! The bytes of a file that took its place in a draft before they were here: a
//! picture another program is still handing over (D-588).

use tokio::sync::watch;

use super::UploadData;

/// Where the bytes come in. Dropped without them, the file cannot be read.
#[derive(Debug)]
pub struct Arrival(watch::Sender<Option<UploadData>>);

impl Arrival {
    /// The bytes are here.
    pub fn bring(self, data: UploadData) {
        self.0.send_replace(Some(data));
    }

    /// Waits for `bytes` and brings them. Drops `bytes` when nobody waits for
    /// them any more: the file was removed, or no draft took it.
    pub async fn bring_from(self, bytes: impl Future<Output = Option<UploadData>>) {
        // Cancel safety: the bytes are of no use to anybody then.
        let data = tokio::select! {
            biased;
            () = self.0.closed() => None,
            data = bytes => data,
        };
        if let Some(data) = data {
            self.bring(data);
        }
    }
}

/// Bytes that are on their way.
#[derive(Debug, Clone)]
pub struct Coming(watch::Receiver<Option<UploadData>>);

impl Coming {
    /// Bytes to wait for, and where to bring them.
    pub fn new() -> (Arrival, Self) {
        let (arrival, coming) = watch::channel(None);
        (Arrival(arrival), Self(coming))
    }

    /// What was brought, if it is here.
    pub(super) fn here(&self) -> Option<UploadData> {
        self.0.borrow().clone()
    }

    /// Waits for what is brought; `None` when that will not happen.
    pub(super) async fn arrived(&self) -> Option<UploadData> {
        let mut coming = self.0.clone();
        let data = coming.wait_for(Option::is_some).await.ok()?;
        data.clone()
    }
}

impl PartialEq for Coming {
    /// The same bytes on their way, not equal ones.
    fn eq(&self, other: &Self) -> bool {
        self.0.same_channel(&other.0)
    }
}

impl Eq for Coming {}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use std::sync::Arc;

    use super::super::UploadFailure;
    use super::*;

    #[tokio::test]
    async fn an_upload_waits_for_bytes_on_their_way() {
        let (arrival, coming) = Coming::new();
        let data = UploadData::Coming(coming);
        assert!(!data.is_here() && data.known_size().is_none());
        let (body, ()) = tokio::join!(data.open(), async {
            tokio::task::yield_now().await;
            arrival.bring(UploadData::Bytes(Arc::from(&b"abc"[..])));
        });
        assert_eq!(body.unwrap().size(), 3);
        assert!(data.is_here() && data.known_size() == Some(3));
        assert!(data.open().await.is_ok(), "a second attempt has them too");
    }

    #[tokio::test]
    async fn bytes_that_never_come_are_not_asked_for_again() {
        let (arrival, coming) = Coming::new();
        let data = UploadData::Coming(coming);
        drop(arrival);
        let why = data.open().await.unwrap_err();
        assert_eq!(why, UploadFailure::NeverCame);
        assert!(!why.can_retry());
    }
}
