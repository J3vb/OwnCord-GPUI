//! The connections that reads of one server share, so that a channel or a
//! picture does not begin with a new handshake (TLS-11, D-580). A kept
//! connection is only used while the trust it was made under still holds, and
//! only for `GET`: when it fails, asking again is harmless.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use reqwest::Version;
use reqwest::header::HeaderMap;
use rustls::ClientConfig;
use url::Url;

use crate::addr::{ServerAddr, ServerKey};
use crate::error::{Phase, TransportError};
use crate::media::DOWNLOAD_LIMIT;
use crate::pins::PinStore;
use crate::transport::rest::READ_LIMIT;
use crate::transport::{TransportOptions, USER_AGENT};

/// How long after its last use a connection may be used again: less than the
/// two minutes of the server and the 75 s that proxies commonly wait. The pool
/// looks for old ones once in this time, so a socket may stay open for up to
/// twice as long, unused.
const KEPT_FOR: Duration = Duration::from_secs(60);

/// A reply that lets this long go by without a byte makes the connection
/// prove that the other side is still there.
const ASK_AFTER: Duration = Duration::from_secs(4);
/// How long that proof may take.
const ANSWER_WITHIN: Duration = Duration::from_secs(4);

/// A read is not asked a second time with less than this left of its limit.
const AGAIN_NEEDS: Duration = Duration::from_secs(1);

/// What a read is for. Pictures have connections of their own, so a large
/// one does not hold up the messages behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Reads {
    Api,
    Media,
}

impl Reads {
    /// The longest a reply may take that keeps coming (NET-7).
    fn limit(self) -> Duration {
        match self {
            Self::Api => READ_LIMIT,
            Self::Media => DOWNLOAD_LIMIT,
        }
    }
}

/// The client of one kind of reads, and what it may be used under.
struct Held {
    /// Tells one client from the next, so that a failure on an old
    /// connection does not close the new one.
    number: u64,
    /// [`PinStore::trust`] when it was made.
    trust: Option<u64>,
    /// When it was last handed out, by the clock on the wall: that one goes
    /// on while the computer sleeps, and connections do not survive it.
    used: SystemTime,
    http: reqwest::Client,
}

#[derive(Default)]
struct State {
    held: HashMap<Reads, Held>,
    /// How many clients were made.
    made: u64,
    /// The trust under which the server answered in HTTP/1.1. That has no way
    /// to ask whether the other side is still there, so nothing is kept.
    http1: Option<Option<u64>>,
    dialled: bool,
}

/// A client to send one read with.
struct Lent {
    http: reqwest::Client,
    /// The [`Held::number`]; `None` for a connection of the read's own.
    number: Option<u64>,
}

/// The kept connections of one server; shared by clones of its transport.
pub(crate) struct Kept {
    key: ServerKey,
    pins: Arc<PinStore>,
    tls: ClientConfig,
    encrypted: bool,
    options: TransportOptions,
    /// [`ASK_AFTER`] and [`ANSWER_WITHIN`]; shorter in tests.
    proof: (Duration, Duration),
    own: reqwest::Client,
    state: Mutex<State>,
}

impl Kept {
    pub(crate) fn new(
        addr: &ServerAddr,
        pins: Arc<PinStore>,
        tls: ClientConfig,
        options: TransportOptions,
    ) -> Result<Self, TransportError> {
        let builder = builder(tls.clone(), addr.is_tls(), options);
        let own = builder.pool_max_idle_per_host(0).build();
        Ok(Self {
            key: addr.key().clone(),
            pins,
            tls,
            encrypted: addr.is_tls(),
            options,
            proof: (ASK_AFTER, ANSWER_WITHIN),
            own: own.map_err(|_| TransportError::Tls)?,
            state: Mutex::default(),
        })
    }

    /// A client that opens a connection for each request and keeps none: for
    /// changes and for long transfers.
    pub(crate) fn own(&self) -> &reqwest::Client {
        &self.own
    }

    /// The live connection is being dialled. If it is dialled again, the
    /// network went away in between, and the kept connections with it.
    pub(crate) fn on_dial(&self) {
        let mut state = self.state();
        if std::mem::replace(&mut state.dialled, true) {
            state.held.clear();
            state.http1 = None;
        }
    }

