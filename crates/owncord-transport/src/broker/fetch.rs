// Ported from J3vb/OwnCord (AGPL-3.0), Client/src-tauri/src/external_content.rs
// at c3477503efaf6f982c526e99558ea17a44bd0d13, adapted for several servers
// shown at once (D-159).

//! The fetch pipeline: permits, deadline, client and redirects, and the
//! capped read of the body.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use url::{Host, Url};

use super::cache::{Cached, Reservation};
use super::clients::{CLIENT_IDLE, ClientKey};
use super::destination::{NoResolver, VettedResolver, vet_addrs, vet_url};
use super::page::{is_json, sniff_image};
use super::server_list::LIST_USER_AGENT;
use super::{Broker, Failure, IMAGE_TYPES, Limits, MAX_REDIRECTS, USER_AGENT, lock};
use crate::web_pki::web_pki_config;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Want {
    Page,
    Image,
    List,
}

impl Want {
    fn accept(self) -> &'static str {
        match self {
            Self::Page => "text/html, application/json;q=0.9",
            Self::Image => "image/*",
            Self::List => "application/json, text/plain",
        }
    }

    fn user_agent(self) -> &'static str {
        match self {
            Self::Page | Self::Image => USER_AGENT,
            Self::List => LIST_USER_AGENT,
        }
    }

    /// The most bytes a body of `content_type` may have, and whether a longer
    /// one is cut there instead of refused.
    fn cap(self, limits: &Limits, content_type: &str) -> Result<(usize, bool), Failure> {
        match self {
            Self::Page if content_type == "text/html" => Ok((limits.html_bytes, true)),
            Self::Page if is_json(content_type) => Ok((limits.json_bytes, false)),
            Self::Image if IMAGE_TYPES.contains(&content_type) => Ok((limits.image_bytes, false)),
            Self::List if is_json(content_type) || content_type == "text/plain" => {
                Ok((limits.list_bytes, false))
            }
            _ => Err(Failure::WrongType),
        }
    }
}

pub(super) struct Fetched {
    pub(super) body: Vec<u8>,
    pub(super) content_type: String,
    pub(super) url: Url,
}

/// What a fetch found once it held its permits: the answer another caller
/// cached in the meantime, or a body of its own.
pub(super) enum Got {
    Hit(Cached),
    Fresh(Fetched),
}

impl Broker {
    /// Fetch `raw` for `partition`, holding one of its own permits and one
    /// of the process-wide ones. `key` is looked up in the cache again once
    /// both are held, so callers queued behind the same URL do not download
    /// it again.
    pub(super) async fn fetch(
        &self,
        partition: &str,
        generation: u64,
        raw: &str,
        want: Want,
        key: &str,
    ) -> Result<Got, Failure> {
        let deadline = match want {
            Want::Page => self.limits.page_deadline,
            Want::Image => self.limits.image_deadline,
            Want::List => self.limits.list_deadline,
        };
        let own_gate = self
            .current(partition, generation)
            .and_then(|state| state.live.get(partition).map(|l| Arc::clone(&l.gate)))
            .ok_or(Failure::Unavailable)?;
        // The deadline covers the wait for the permits as well as the fetch.
        tokio::time::timeout(deadline, async {
            // The partition's permit first, so a partition at its share
            // waits without holding a process-wide permit.
            let _own = own_gate.acquire().await.map_err(|_| Failure::Unavailable)?;
            let _permit = self
                .gate
                .acquire()
                .await
                .map_err(|_| Failure::Unavailable)?;
            {
                let mut state = self
                    .current(partition, generation)
                    .ok_or(Failure::Unavailable)?;
                if let Some(hit) = state.cache.get(partition, key) {
                    return Ok(Got::Hit(hit));
                }
            }
            let mut reservation = Reservation {
                budget: &self.in_flight,
                held: 0,
            };
            self.follow(partition, generation, raw, want, deadline, &mut reservation)
                .await
                .map(Got::Fresh)
        })
        .await
        .map_err(|_| Failure::Unavailable)?
    }

    pub(super) fn build_client(&self, url: &Url, addrs: &[SocketAddr]) -> Option<reqwest::Client> {
        let builder = reqwest::Client::builder()
            .tls_backend_preconfigured(web_pki_config(Arc::clone(&self.roots))?)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            // Plain bodies only, whatever features another crate turns on
            // in reqwest: the byte caps count what goes over the wire.
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .no_hickory_dns()
            .referer(false)
            .pool_idle_timeout(CLIENT_IDLE)
            .https_only(!self.policy.allow_http);
        let builder = match url.host() {
            Some(Host::Domain(name)) => builder.dns_resolver(Arc::new(VettedResolver {
                host: name.to_owned(),
                addrs: addrs.to_vec(),
                classify: self.policy.classify,
            })),
            _ => builder.dns_resolver(Arc::new(NoResolver)),
        };
        builder.build().ok()
    }

