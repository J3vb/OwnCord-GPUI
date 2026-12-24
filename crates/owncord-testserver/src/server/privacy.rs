//! The DM privacy switches and the block list, with their routes.

use std::sync::Arc;

use owncord_core::connection::BoxFuture;
use owncord_core::{ApiError, DmPrivacy, PrivacySource};
use owncord_proto::UserId;

use super::{FakeServer, State};

impl FakeServer {
    /// The privacy routes (`/users/me/privacy`, `/blocks`) over the
    /// server's one-seat store.
    pub fn privacy(&self) -> Arc<dyn PrivacySource> {
        Arc::new(FakePrivacy {
            server: self.clone(),
        })
    }

    /// Refuses the next privacy call (any of the four) with `status` and
    /// error `code`.
    pub fn fail_next_privacy(&self, status: u16, code: Option<owncord_proto::RestErrorCode>) {
        self.lock().privacy_failures.push_back((status, code));
    }

    /// The stored DM switches.
    pub fn stored_dm_privacy(&self) -> DmPrivacy {
        self.lock().dm_privacy
    }

    /// Replaces the blocked users.
    pub fn set_blocked(&self, users: &[UserId]) {
        self.lock().blocked = users.iter().map(|u| u.get()).collect();
    }

    /// Parks the next `times` block list reads after the server took their
    /// snapshot, until [`FakeServer::release_block_reads`].
    pub fn hold_next_block_reads(&self, times: u32) {
        self.lock().block_hold = times;
        self.inner.block_gate.send_replace(true);
    }

    /// How many block list reads wait on the hold now.
    pub fn block_reads_waiting(&self) -> u32 {
        self.lock().block_parked
    }

    /// Lets the parked block list reads answer (with their old snapshots).
    pub fn release_block_reads(&self) {
        self.inner.block_gate.send_replace(false);
    }

    /// The blocked users, in list order.
    pub fn blocked(&self) -> Vec<UserId> {
        self.lock()
            .blocked
            .iter()
            .filter_map(|&u| UserId::new(u))
            .collect()
    }

    /// Every privacy call the store answered (not the refused ones), as
    /// `METHOD path`.
    pub fn privacy_calls(&self) -> Vec<String> {
        self.lock().privacy_calls.clone()
    }
}

struct FakePrivacy {
    server: FakeServer,
}

impl FakePrivacy {
    /// Runs `f` on the state unless a refusal is queued.
    fn call<T: Send + 'static>(
        &self,
        what: String,
        f: impl FnOnce(&mut State) -> T + Send + 'static,
    ) -> BoxFuture<'static, Result<T, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let mut st = server.lock();
            if let Some((status, api_code)) = st.privacy_failures.pop_front() {
                return Err(ApiError::Transport(
                    owncord_transport::TransportError::Http { status, api_code },
                ));
            }
            st.privacy_calls.push(what);
            Ok(f(&mut st))
        })
    }
}

impl PrivacySource for FakePrivacy {
    fn get_dm_privacy(&self) -> BoxFuture<'static, Result<DmPrivacy, ApiError>> {
        self.call("GET /api/v1/users/me/privacy".into(), |st| st.dm_privacy)
    }

    fn set_dm_privacy(&self, value: DmPrivacy) -> BoxFuture<'static, Result<DmPrivacy, ApiError>> {
        self.call("PUT /api/v1/users/me/privacy".into(), move |st| {
            st.dm_privacy = value;
            st.dm_privacy
        })
    }

    fn list_blocks(&self) -> BoxFuture<'static, Result<Vec<UserId>, ApiError>> {
        let server = self.server.clone();
        let read = self.call("GET /api/v1/blocks".into(), |st| {
            let parked = st.block_hold > 0;
            if parked {
                st.block_hold -= 1;
                st.block_parked += 1;
            }
            let list = st.blocked.iter().filter_map(|&u| UserId::new(u)).collect();
            (list, parked)
        });
        Box::pin(async move {
            let (list, parked) = read.await?;
            if parked {
                let mut gate = server.inner.block_gate.subscribe();
                let _ = gate.wait_for(|held| !*held).await;
                server.lock().block_parked -= 1;
            }
            Ok(list)
        })
    }

    fn block(&self, user: UserId) -> BoxFuture<'static, Result<(), ApiError>> {
        self.call(format!("PUT /api/v1/blocks/{user}"), move |st| {
            if !st.blocked.contains(&user.get()) {
                st.blocked.push(user.get());
            }
        })
    }

    fn unblock(&self, user: UserId) -> BoxFuture<'static, Result<(), ApiError>> {
        self.call(format!("DELETE /api/v1/blocks/{user}"), move |st| {
            st.blocked.retain(|&u| u != user.get());
        })
    }
}