    /// `GET`s `url` and hands the reply to `take`, which waits at most the
    /// request timeout for each piece of it. When the connection fails after
    /// it was made, also while `take` reads the body, the read is asked once
    /// more over a new one, if the request timeout of the first has room.
    pub(crate) async fn read<T, E, F>(
        &self,
        reads: Reads,
        url: &Url,
        headers: &HeaderMap,
        take: impl Fn(reqwest::Response) -> F,
    ) -> Result<T, E>
    where
        E: From<TransportError> + AsRef<TransportError>,
        F: Future<Output = Result<T, E>>,
    {
        let begun = Instant::now();
        let step = self.options.request_timeout;
        let limit = reads.limit().max(step);
        let ask = async |lent: &Lent, left: Duration| {
            let request = lent.http.get(url.clone()).headers(headers.clone());
            let sent = tokio::time::timeout(left, request.timeout(limit).send());
            let reply = match sent.await {
                Ok(Ok(response)) => {
                    self.on_version(reads, lent, response.version());
                    take(response).await
                }
                Ok(Err(e)) => Err(TransportError::from_reqwest(&e, Phase::Request).into()),
                Err(_) => Err(TransportError::Timeout(Phase::Request).into()),
            };
            if let Err(e) = &reply
                && broke(e.as_ref())
            {
                self.renew(reads, lent, e.as_ref());
            }
            reply
        };

        let lent = self.lend(reads, SystemTime::now)?;
        let reply = ask(&lent, step).await;
        let left = step.saturating_sub(begun.elapsed());
        match &reply {
            Err(e) if broke(e.as_ref()) && lent.number.is_some() && left >= AGAIN_NEEDS => {
                ask(&self.lend(reads, SystemTime::now)?, left).await
            }
            _ => reply,
        }
    }

    /// A client that may be used now. `now` is read under the lock: two reads
    /// at once must not look like a clock that was set back.
    fn lend(&self, reads: Reads, now: impl FnOnce() -> SystemTime) -> Result<Lent, TransportError> {
        let mut state = self.state();
        let now = now();
        let trust = self.pins.trust(&self.key);
        state.held.retain(|_, held| {
            let idle = now.duration_since(held.used);
            held.trust == trust && idle.is_ok_and(|idle| idle < KEPT_FOR)
        });
        // Without a pin nothing says whom an encrypted connection was made to.
        if (self.encrypted && trust.is_none()) || state.http1 == Some(trust) {
            return Ok(Lent {
                http: self.own.clone(),
                number: None,
            });
        }
        if let Some(held) = state.held.get_mut(&reads) {
            held.used = now;
            return Ok(Lent {
                http: held.http.clone(),
                number: Some(held.number),
            });
        }
        let http = self.keeping()?;
        state.made = state.made.wrapping_add(1);
        let number = state.made;
        state.held.insert(
            reads,
            Held {
                number,
                trust,
                used: now,
                http: http.clone(),
            },
        );
        Ok(Lent {
            http,
            number: Some(number),
        })
    }

    /// Closes the client that was `lent` and failed with `error`, if it is
    /// still the one in use. The next read makes a new connection. Without an
    /// answer the way to the server is dead, and the other kind goes too.
    fn renew(&self, reads: Reads, lent: &Lent, error: &TransportError) {
        let mut state = self.state();
        let held = state.held.get(&reads);
        if !held.is_some_and(|held| Some(held.number) == lent.number) {
            return;
        }
        if matches!(error, TransportError::Timeout(_)) {
            state.held.clear();
        } else {
            state.held.remove(&reads);
        }
    }

    /// The server answered over what was `lent` in `version`.
    fn on_version(&self, reads: Reads, lent: &Lent, version: Version) {
        if version >= Version::HTTP_2 {
            return;
        }
        let mut state = self.state();
        let held = state.held.get(&reads);
        let trust = held.filter(|held| Some(held.number) == lent.number);
        if let Some(trust) = trust.map(|held| held.trust) {
            state.http1 = Some(trust);
            state.held.clear();
        }
    }

    fn keeping(&self) -> Result<reqwest::Client, TransportError> {
        builder(self.tls.clone(), self.encrypted, self.options)
            .pool_idle_timeout(KEPT_FOR)
            .http2_keep_alive_interval(self.proof.0)
            .http2_keep_alive_timeout(self.proof.1)
            // The ping covers it, and only while a read waits.
            .tcp_keepalive(None)
            // A second try asks for the trust again, so it is ours to make.
            .retry(reqwest::retry::never())
            .build()
            .map_err(|_| TransportError::Tls)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whether a connection failed after it was made, or stopped answering. One
/// that could not be made says so itself: asking again would only take longer.
fn broke(e: &TransportError) -> bool {
    matches!(
        e,
        TransportError::Io(_) | TransportError::Timeout(Phase::Request | Phase::Body)
    )
}

fn builder(
    tls: ClientConfig,
    encrypted: bool,
    options: TransportOptions,
) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(encrypted)
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .referer(false)
        .connect_timeout(options.connect_timeout)
        .timeout(options.request_timeout)
        .user_agent(USER_AGENT)
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests;
