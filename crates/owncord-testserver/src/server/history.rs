//! History reads over the stored messages: pages, pins, around one message,
//! reaction users and threads.

use std::sync::Arc;

use owncord_core::connection::BoxFuture;
use owncord_core::{ApiError, HistoryQuery, HistorySource};
use owncord_proto::payloads::{AroundPage, MessagePage};
use owncord_proto::{ChannelId, MessageId};
use serde_json::{Value, json};

use super::{AROUND_PAGE, FakeServer, HISTORY_PAGE, forums};

impl FakeServer {
    /// History for revalidation, served from the store, as nobody in
    /// particular sees it (no reaction is `me`).
    pub fn history(&self) -> Arc<dyn HistorySource> {
        Arc::new(FakeHistory {
            server: self.clone(),
            viewer: None,
        })
    }

    /// History as user `viewer` reads it (`me` on their reactions).
    pub fn history_for(&self, viewer: i64) -> Arc<dyn HistorySource> {
        Arc::new(FakeHistory {
            server: self.clone(),
            viewer: Some(viewer),
        })
    }

    /// Every around read (channel, message) so far.
    pub fn arounds(&self) -> Vec<(i64, i64)> {
        self.lock().arounds.clone()
    }
}

struct FakeHistory {
    server: FakeServer,
    viewer: Option<i64>,
}

impl HistorySource for FakeHistory {
    /// Pages of at most [`HISTORY_PAGE`] messages, newest first for
    /// `Latest` and `Before`, oldest first for `After`; `has_more` says whether more lie
    /// beyond the page in that direction.
    fn fetch(
        &self,
        channel: ChannelId,
        query: HistoryQuery,
    ) -> BoxFuture<'static, Result<MessagePage, ApiError>> {
        let server = self.server.clone();
        let viewer = self.viewer;
        Box::pin(async move {
            let (msgs, has_more): (Vec<Value>, bool) = {
                let mut st = server.lock();
                st.check_consent(channel.get())?;
                let all = st.messages.get(&channel.get());
                match (all, query) {
                    (None, _) => (Vec::new(), false),
                    (Some(m), HistoryQuery::Latest) => (
                        m.values().rev().take(HISTORY_PAGE).cloned().collect(),
                        m.len() > HISTORY_PAGE,
                    ),
                    (Some(m), HistoryQuery::After(after)) => {
                        let rest = m.range(after.get() + 1..);
                        let count = rest.clone().count();
                        (
                            rest.take(HISTORY_PAGE).map(|(_, v)| v.clone()).collect(),
                            count > HISTORY_PAGE,
                        )
                    }
                    (Some(m), HistoryQuery::Message(id)) => (
                        m.range(..=id.get())
                            .next_back()
                            .map(|(_, v)| v.clone())
                            .into_iter()
                            .collect(),
                        false,
                    ),
                    (Some(m), HistoryQuery::Before(before)) => {
                        let rest = m.range(..before.get());
                        let count = rest.clone().count();
                        (
                            rest.rev()
                                .take(HISTORY_PAGE)
                                .map(|(_, v)| v.clone())
                                .collect(),
                            count > HISTORY_PAGE,
                        )
                    }
                }
            };
            let msgs = server.with_reactions(msgs, viewer);
            let page = json!({"messages": msgs, "has_more": has_more});
            server.reply("GET messages", page)
        })
    }

    fn set_pinned(
        &self,
        channel: ChannelId,
        message: MessageId,
        pinned: bool,
    ) -> BoxFuture<'static, Result<(), ApiError>> {
        let server = self.server.clone();
        Box::pin(async move { server.set_pinned(channel.get(), message.get(), pinned) })
    }

    fn pins(&self, channel: ChannelId) -> BoxFuture<'static, Result<MessagePage, ApiError>> {
        let server = self.server.clone();
        let viewer = self.viewer;
        Box::pin(async move {
            server.lock().check_consent(channel.get())?;
            let msgs = server.pinned(channel.get());
            let msgs = server.with_reactions(msgs, viewer);
            let page = json!({"messages": msgs, "has_more": false});
            server.reply("GET pins", page)
        })
    }

    /// Half of [`AROUND_PAGE`] before the message, the message, the rest
    /// after it, oldest first; a message the store does not hold in
    /// `channel` is a 404.
    fn around(
        &self,
        channel: ChannelId,
        message: MessageId,
    ) -> BoxFuture<'static, Result<AroundPage, ApiError>> {
        let server = self.server.clone();
        let viewer = self.viewer;
        Box::pin(async move {
            let (msgs, has_before, has_after) = {
                let mut st = server.lock();
                st.check_consent(channel.get())?;
                st.arounds.push((channel.get(), message.get()));
                let Some(m) = st
                    .messages
                    .get(&channel.get())
                    .filter(|m| m.contains_key(&message.get()))
                else {
                    return Err(ApiError::Transport(
                        owncord_transport::TransportError::Http {
                            status: 404,
                            api_code: None,
                        },
                    ));
                };
                let half = AROUND_PAGE / 2;
                let before: Vec<Value> = m
                    .range(..message.get())
                    .rev()
                    .take(half)
                    .map(|(_, v)| v.clone())
                    .collect();
                let after: Vec<Value> = m
                    .range(message.get()..)
                    .take(AROUND_PAGE - half)
                    .map(|(_, v)| v.clone())
                    .collect();
                let has_before = m.range(..message.get()).count() > half;
                let has_after = m.range(message.get()..).count() > AROUND_PAGE - half;
                let mut msgs: Vec<Value> = before.into_iter().rev().collect();
                msgs.extend(after);
                (msgs, has_before, has_after)
            };
            let msgs = server.with_reactions(msgs, viewer);
            let reply = json!({"messages": msgs, "has_more_before": has_before, "has_more_after": has_after});
            server.reply("GET messages around", reply)
        })
    }

    fn reaction_users(
        &self,
        _channel: ChannelId,
        message: MessageId,
        emoji: &str,
    ) -> BoxFuture<'static, Result<owncord_proto::payloads::ReactionUsers, ApiError>> {
        let users = self.server.reaction_users(message.get(), emoji);
        let reply = self
            .server
            .reply("GET reaction users", json!({"users": users}));
        Box::pin(async move { reply })
    }

    fn threads(
        &self,
        channel: ChannelId,
        query: owncord_core::ThreadQuery,
    ) -> BoxFuture<'static, Result<owncord_proto::payloads::ThreadPage, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let query = forums::ListQuery {
                archived: query.archived,
                created: query.sort == owncord_core::ForumSort::Created,
                tags: query.tags.iter().map(|t| t.get()).collect(),
                limit: query.limit.and_then(|n| n.try_into().ok()),
                before: query.before,
            };
            server.reply("GET threads", server.thread_page(channel.get(), &query))
        })
    }

    fn thread(
        &self,
        id: ChannelId,
    ) -> BoxFuture<'static, Result<owncord_proto::payloads::ThreadInfo, ApiError>> {
        let server = self.server.clone();
        Box::pin(async move {
            let info = server.thread_by_id(id.get()).ok_or(ApiError::Transport(
                owncord_transport::TransportError::Http {
                    status: 404,
                    api_code: None,
                },
            ))?;
            server.reply("GET thread", info)
        })
    }
}
