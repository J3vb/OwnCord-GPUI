//! A PC without a password store.

use std::sync::Arc;

use owncord_persist::AppPaths;
use owncord_proto::{SessionId, UserId};
use owncord_transport::PinStore;

use crate::client::ClientHandle;
use crate::flow::{Live, SignInFlow, SignInSteps, SignIns};
use crate::profiles::ProfileStore;

/// The sign-in steps of the app on a PC without a password store; the user
/// can choose files under `paths`.
pub async fn steps_without_store(paths: AppPaths) -> Arc<dyn SignInSteps> {
    Arc::new(SignInFlow::over(Arc::new(PinStore::new(None)), Some(paths), None).await)
}

/// The sign-ins of `client` over [`steps_without_store`].
pub async fn sign_ins_without_store(client: &ClientHandle, paths: AppPaths) -> SignIns {
    let steps = steps_without_store(paths).await;
    SignIns::with_steps(client.clone(), steps, Arc::new(ProfileStore::new(None)))
}

/// Notes that `session` signed in as `user` at the saved server `key`.
pub fn signed_in_as(client: &ClientHandle, session: SessionId, key: &str, user: UserId) {
    let live = Live {
        key: key.to_owned(),
        user: Some(user),
    };
    client.note_sign_in(session, live);
}
