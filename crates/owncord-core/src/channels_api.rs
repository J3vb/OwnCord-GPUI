//! The channel routes a session calls (api.md "PUT/DELETE
//! /api/v1/channels/{id}/nsfw-acknowledgement", "Categories"). The session
//! asks a [`ChannelsSource`]; production calls the server over the pinned
//! transport, tests use the fake server's store.

use std::sync::Arc;

use owncord_proto::payloads::{ChannelKind, WireCategory};
use owncord_proto::{CategoryId, ChannelId};
use owncord_transport::RestCalls;
use serde_json::json;

use crate::api::BoxFuture;
use crate::error::ApiError;
use crate::reply;

/// Cap for every reply body.
const CHANNELS_BODY_CAP: Option<u64> = Some(1024 * 1024);

/// A change of the server's channels by someone who manages them. The
/// session keeps nothing of it: the server tells everybody, the viewer too,
/// with the frames it sends before it answers.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChannelOp {
    /// A new category, after the others.
    CreateCategory {
        /// Its name.
        name: String,
    },
    /// Another name for a category.
    RenameCategory {
        /// The category.
        category: CategoryId,
        /// The new name.
        name: String,
    },
    /// Removes a category; its channels stay, without one.
    DeleteCategory {
        /// The category.
        category: CategoryId,
    },
    /// The order of the categories. The server refuses a list that is not
    /// every category it has.
    OrderCategories {
        /// Every category, in the new order.
        order: Vec<CategoryId>,
    },
    /// Other places for channels, one after the other: a refusal leaves the
    /// rest where they are.
    MoveChannels {
        /// The channels that move.
        places: Vec<ChannelPlace>,
    },
    /// A new channel.
    CreateChannel(NewChannel),
    /// Other settings for a channel.
    EditChannel {
        /// The channel.
        channel: ChannelId,
        /// What changes; the rest stays as it is.
        changes: Box<ChannelChanges>,
    },
    /// Another name or user limit for the viewer's own temporary voice room;
    /// `None` keeps one as it is.
    EditRoom {
        /// The room.
        channel: ChannelId,
        /// Its name.
        name: Option<String>,
        /// Most people in it; 0 for no limit.
        max_users: Option<u32>,
    },
    /// Removes a channel with everything in it.
    DeleteChannel {
        /// The channel.
        channel: ChannelId,
    },
}

/// A channel to make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewChannel {
    /// Its name.
    pub name: String,
    /// Its type.
    pub kind: ChannelKind,
    /// Its topic; empty for none.
    pub topic: String,
    /// Its category.
    pub category: Option<CategoryId>,
    /// Its sort position.
    pub position: i64,
}

/// The settings of a channel that change; `None` keeps one as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelChanges {
    /// Its name.
    pub name: Option<String>,
    /// Its topic; empty for none.
    pub topic: Option<String>,
    /// Its category.
    pub category: ChannelCategory,
    /// The least seconds between two messages of one member; 0 is off.
    pub slow_mode: Option<u32>,
    /// Whether it is age-restricted.
    pub nsfw: Option<bool>,
    /// Most people in a voice channel; 0 for no limit.
    pub max_users: Option<u32>,
    /// Most cameras and shared screens in a voice channel; 0 for no limit.
    pub max_video: Option<u32>,
    /// A voice channel's chat: on, off, or `Some(None)` as the server's
    /// switch says.
    pub text_chat: Option<Option<bool>>,
    /// The password of a voice channel; an empty one removes it.
    pub password: Option<ChannelPassword>,
    /// Whether joining a voice channel makes a room of one's own.
    pub join_to_create: Option<bool>,
}

/// A password for a voice channel. `Debug` does not show it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ChannelPassword(String);

impl ChannelPassword {
    /// The password `text`; empty for none.
    pub fn new(text: String) -> Self {
        Self(text)
    }
}

impl std::fmt::Debug for ChannelPassword {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() {
            "none"
        } else {
            "[hidden]"
        })
    }
}

