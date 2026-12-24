//! The profile and note routes, with the server's rules for profile text.

use std::sync::Arc;

use owncord_core::connection::BoxFuture;
use owncord_core::{ApiError, ProfileEdit, ProfileSource};
use owncord_proto::UserId;
use serde_json::{Value, json};

use super::{FakeServer, State};

impl FakeServer {
    /// The profile route (`PATCH /api/v1/users/me`): checks the body as the
    /// server does, stores it and broadcasts the user's full `user_update`.
    pub fn profile(&self) -> Arc<dyn ProfileSource> {
        Arc::new(FakeProfile {
            server: self.clone(),
        })
    }

    /// Refuses the next profile save with `status` and error `code`.
    pub fn fail_next_profile(&self, status: u16, code: Option<owncord_proto::RestErrorCode>) {
        self.lock().profile_failures.push_back((status, code));
    }

    /// The viewer's stored note about `user`, empty for none.
    pub fn stored_note(&self, user: i64) -> String {
        self.lock().notes.get(&user).cloned().unwrap_or_default()
    }

    /// Refuses the next note call with `status`.
    pub fn fail_next_note(&self, status: u16) {
        self.lock().note_failures.push_back(status);
    }

    /// The body of every accepted profile save so far.
    pub fn profile_saves(&self) -> Vec<Value> {
        self.lock().profile_saves.clone()
    }
}

struct FakeProfile {
    server: FakeServer,
}

/// The server's rules for the profile text (api.md `PATCH /users/me`).
fn profile_text_ok(body: &Value) -> bool {
    let collapsed = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let name_ok = match body.get("display_name") {
        None => true,
        Some(v) => v
            .as_str()
            .is_some_and(|s| collapsed(s).chars().count() <= 32),
    };
    let about_ok = match body.get("about") {
        None => true,
        Some(v) => v.as_str().is_some_and(|s| s.chars().count() <= 300),
    };
    let color_ok = match body.get("banner_color") {
        None => true,
        Some(v) => v.as_str().is_some_and(|s| {
            s.is_empty()
                || s.strip_prefix('#').is_some_and(|d| {
                    matches!(d.len(), 3 | 6) && d.bytes().all(|b| b.is_ascii_hexdigit())
                })
        }),
    };
    name_ok && about_ok && color_ok
}

impl ProfileSource for FakeProfile {
    fn update_profile(&self, edit: ProfileEdit) -> BoxFuture<'static, Result<(), ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let http = |status, api_code| {
                ApiError::Transport(owncord_transport::TransportError::Http { status, api_code })
            };
            let mut body = serde_json::Map::new();
            body.insert("username".into(), json!(edit.username));
            for (key, v) in [
                ("display_name", &edit.changes.display_name),
                ("about", &edit.changes.about),
                ("banner_color", &edit.changes.banner_color),
            ] {
                if let Some(v) = v {
                    body.insert(key.into(), json!(v));
                }
            }
            let body = Value::Object(body);
            let mut st = server.lock();
            if let Some((status, code)) = st.profile_failures.pop_front() {
                return Err(http(status, code));
            }
            let Some(user) = st
                .accounts
                .values()
                .find(|a| a.name == edit.username)
                .map(|a| a.id)
            else {
                // Another username is a rename, which needs a login session.
                return Err(http(400, None));
            };
            if !profile_text_ok(&body) {
                return Err(http(400, None));
            }
            let held = st.profiles.entry(user).or_insert_with(|| json!({}));
            for key in ["display_name", "about", "banner_color"] {
                if let Some(v) = body.get(key) {
                    held[key] = if v == "" {
                        Value::Null
                    } else if key == "banner_color" {
                        json!(v.as_str().unwrap_or_default().to_ascii_lowercase())
                    } else {
                        v.clone()
                    };
                }
            }
            let held = held.clone();
            st.profile_saves.push(body);
            st.broadcast(
                "user_update",
                json!({
                    "user_id": user, "username": edit.username, "avatar": null,
                    "display_name": held.get("display_name").cloned().unwrap_or(Value::Null),
                    "about": held.get("about").cloned().unwrap_or(Value::Null),
                    "banner": null,
                    "banner_color": held.get("banner_color").cloned().unwrap_or(Value::Null),
                }),
                None,
            );
            drop(st);
            server.touched();
            Ok(())
        })
    }

    fn note(&self, user: UserId) -> BoxFuture<'static, Result<String, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let mut st = server.lock();
            refuse_note(&mut st)?;
            Ok(st.notes.get(&user.get()).cloned().unwrap_or_default())
        })
    }

    fn set_note(&self, user: UserId, text: String) -> BoxFuture<'static, Result<String, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let mut st = server.lock();
            refuse_note(&mut st)?;
            let text = text.trim().to_owned();
            if text.chars().count() > 256 {
                return Err(ApiError::Transport(
                    owncord_transport::TransportError::Http {
                        status: 400,
                        api_code: None,
                    },
                ));
            }
            if text.is_empty() {
                st.notes.remove(&user.get());
            } else {
                st.notes.insert(user.get(), text.clone());
            }
            Ok(text)
        })
    }
}

/// The refusal queued with `fail_next_note`, if any.
fn refuse_note(st: &mut State) -> Result<(), ApiError> {
    match st.note_failures.pop_front() {
        Some(status) => Err(ApiError::Transport(
            owncord_transport::TransportError::Http {
                status,
                api_code: None,
            },
        )),
        None => Ok(()),
    }
}
