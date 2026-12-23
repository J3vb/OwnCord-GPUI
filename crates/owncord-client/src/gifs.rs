//! GIF search and the user's saved GIFs. The user's own server asks the
//! provider; the client only loads the pictures it names, and only from the
//! provider's site (J3vb/OwnCord `Client/src/lib/media/gifProvider.ts`).
//!
//! As [`crate::account`], the calls hold the transport and token their
//! session had when they were made.

use std::sync::Arc;

use owncord_core::search::query_encode;
use owncord_proto::RestErrorCode;
use owncord_proto::payloads::{GifFavoritesReply, GifResult, GifSearchReply};
use owncord_transport::{Transport, TransportError};
use secrecy::SecretString;
use url::Url;

use crate::account::BoxFuture;

pub use owncord_proto::payloads::GifFavorite;

/// GIFs per page.
pub const PAGE: u32 = 20;

/// A call about GIFs failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum GifError {
    /// The server offers no GIFs.
    #[error("GIFs are not enabled on this server")]
    Disabled,
    /// The server is too old to save GIFs.
    #[error("the server does not save GIFs")]
    Unsupported,
    /// The user saved as many as the server keeps.
    #[error("too many saved GIFs")]
    Full,
    /// The connection failed or the reply was unusable.
    #[error("the request failed")]
    Failed,
}

/// A GIF to pick.
#[derive(Clone, PartialEq, Eq)]
pub struct Gif {
    /// The GIF to send.
    pub url: Arc<str>,
    /// The small one, for the grid.
    pub preview: Arc<str>,
    /// What it shows; may be empty.
    pub title: Arc<str>,
}

impl std::fmt::Debug for Gif {
    /// Sizes only: what a user searches for is theirs (LOG-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gif")
            .field("url_len", &self.url.len())
            .field("title_len", &self.title.len())
            .finish_non_exhaustive()
    }
}

impl Gif {
    /// The GIF of the addresses `url` and `preview`; `None` unless both are
    /// on the provider's site.
    #[must_use]
    pub fn new(url: &str, preview: &str, title: &str) -> Option<Self> {
        (is_gif_url(url) && is_gif_url(preview)).then(|| Self {
            url: url.into(),
            preview: preview.into(),
            title: title.into(),
        })
    }

    fn of_result(r: &GifResult) -> Option<Self> {
        let formats = &r.media_formats;
        let (full, tiny) = (formats.gif.as_ref()?, formats.tinygif.as_ref()?);
        Self::new(&full.url, &tiny.url, &r.title)
    }

    /// As the server saves it.
    #[must_use]
    pub fn favorite(&self) -> GifFavorite {
        GifFavorite {
            url: self.url.to_string(),
            preview_url: self.preview.to_string(),
            title: self.title.to_string(),
        }
    }
}

/// Whether `url` is an `https` address on the provider's site.
#[must_use]
pub fn is_gif_url(url: &str) -> bool {
    let Ok(url) = Url::parse(url) else {
        return false;
    };
    url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|h| h == "klipy.com" || h.ends_with(".klipy.com"))
}

/// One page of a search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GifPage {
    /// The GIFs.
    pub gifs: Vec<Gif>,
    /// Asks for the next page; `None` on the last one.
    pub next: Option<String>,
}

/// The path of a page of `query` (what is popular now when it is empty)
/// from `pos`, the `next` of the page before.
fn page_path(query: &str, pos: Option<&str>) -> String {
    let query = query.trim();
    let mut path = if query.is_empty() {
        format!("/api/v1/gif/trending?limit={PAGE}")
    } else {
        let q = query_encode(query);
        format!("/api/v1/gif/search?q={q}&limit={PAGE}")
    };
    if let Some(pos) = pos {
        path.push_str(&format!("&pos={}", query_encode(pos)));
    }
    path
}

/// The calls. [`Gifs`] is the production implementation; tests use a fake.
pub trait GifsApi: Send + Sync + 'static {
    /// A page of `query`, or of what is popular now when it is empty, from
    /// `pos`.
    fn page(&self, query: String, pos: Option<String>) -> BoxFuture<'_, Result<GifPage, GifError>>;
    /// The saved GIFs, newest first.
    fn favorites(&self) -> BoxFuture<'_, Result<Vec<Gif>, GifError>>;
    /// Saves `gif`.
    fn save(&self, gif: Gif) -> BoxFuture<'_, Result<(), GifError>>;
    /// Takes the GIF at `url` out of the saved ones.
    fn unsave(&self, url: Arc<str>) -> BoxFuture<'_, Result<(), GifError>>;
}

/// The calls over a session's transport and token.
pub struct Gifs {
    transport: Arc<Transport>,
    token: SecretString,
}

impl std::fmt::Debug for Gifs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Gifs { token: [redacted] }")
    }
}

impl Gifs {
    /// The GIFs of the account `token` signs in.
    #[must_use]
    pub fn new(transport: Arc<Transport>, token: SecretString) -> Self {
        Self { transport, token }
    }