impl ChannelChanges {
    /// The fields of the edit route. Join to create has a route of its own.
    fn body(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut body = serde_json::Map::new();
        let mut put = |key: &str, value: Option<serde_json::Value>| {
            if let Some(value) = value {
                body.insert(key.to_owned(), value);
            }
        };
        put("name", self.name.as_ref().map(|v| json!(v)));
        put("topic", self.topic.as_ref().map(|v| json!(v)));
        put("category_id", self.category.id().map(|v| json!(v)));
        put("slow_mode", self.slow_mode.map(|v| json!(v)));
        put("nsfw", self.nsfw.map(|v| json!(v)));
        put("voice_max_users", self.max_users.map(|v| json!(v)));
        put("voice_max_video", self.max_video.map(|v| json!(v)));
        let chat = self.text_chat.map(|v| match v {
            Some(true) => "on",
            Some(false) => "off",
            None => "",
        });
        put("text_chat", chat.map(|v| json!(v)));
        put("password", self.password.as_ref().map(|v| json!(v.0)));
        body
    }
}

/// Puts one more field in a JSON object.
fn add(body: &mut serde_json::Value, key: &str, value: serde_json::Value) {
    if let Some(fields) = body.as_object_mut() {
        fields.insert(key.to_owned(), value);
    }
}

/// The type as the server reads it.
fn kind_name(kind: ChannelKind) -> &'static str {
    match kind {
        ChannelKind::Text | ChannelKind::Unknown => "text",
        ChannelKind::Voice => "voice",
        ChannelKind::Announcement => "announcement",
        ChannelKind::Forum => "forum",
    }
}

/// Where a channel goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelPlace {
    /// The channel.
    pub channel: ChannelId,
    /// Its new sort position.
    pub position: i64,
    /// Its new category.
    pub category: ChannelCategory,
}

/// The category a moved channel gets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChannelCategory {
    /// The one it has.
    #[default]
    Same,
    /// None.
    None,
    /// This one.
    Is(CategoryId),
}

impl ChannelCategory {
    /// The new category as the server reads it: 0 for none.
    fn id(self) -> Option<i64> {
        match self {
            Self::Same => None,
            Self::None => Some(0),
            Self::Is(id) => Some(id.get()),
        }
    }
}

/// Where the management routes are.
const MANAGE: &str = "/api/v1/moderation/channels";

/// The channel routes.
pub trait ChannelsSource: Send + Sync + 'static {
    /// The viewer agrees to view age-restricted `channel`, or takes that
    /// back. The server keeps it for the account; repeating either is fine.
    fn set_age_consent(
        &self,
        channel: ChannelId,
        agreed: bool,
    ) -> BoxFuture<'static, Result<(), ApiError>>;

    /// Changes the server's channels.
    fn manage(&self, op: ChannelOp) -> BoxFuture<'static, Result<(), ApiError>>;

    /// Every category, for a viewer who manages the channels.
    fn categories(&self) -> BoxFuture<'static, Result<Vec<WireCategory>, ApiError>>;
}

/// A session without the channel routes: every call is
/// [`ApiError::Unavailable`].
#[derive(Debug, Clone, Copy, Default)]
pub struct NoChannels;

impl ChannelsSource for NoChannels {
    fn set_age_consent(
        &self,
        _channel: ChannelId,
        _agreed: bool,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn manage(&self, _op: ChannelOp) -> BoxFuture<'static, Result<(), ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }

    fn categories(&self) -> BoxFuture<'static, Result<Vec<WireCategory>, ApiError>> {
        Box::pin(async { Err(ApiError::Unavailable) })
    }
}

/// The channel routes over the pinned transport.
#[derive(Debug, Clone)]
pub struct RestChannels {
    calls: RestCalls,
    /// Held while channels move, so a second move is not overtaken.
    moving: Arc<tokio::sync::Mutex<()>>,
}

impl RestChannels {
    /// The channel routes, called with `calls`.
    pub fn new(calls: RestCalls) -> Self {
        Self {
            calls,
            moving: Arc::default(),
        }
    }