    /// The client for one hop: shared with earlier hops of the same
    /// partition to the same host while its vetted addresses are unchanged,
    /// built otherwise. A partition that ended (or was named again since this
    /// fetch began) gets a client that is never pooled.
    pub(super) fn client_for(
        &self,
        partition: &str,
        generation: u64,
        url: &Url,
        mut addrs: Vec<SocketAddr>,
    ) -> Result<reqwest::Client, Failure> {
        addrs.sort();
        addrs.dedup();
        let key: ClientKey = (
            partition.to_owned(),
            url.host_str().unwrap_or_default().to_owned(),
            url.port_or_known_default().unwrap_or(0),
            addrs,
        );
        let pooled = self
            .current(partition, generation)
            .and_then(|_state| lock(&self.clients).get(&key));
        if let Some(client) = pooled {
            return Ok(client);
        }
        // Built with no lock held; the partition is checked again before the
        // client is pooled, with the state lock held across the insert so an
        // `end_partition` cannot slip in between.
        let client = self.build_client(url, &key.3).ok_or(Failure::Unavailable)?;
        if let Some(_state) = self.current(partition, generation) {
            let mut clients = lock(&self.clients);
            if let Some(raced) = clients.get(&key) {
                return Ok(raced);
            }
            clients.insert(key, client.clone());
        }
        Ok(client)
    }

    pub(super) async fn follow(
        &self,
        partition: &str,
        generation: u64,
        raw: &str,
        want: Want,
        deadline: Duration,
        reservation: &mut Reservation<'_>,
    ) -> Result<Fetched, Failure> {
        let started = Instant::now();
        let mut url = vet_url(&self.policy, raw)?;
        let mut hops = 0;
        loop {
            let addrs = vet_addrs(&self.policy, &url).await?;
            let client = self.client_for(partition, generation, &url, addrs)?;
            let mut resp = client
                .get(url.clone())
                .header(reqwest::header::ACCEPT, want.accept())
                .header(reqwest::header::USER_AGENT, want.user_agent())
                .timeout(deadline.saturating_sub(started.elapsed()))
                .send()
                .await
                .map_err(|_| Failure::Unavailable)?;

            let status = resp.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                if hops >= MAX_REDIRECTS {
                    return Err(Failure::TooManyRedirects);
                }
                hops += 1;
                let location = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or(Failure::Unavailable)?;
                let next = url
                    .join(location)
                    .map_err(|_| Failure::BlockedDestination)?;
                // The whole check again: a downgrade to http fails the scheme
                // rule, a private target fails the classifier.
                url = vet_url(&self.policy, next.as_str())?;
                continue;
            }
            if !resp.status().is_success() {
                return Err(Failure::Unavailable);
            }

            let content_type = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(|v| {
                    v.split(';')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .to_ascii_lowercase()
                })
                .unwrap_or_default();
            let (cap, truncate) = want.cap(&self.limits, &content_type)?;
            // A declared length is a hint, not a limit (the read below is),
            // but a body that announces itself too large is refused unread.
            if !truncate
                && resp
                    .content_length()
                    .is_some_and(|n| n > u64::try_from(cap).unwrap_or(u64::MAX))
            {
                return Err(Failure::Oversized);
            }

            let mut body = Vec::new();
            while let Some(chunk) = resp.chunk().await.map_err(|_| Failure::Unavailable)? {
                let room = cap.saturating_sub(body.len());
                let take = if chunk.len() > room {
                    if !truncate {
                        return Err(Failure::Oversized);
                    }
                    room
                } else {
                    chunk.len()
                };
                if !reservation.grow(take) {
                    return Err(Failure::Oversized);
                }
                body.extend_from_slice(chunk.get(..take).unwrap_or_default());
                if truncate && body.len() >= cap {
                    break;
                }
            }

            if want == Want::Image && sniff_image(&body) != Some(content_type.as_str()) {
                // The declared type is only a claim: the bytes have to agree.
                return Err(Failure::WrongType);
            }
            // The cache and the caller account for `len`; keep the
            // allocation to it.
            body.shrink_to_fit();
            return Ok(Fetched {
                body,
                content_type,
                url,
            });
        }
    }
}
