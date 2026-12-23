//! A server with the size of a real community, for measurements.

use serde_json::{Value, json};

use super::{FakeServer, rows};

/// Members, roles and extra channels of a populated server.
#[derive(Debug, Default)]
pub(super) struct Population {
    pub(super) members: Vec<Value>,
    pub(super) roles: Vec<Value>,
}

/// The first channel id [`FakeServer::populate`] hands out.
const FIRST_CHANNEL: i64 = 100;
/// Its moderator role and its default role.
const ROLES: [i64; 2] = [2, 1];

impl FakeServer {
    /// Adds `channels` text channels with topics, two roles and `members`
    /// members (ids from 1; every third one is online, every tenth a
    /// moderator) to the next `ready`.
    pub fn populate(&self, channels: i64, members: i64) {
        let mut st = self.lock();
        for i in 0..channels {
            let mut ch = rows::channel(FIRST_CHANNEL + i, &format!("channel-{i}"), "text", 10 + i);
            ch["topic"] = json!(format!(
                "What channel {i} is for, and where its notes are kept."
            ));
            st.channels.push(ch);
        }
        let [moderator, everyone] = ROLES;
        st.population.roles = vec![
            json!({"id": moderator, "name": "Moderator", "color": "#4fa3ff", "permissions": 0,
                "position": 2, "hoist": true}),
            json!({"id": everyone, "name": "Member", "color": null, "permissions": 0,
                "position": 1, "is_default": true, "hoist": false}),
        ];
        st.population.members = (1..=members)
            .map(|id| {
                let (role, roles) = if id % 10 == 0 {
                    ("moderator", vec![moderator, everyone])
                } else {
                    ("member", vec![everyone])
                };
                let mut m = rows::member(id, &format!("user{id}"));
                // `ready` omits an unset banner and never says when a
                // status ends.
                if let Some(m) = m.as_object_mut() {
                    for key in ["banner", "banner_color", "custom_status_expires_at"] {
                        m.remove(key);
                    }
                }
                m["display_name"] = json!(format!("Member number {id}"));
                m["role"] = json!(role);
                m["role_ids"] = json!(roles);
                m["status"] = json!(if id % 3 == 0 { "online" } else { "offline" });
                m["about"] = json!(format!(
                    "A few words that member {id} wrote about themselves."
                ));
                m
            })
            .collect();
    }
}
