//! How a saved server is doing, asked without a sign-in.

use std::cmp::Ordering;

use owncord_proto::payloads::{HealthReply, ServerInfo};
use owncord_proto::{PROTOCOL_EPOCH, decode_json};
use owncord_transport::TransportError;

use super::{ServerHealth, SignInFlow};

impl SignInFlow {
    /// Asks the server at `address` how it is, timing the answer. No token
    /// is sent; an unpinned certificate is not offered for trust here. With
    /// what the server says about itself, when it answered that too.
    pub async fn health(&self, address: &str) -> (ServerHealth, Option<ServerInfo>) {
        let Ok(target) = self.target(address) else {
            return (ServerHealth::Unreachable, None);
        };
        let started = std::time::Instant::now();
        let health = match target
            .transport
            .get("/api/v1/health", None, Some(4096))
            .await
        {
            Ok(body) => match std::str::from_utf8(&body)
                .ok()
                .and_then(|text| decode_json::<HealthReply>("health", text).ok())
            {
                None => ServerHealth::Unreachable,
                Some(reply) if reply.status == "ok" => {
                    let latency = started.elapsed();
                    // Advisory: the refusal at the WebSocket is what counts.
                    let info = self.server_info(&target).await.ok();
                    let epoch = info.as_ref().and_then(|i| i.protocol_epoch);
                    let up = ServerHealth::Up {
                        online: reply.online_users,
                        latency,
                    };
                    return (needs_update(epoch).unwrap_or(up), info);
                }
                Some(_) => ServerHealth::Degraded,
            },
            Err(TransportError::Http { status: 503, .. }) => ServerHealth::Degraded,
            Err(TransportError::PinRejected(_)) => ServerHealth::Untrusted,
            Err(_) => ServerHealth::Unreachable,
        };
        (health, None)
    }
}

/// Which side is too old, from the epoch the server says it speaks. Servers
/// that do not say it pass.
pub(crate) fn needs_update(server: Option<u32>) -> Option<ServerHealth> {
    match server?.cmp(&PROTOCOL_EPOCH) {
        Ordering::Greater => Some(ServerHealth::NeedsAppUpdate),
        Ordering::Less => Some(ServerHealth::NeedsServerUpdate),
        Ordering::Equal => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_server_says_which_side_is_too_old() {
        assert_eq!(needs_update(None), None);
        assert_eq!(needs_update(Some(PROTOCOL_EPOCH)), None);
        let older = needs_update(Some(PROTOCOL_EPOCH - 1));
        assert_eq!(older, Some(ServerHealth::NeedsServerUpdate));
        let newer = needs_update(Some(PROTOCOL_EPOCH + 1));
        assert_eq!(newer, Some(ServerHealth::NeedsAppUpdate));
    }
}
