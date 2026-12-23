//! The profile routes a session calls (api.md "PATCH /api/v1/users/me" and
//! "GET/PUT /api/v1/users/me/notes/{userId}"). The session asks a [`ProfileSource`]; production calls the server over the
//! pinned transport, tests use the fake server's store. The server answers
//! with the updated user and broadcasts `user_update`, which the session
//! applies to the member row, so the reply body is not read.

use std::sync::Arc;

use owncord_proto::UserId;
use owncord_transport::Transport;
use secrecy::SecretString;

use crate::connection::BoxFuture;
use crate::error::ApiError;

/// Cap for the reply body (the updated user object).
const PROFILE_BODY_CAP: u64 = 64 * 1024;

/// The profile fields a save changes. `None` leaves a field as it is; an
/// empty string clears it. Text here is already checked and normalised
/// (`owncord_text::profile_input`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileChanges {
    /// The nickname (1 to 32 characters, or empty to fall back to the
    /// username).
    pub display_name: Option<String>,
    /// The about text (at most 300 characters).
    pub about: Option<String>,
    /// The banner colour (`#rgb` or `#rrggbb`).
    pub banner_color: Option<String>,
}

impl ProfileChanges {
    /// Whether nothing would be sent.
    pub fn is_empty(&self) -> bool {
        self.display_name.is_none() && self.about.is_none() && self.banner_color.is_none()
    }
}

/// One profile save: the changes and the signed-in user's own username. The
/// server requires the field, and resending the current one is not a
/// rename; this client never renames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileEdit {
    /// The signed-in user's current username, unchanged.
    pub username: String,
    /// What to change.
    pub changes: ProfileChanges,
}

impl ProfileEdit {
    /// The request body: an omitted field stays as it is on the server.
    fn body(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut body = serde_json::Map::new();
        body.insert("username".into(), self.username.clone().into());
        for (key, value) in [
            ("display_name", &self.changes.display_name),
            ("about", &self.changes.about),
            ("banner_color", &self.changes.banner_color),
        ] {
            if let Some(v) = value {
                body.insert(key.into(), v.clone().into());
            }
        }
        body
    }
}

/// Cap for a note's reply body.
const NOTE_BODY_CAP: u64 = 16 * 1024;

/// The most characters of a note ([`ProfileSource::set_note`]).
pub const MAX_NOTE_CHARS: usize = 256;

/// Reads `{"user_id": .., "note": ".."}`.
fn note_from_body(body: &[u8]) -> Result<String, ApiError> {
    let v: serde_json::Value = serde_json::from_slice(body).map_err(|_| ApiError::BadReply)?;
    v.get("note")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or(ApiError::BadReply)
}

/// The profile routes.
pub trait ProfileSource: Send + Sync + 'static {
    /// `PATCH /api/v1/users/me`: saves `edit`. All or nothing; the server
    /// confirms with `user_update`. A refusal is [`ApiError::Transport`]
    /// with its HTTP status and code (400, 403 `TIMED_OUT`, 429).
    fn update_profile(&self, edit: ProfileEdit) -> BoxFuture<'static, Result<(), ApiError>>;

    /// `GET /api/v1/users/me/notes/{userId}`: the signed-in user's own note
    /// about `user`, empty when there is none. Nobody else can read it.
    fn note(&self, user: UserId) -> BoxFuture<'static, Result<String, ApiError>>;

    /// `PUT /api/v1/users/me/notes/{userId}`: replaces that note and answers
    /// the stored one. An empty text deletes it.
    fn set_note(&self, user: UserId, text: String) -> BoxFuture<'static, Result<String, ApiError>>;
}

/// A session without the profile route: every call is
/// [`ApiError::Unavailable`].
#[derive(Debug, Clone, Copy, Default)]
pub struct NoProfile;

impl ProfileSource for NoProfile {
    fn update_profile(&self, _edit: ProfileEdit) -> BoxFuture<'static, Result<(), ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn note(&self, _user: UserId) -> BoxFuture<'static, Result<String, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn set_note(
        &self,
        _user: UserId,
        _text: String,
    ) -> BoxFuture<'static, Result<String, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }
}

/// The profile route over the pinned transport.
#[derive(Clone)]
pub struct RestProfile {
    transport: Arc<Transport>,
    token: SecretString,
}

impl std::fmt::Debug for RestProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestProfile").finish_non_exhaustive()
    }
}

impl RestProfile {
    /// The profile route of the server of `transport`, authorised by
    /// `token`.
    pub fn new(transport: Arc<Transport>, token: SecretString) -> Self {
        Self { transport, token }
    }
}

impl ProfileSource for RestProfile {
    fn update_profile(&self, edit: ProfileEdit) -> BoxFuture<'static, Result<(), ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            this.transport
                .patch_json(
                    "/api/v1/users/me",
                    &edit.body(),
                    Some(&this.token),
                    Some(PROFILE_BODY_CAP),
                )
                .await?;
            Ok(())
        })
    }

    fn note(&self, user: UserId) -> BoxFuture<'static, Result<String, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let path = format!("/api/v1/users/me/notes/{user}");
            let body = this
                .transport
                .get(&path, Some(&this.token), Some(NOTE_BODY_CAP))
                .await?;
            note_from_body(&body)
        })
    }

    fn set_note(&self, user: UserId, text: String) -> BoxFuture<'static, Result<String, ApiError>> {
        let this = self.clone();
        Box::pin(async move {
            let path = format!("/api/v1/users/me/notes/{user}");
            let body = serde_json::json!({ "note": text });
            let body = this
                .transport
                .put_json(&path, &body, Some(&this.token), Some(NOTE_BODY_CAP))
                .await?;
            note_from_body(&body)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_reply_needs_its_text() {
        let ok = note_from_body(br#"{"user_id":7,"note":"met at the meetup"}"#);
        assert_eq!(ok.unwrap(), "met at the meetup");
        for bad in [&br#"{"user_id":7}"#[..], br#"{"note":null}"#, b"no"] {
            assert!(matches!(note_from_body(bad), Err(ApiError::BadReply)));
        }
    }

    #[test]
    fn omitted_fields_are_left_out_and_cleared_ones_are_sent_empty() {
        let edit = ProfileEdit {
            username: "ann".into(),
            changes: ProfileChanges {
                display_name: Some("Ann L".into()),
                about: Some(String::new()),
                banner_color: None,
            },
        };
        assert_eq!(
            serde_json::Value::Object(edit.body()),
            serde_json::json!({"username": "ann", "display_name": "Ann L", "about": ""})
        );
    }
}
