//! The invite links of a server (OwnCord `docs/api.md` "Invites"), for those
//! who may manage them.
//!
//! The calls hold the transport and token their session had when they were
//! made, as [`crate::moderation`]'s; a refusal means the same there.

use std::sync::Arc;

use owncord_proto::payloads::Timestamp;
use owncord_text::deep_link::{DeepLink, InviteCode, LinkCert, LinkHost};
use owncord_transport::Transport;
use secrecy::SecretString;
use serde::Deserialize;
use serde_json::json;

use crate::moderation::{Moderation, ModerationError, decode};

const INVITES: &str = "/api/v1/invites";

/// An invite that was not revoked.
#[derive(Clone, PartialEq, Eq)]
pub struct Invite {
    /// Its id.
    pub id: i64,
    /// Its code: whoever has it can make an account.
    pub code: InviteCode,
    /// The link to hand out.
    pub link: String,
    /// Who made it, by the name they sign in with; empty when the server
    /// does not say (an answer to [`InviteCall::Create`], an erased account).
    pub made_by: String,
    /// When it was made.
    pub made_at: Option<Timestamp>,
    /// How often it was used.
    pub uses: u32,
    /// How often it can be used; `None` for no limit.
    pub max_uses: Option<u32>,
    /// When it stops working; `None` for never.
    pub expires_at: Option<Timestamp>,
}

impl std::fmt::Debug for Invite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Invite")
            .field("id", &self.id)
            .field("uses", &self.uses)
            .field("max_uses", &self.max_uses)
            .finish_non_exhaustive()
    }
}

/// One call of the invite routes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InviteCall {
    /// Every invite, but for the revoked ones.
    List,
    /// A new one; the answer is that one.
    Create {
        /// The hours it works; 0 for good.
        hours: u32,
        /// How often it can be used; 0 for no limit.
        max_uses: u32,
    },
    /// Ends an invite; the answer is empty.
    Revoke {
        /// Its id.
        id: i64,
        /// Its code, for a server that revokes by code only.
        code: InviteCode,
    },
}

/// An invite as the server writes it.
#[derive(Clone, Deserialize)]
struct Row {
    id: i64,
    code: String,
    #[serde(default)]
    max_uses: Option<u32>,
    #[serde(default)]
    uses: u32,
    #[serde(default)]
    expires_at: Option<Timestamp>,
    #[serde(default)]
    revoked: bool,
    #[serde(default)]
    created_at: Option<Timestamp>,
    #[serde(default)]
    creator_username: String,
}

/// The calls over a session's transport and token.
#[derive(Debug)]
pub struct Invites {
    rest: Moderation,
    transport: Arc<Transport>,
}

impl Invites {
    /// The calls of the account `token` signs in.
    #[must_use]
    pub fn new(transport: Arc<Transport>, token: SecretString) -> Self {
        Self {
            rest: Moderation::new(Arc::clone(&transport), token),
            transport,
        }
    }

    /// `row` with its link, which says which certificate this app trusts.
    fn invite(&self, row: Row) -> Option<Invite> {
        let code = InviteCode::new(&row.code)?;
        let link = DeepLink::Invite {
            code: code.clone(),
            host: LinkHost::new(self.transport.addr().key().as_str()),
            cert: (self.transport.trusted_cert()).and_then(|c| LinkCert::new(&c)),
        };
        Some(Invite {
            id: row.id,
            link: link.format_shared(),
            code,
            made_by: row.creator_username,
            made_at: row.created_at,
            uses: row.uses,
            max_uses: row.max_uses.filter(|n| *n > 0),
            expires_at: row.expires_at,
        })
    }

    /// Makes `call`.
    ///
    /// # Errors
    ///
    /// [`ModerationError`].
    pub async fn run(&self, call: InviteCall) -> Result<Vec<Invite>, ModerationError> {
        match call {
            InviteCall::List => {
                let rows: Vec<Row> = self.rest.list("invites", INVITES).await?;
                let live = rows.into_iter().filter(|r| !r.revoked);
                Ok(live.filter_map(|r| self.invite(r)).collect())
            }
            InviteCall::Create { hours, max_uses } => {
                let body = json!({ "expires_in_hours": hours, "max_uses": max_uses });
                let made = self.rest.post(INVITES, &body).await?;
                let made = decode("invite", &made).and_then(|r| self.invite(r));
                made.map(|i| vec![i]).ok_or(ModerationError::Unconfirmed)
            }
            InviteCall::Revoke { id, code } => {
                let by_id = self.rest.delete(&format!("{INVITES}/id/{id}")).await;
                match by_id {
                    // A server from before that route, or it is gone.
                    Err(ModerationError::Gone | ModerationError::Failed) => {
                        let path = format!("{INVITES}/{}", code.as_str());
                        self.rest.delete(&path).await?;
                    }
                    other => other?,
                }
                Ok(Vec::new())
            }
        }
    }
}