    async fn read<T: serde::de::DeserializeOwned>(
        &self,
        what: &str,
        path: &str,
    ) -> Result<T, GifError> {
        let body = (self.transport)
            .get(path, Some(&self.token), None)
            .await
            .map_err(|e| refused(&e))?;
        std::str::from_utf8(&body)
            .ok()
            .and_then(|text| owncord_proto::decode_json(what, text).ok())
            .ok_or(GifError::Failed)
    }
}

fn refused(e: &TransportError) -> GifError {
    match e {
        TransportError::Http { status, api_code } => match (status, api_code) {
            (_, Some(RestErrorCode::GifDisabled)) => GifError::Disabled,
            (_, Some(RestErrorCode::GifFavoritesFull)) => GifError::Full,
            (404, _) => GifError::Unsupported,
            _ => GifError::Failed,
        },
        _ => GifError::Failed,
    }
}

const FAVORITES: &str = "/api/v1/gif/favorites";

impl GifsApi for Gifs {
    fn page(&self, query: String, pos: Option<String>) -> BoxFuture<'_, Result<GifPage, GifError>> {
        Box::pin(async move {
            let path = page_path(&query, pos.as_deref());
            let reply: GifSearchReply = self.read("GIFs", &path).await?;
            Ok(GifPage {
                gifs: reply.results.iter().filter_map(Gif::of_result).collect(),
                next: reply.next.filter(|n| !n.is_empty()),
            })
        })
    }

    fn favorites(&self) -> BoxFuture<'_, Result<Vec<Gif>, GifError>> {
        Box::pin(async move {
            let reply: GifFavoritesReply = self.read("saved GIFs", FAVORITES).await?;
            Ok((reply.favorites.iter())
                .filter_map(|f| Gif::new(&f.url, &f.preview_url, &f.title))
                .collect())
        })
    }

    fn save(&self, gif: Gif) -> BoxFuture<'_, Result<(), GifError>> {
        Box::pin(async move {
            (self.transport)
                .put_json(FAVORITES, &gif.favorite(), Some(&self.token), None)
                .await
                .map(drop)
                .map_err(|e| refused(&e))
        })
    }

    fn unsave(&self, url: Arc<str>) -> BoxFuture<'_, Result<(), GifError>> {
        Box::pin(async move {
            let path = format!("{FAVORITES}?url={}", query_encode(&url));
            (self.transport)
                .delete(&path, Some(&self.token), None)
                .await
                .map(drop)
                .map_err(|e| refused(&e))
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "tests")]
mod tests {
    use super::*;

    #[test]
    fn only_https_addresses_on_the_providers_site_are_gifs() {
        for ok in [
            "https://klipy.com/a.gif",
            "https://static.klipy.com/x/y.gif",
        ] {
            assert!(is_gif_url(ok), "{ok}");
        }
        for bad in [
            "http://static.klipy.com/a.gif",
            "https://klipy.com.example.net/a.gif",
            "https://notklipy.com/a.gif",
            "https://klipy.com@example.net/a.gif",
            "klipy.com/a.gif",
            "",
        ] {
            assert!(!is_gif_url(bad), "{bad}");
        }
    }

    #[test]
    fn a_result_without_both_forms_on_the_site_is_left_out() {
        let reply: GifSearchReply = serde_json::from_str(
            r#"{"results":[
                {"id":"1","title":"cat","media_formats":{
                    "tinygif":{"url":"https://static.klipy.com/t.gif"},
                    "gif":{"url":"https://static.klipy.com/f.gif"}}},
                {"id":"2","title":"no small one","media_formats":{
                    "gif":{"url":"https://static.klipy.com/f.gif"}}},
                {"id":"3","title":"elsewhere","media_formats":{
                    "tinygif":{"url":"https://static.klipy.com/t.gif"},
                    "gif":{"url":"https://example.net/f.gif"}}}],
               "next":""}"#,
        )
        .unwrap();
        let gifs: Vec<_> = reply.results.iter().filter_map(Gif::of_result).collect();
        assert_eq!(gifs.len(), 1);
        assert_eq!(&*gifs[0].title, "cat");
        assert_eq!(&*gifs[0].url, "https://static.klipy.com/f.gif");
    }

    #[test]
    fn an_empty_query_asks_for_what_is_popular() {
        assert_eq!(page_path("  ", None), "/api/v1/gif/trending?limit=20");
        assert_eq!(
            page_path(" a&b ", Some("x=1")),
            "/api/v1/gif/search?q=a%26b&limit=20&pos=x%3D1"
        );
    }

    #[test]
    fn a_refusal_says_what_the_user_can_do() {
        let http = |status, api_code| TransportError::Http { status, api_code };
        for (e, want) in [
            (
                http(503, Some(RestErrorCode::GifDisabled)),
                GifError::Disabled,
            ),
            (
                http(409, Some(RestErrorCode::GifFavoritesFull)),
                GifError::Full,
            ),
            (http(404, None), GifError::Unsupported),
            (http(503, None), GifError::Failed),
        ] {
            assert_eq!(refused(&e), want);
        }
    }
}