    async fn change(self, op: ChannelOp) -> Result<(), ApiError> {
        let (calls, cap) = (&self.calls, CHANNELS_BODY_CAP);
        match op {
            ChannelOp::CreateCategory { name } => {
                let path = format!("{MANAGE}/categories");
                calls.post(path, json!({ "name": name }), cap).await?;
            }
            ChannelOp::RenameCategory { category, name } => {
                let path = format!("{MANAGE}/categories/{category}");
                calls.patch(path, json!({ "name": name }), cap).await?;
            }
            ChannelOp::DeleteCategory { category } => {
                let path = format!("{MANAGE}/categories/{category}");
                calls.delete(path, cap).await?;
            }
            ChannelOp::OrderCategories { order } => {
                let ids: Vec<i64> = order.iter().map(|c| c.get()).collect();
                let path = format!("{MANAGE}/categories/order");
                calls.put(path, json!({ "ids": ids }), cap).await?;
            }
            ChannelOp::CreateChannel(new) => {
                let mut body = json!({
                    "name": new.name,
                    "type": kind_name(new.kind),
                    "category_id": new.category.map_or(0, CategoryId::get),
                    "position": new.position,
                });
                if !new.topic.is_empty() {
                    add(&mut body, "topic", json!(new.topic));
                }
                calls.post(MANAGE, body, cap).await?;
            }
            ChannelOp::EditChannel { channel, changes } => {
                let path = format!("{MANAGE}/{channel}");
                let body = changes.body();
                if !body.is_empty() {
                    calls.patch(&path, body, cap).await?;
                }
                if let Some(on) = changes.join_to_create {
                    let path = format!("{path}/join-to-create");
                    calls.put(path, json!({ "enabled": on }), cap).await?;
                }
            }
            ChannelOp::EditRoom {
                channel,
                name,
                max_users,
            } => {
                let path = format!("/api/v1/channels/{channel}/room");
                let changes = ChannelChanges {
                    name,
                    max_users,
                    ..ChannelChanges::default()
                };
                calls.patch(path, changes.body(), cap).await?;
            }
            ChannelOp::DeleteChannel { channel } => {
                calls.delete(format!("{MANAGE}/{channel}"), cap).await?;
            }
            ChannelOp::MoveChannels { places } => {
                let _turn = self.moving.lock().await;
                for place in places {
                    let path = format!("{MANAGE}/{}", place.channel);
                    let mut body = json!({ "position": place.position });
                    if let Some(id) = place.category.id() {
                        add(&mut body, "category_id", json!(id));
                    }
                    calls.patch(path, body, cap).await?;
                }
            }
        }
        Ok(())
    }
}

impl ChannelsSource for RestChannels {
    fn set_age_consent(
        &self,
        channel: ChannelId,
        agreed: bool,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        let path = format!("/api/v1/channels/{channel}/nsfw-acknowledgement");
        if agreed {
            // The route takes no fields.
            reply::done(self.calls.put(path, json!({}), CHANNELS_BODY_CAP))
        } else {
            reply::done(self.calls.delete(path, CHANNELS_BODY_CAP))
        }
    }

    fn manage(&self, op: ChannelOp) -> BoxFuture<'static, Result<(), ApiError>> {
        Box::pin(self.clone().change(op))
    }

    fn categories(&self) -> BoxFuture<'static, Result<Vec<WireCategory>, ApiError>> {
        let sent = (self.calls).get(format!("{MANAGE}/categories"), CHANNELS_BODY_CAP);
        reply::answer(sent, |body| reply::read("categories", body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only what changed is sent, "none" is not the same as "unchanged",
    /// and a password is in no log.
    #[test]
    fn an_edit_sends_what_changed() {
        let none = ChannelChanges::default();
        assert!(none.body().is_empty());
        let some = ChannelChanges {
            topic: Some(String::new()),
            category: ChannelCategory::None,
            text_chat: Some(None),
            password: Some(ChannelPassword::new("secret".into())),
            join_to_create: Some(true),
            ..none
        };
        let want = json!({
            "topic": "", "category_id": 0, "text_chat": "", "password": "secret"
        });
        assert_eq!(json!(some.body()), want);
        assert!(!format!("{some:?}").contains("secret"));
    }
}
