//! The REST calls of somebody who is signed in, and the one place a reply is
//! read. Every client of the server's routes holds a [`RestCalls`].

use std::sync::Arc;
use std::time::Duration;

use owncord_proto::{DecodeError, DecodeErrorKind, decode_json};
use secrecy::SecretString;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::TransportError;
use crate::transport::Transport;

/// The server and the token its REST calls carry. A call holds what it needs
/// of it, so it goes on when this is dropped.
#[derive(Clone)]
pub struct RestCalls {
    transport: Arc<Transport>,
    token: SecretString,
}

impl std::fmt::Debug for RestCalls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestCalls").finish_non_exhaustive()
    }
}

/// The body of a reply, or why there is none.
type Body = Result<Vec<u8>, TransportError>;

impl RestCalls {
    /// The calls to the server of `transport`, authorised by `token`.
    pub fn new(transport: Arc<Transport>, token: SecretString) -> Self {
        Self { transport, token }
    }

    /// The connection, for a call that is no JSON call.
    pub fn transport(&self) -> &Arc<Transport> {
        &self.transport
    }

    /// The token, for such a call.
    pub fn token(&self) -> &SecretString {
        &self.token
    }

    /// The body of `GET path`, at most `cap` bytes ([`Transport::get`]).
    pub fn get<P: AsRef<str> + Send>(
        &self,
        path: P,
        cap: Option<u64>,
    ) -> impl Future<Output = Body> + Send + use<P> {
        let this = self.clone();
        async move {
            let path = path.as_ref();
            this.transport.get(path, Some(&this.token), cap).await
        }
    }

    /// `GET path`, read as the reply `what`.
    pub fn read<T, P: AsRef<str> + Send>(
        &self,
        what: &'static str,
        path: P,
        cap: Option<u64>,
    ) -> impl Future<Output = Result<T, TransportError>> + Send + use<T, P>
    where
        T: DeserializeOwned,
    {
        let body = self.get(path, cap);
        async move { read_reply(what, &body.await?) }
    }

    /// `POST path` with a JSON body ([`Transport::post_json`]).
    pub fn post<P: AsRef<str> + Send, B: Serialize + Send + Sync>(
        &self,
        path: P,
        body: B,
        cap: Option<u64>,
    ) -> impl Future<Output = Body> + Send + use<P, B> {
        let this = self.clone();
        async move {
            let token = Some(&this.token);
            (this.transport.post_json(path.as_ref(), &body, token, cap)).await
        }
    }

    /// `PUT path` with a JSON body ([`Transport::put_json`]).
    pub fn put<P: AsRef<str> + Send, B: Serialize + Send + Sync>(
        &self,
        path: P,
        body: B,
        cap: Option<u64>,
    ) -> impl Future<Output = Body> + Send + use<P, B> {
        let this = self.clone();
        async move {
            let token = Some(&this.token);
            (this.transport.put_json(path.as_ref(), &body, token, cap)).await
        }
    }

    /// `PATCH path` with a JSON body ([`Transport::patch_json`]).
    pub fn patch<P: AsRef<str> + Send, B: Serialize + Send + Sync>(
        &self,
        path: P,
        body: B,
        cap: Option<u64>,
    ) -> impl Future<Output = Body> + Send + use<P, B> {
        let this = self.clone();
        async move {
            let token = Some(&this.token);
            (this.transport.patch_json(path.as_ref(), &body, token, cap)).await
        }
    }

    /// `DELETE path` ([`Transport::delete`]).
    pub fn delete<P: AsRef<str> + Send>(
        &self,
        path: P,
        cap: Option<u64>,
    ) -> impl Future<Output = Body> + Send + use<P> {
        let this = self.clone();
        async move {
            let path = path.as_ref();
            this.transport.delete(path, Some(&this.token), cap).await
        }
    }

    /// [`Self::post`] with its own time limit, for a change the server takes
    /// long over.
    pub fn post_within<P: AsRef<str> + Send, B: Serialize + Send + Sync>(
        &self,
        path: P,
        body: B,
        limit: Duration,
    ) -> impl Future<Output = Body> + Send + use<P, B> {
        let this = self.clone();
        async move {
            let (path, token) = (path.as_ref(), Some(&this.token));
            (this.transport.post_json_within(path, &body, token, limit)).await
        }
    }

    /// [`Self::put`] with its own time limit, for a change the server takes
    /// long over.
    pub fn put_within<P: AsRef<str> + Send, B: Serialize + Send + Sync>(
        &self,
        path: P,
        body: B,
        limit: Duration,
    ) -> impl Future<Output = Body> + Send + use<P, B> {
        let this = self.clone();
        async move {
            let (path, token) = (path.as_ref(), Some(&this.token));
            (this.transport.put_json_within(path, &body, token, limit)).await
        }
    }

    /// [`Self::patch`] with its own time limit, for a change the server takes
    /// long over.
    pub fn patch_within<P: AsRef<str> + Send, B: Serialize + Send + Sync>(
        &self,
        path: P,
        body: B,
        limit: Duration,
    ) -> impl Future<Output = Body> + Send + use<P, B> {
        let this = self.clone();
        async move {
            let (path, token) = (path.as_ref(), Some(&this.token));
            (this.transport.patch_json_within(path, &body, token, limit)).await
        }
    }

    /// `DELETE path` with a JSON body, with its own time limit where the
    /// server takes long over it ([`Transport::delete_json`]).
    pub fn delete_with<P: AsRef<str> + Send, B: Serialize + Send + Sync>(
        &self,
        path: P,
        body: B,
        limit: Option<Duration>,
    ) -> impl Future<Output = Body> + Send + use<P, B> {
        let this = self.clone();
        async move {
            let (path, token) = (path.as_ref(), Some(&this.token));
            (this.transport.delete_json(path, &body, token, limit)).await
        }
    }
}

/// Reads `body`, the reply `what`. One that is of no use is logged: which it
/// was and why, not what it held (LOG-1).
///
/// # Errors
///
/// [`TransportError::Decode`].
pub fn read_reply<T: DeserializeOwned>(
    what: &'static str,
    body: &[u8],
) -> Result<T, TransportError> {
    let text =
        std::str::from_utf8(body).map_err(|_| DecodeError::new(what, DecodeErrorKind::Syntax, ""));
    (text.and_then(|text| decode_json(what, text))).map_err(|e| unusable(what, e))
}

/// [`read_reply`] for a route that may answer without a body, such as a 204.
///
/// # Errors
///
/// As [`read_reply`].
pub fn read_optional<T: DeserializeOwned>(
    what: &'static str,
    body: &[u8],
) -> Result<Option<T>, TransportError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    read_reply(what, body).map(Some)
}

fn unusable(what: &'static str, why: DecodeError) -> TransportError {
    tracing::warn!(what, error = %why, "a reply could not be read");
    why.into()
}
