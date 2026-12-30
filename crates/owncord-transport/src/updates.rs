//! The update feed (section 13): the signed manifest and the packages of a
//! release, from GitHub.
//!
//! The hosts are GitHub's own, checked again at every redirect, over https
//! with the web PKI roots (never a server's pin). Nothing here is trusted:
//! `owncord-client` checks the signatures before anything is used. The
//! request says neither the app's version nor who asks.

use std::sync::Arc;
use std::time::Duration;

use url::Url;

use crate::web_pki::{web_pki_config, web_pki_roots};

/// Whether an update may come from `host`: the release page, or wherever
/// GitHub keeps its files. That place has moved before, and an app that knows
/// only the old one never hears of an update again (D-595).
fn is_github(host: &str) -> bool {
    host == "github.com" || host.ends_with(".githubusercontent.com")
}

const USER_AGENT: &str = "OwnCord-Updater";
const MAX_REDIRECTS: usize = 4;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// The longest wait for a reply, or for the next piece of a file.
const STALL: Duration = Duration::from_secs(30);
/// The longest a small file may take in all.
const SMALL_LIMIT: Duration = Duration::from_secs(60);
/// The longest any file may take in all: a package on a very slow line.
const LIMIT: Duration = Duration::from_secs(4 * 60 * 60);

/// Why a file of the update feed did not arrive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum UpdateFetchError {
    /// The address, or one it redirects to, is not on the list.
    #[error("the update is not at a known address")]
    Blocked,
    /// No connection, a timeout or a broken transfer.
    #[error("the update server could not be reached")]
    Unreachable,
    /// The server answered with an error status.
    #[error("the update server answered with status {0}")]
    Status(u16),
    /// More bytes than allowed.
    #[error("the update file is too large")]
    TooLarge,
}

/// Which addresses are allowed. Production is [`Rules::PRODUCTION`]; tests
/// use a local server.
#[derive(Clone, Copy)]
struct Rules {
    https_only: bool,
    allowed: fn(&Url) -> bool,
    stall: Duration,
    limit: Duration,
}

impl Rules {
    const PRODUCTION: Self = Self {
        https_only: true,
        allowed: |url| {
            url.scheme() == "https"
                && url.port_or_known_default() == Some(443)
                && url.host_str().is_some_and(is_github)
        },
        stall: STALL,
        limit: LIMIT,
    };

    fn check(&self, url: Url) -> Result<Url, UpdateFetchError> {
        let plain = url.username().is_empty() && url.password().is_none();
        if plain && (self.allowed)(&url) {
            Ok(url)
        } else {
            Err(UpdateFetchError::Blocked)
        }
    }
}

/// Fetches the files of the update feed.
#[derive(Clone)]
pub struct UpdateFetcher {
    client: reqwest::Client,
    rules: Rules,
}

impl std::fmt::Debug for UpdateFetcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateFetcher").finish_non_exhaustive()
    }
}

/// A file of the update feed under way.
pub struct UpdateDownload {
    response: reqwest::Response,
    stall: Duration,
    until: tokio::time::Instant,
    left: u64,
}

impl std::fmt::Debug for UpdateDownload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateDownload")
            .field("left", &self.left)
            .finish_non_exhaustive()
    }
}

impl UpdateDownload {
    /// The next piece, or `None` at the end.
    ///
    /// # Errors
    ///
    /// [`UpdateFetchError::TooLarge`] past the cap,
    /// [`UpdateFetchError::Unreachable`] when the transfer breaks, stalls or
    /// takes too long in all.
    pub async fn chunk(&mut self) -> Result<Option<Vec<u8>>, UpdateFetchError> {
        let until = self.until.min(tokio::time::Instant::now() + self.stall);
        let piece = tokio::time::timeout_at(until, self.response.chunk())
            .await
            .map_err(|_| UpdateFetchError::Unreachable)?
            .map_err(|_| UpdateFetchError::Unreachable)?;
        let Some(piece) = piece else {
            return Ok(None);
        };
        self.left = u64::try_from(piece.len())
            .ok()
            .and_then(|n| self.left.checked_sub(n))
            .ok_or(UpdateFetchError::TooLarge)?;
        Ok(Some(piece.to_vec()))
    }
}

impl UpdateFetcher {
    /// A fetcher with its own connections; `None` when the TLS setup fails.
    #[must_use]
    pub fn new() -> Option<Self> {
        Self::with(Rules::PRODUCTION)
    }

    fn with(rules: Rules) -> Option<Self> {
        let client = reqwest::Client::builder()
            .tls_backend_preconfigured(web_pki_config(Arc::clone(&web_pki_roots()))?)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            // The bytes as they are signed, and the caps count the wire.
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .no_zstd()
            .no_hickory_dns()
            .referer(false)
            .user_agent(USER_AGENT)
            .connect_timeout(CONNECT_TIMEOUT)
            .https_only(rules.https_only)
            .build()
            .ok()?;
        Some(Self { client, rules })
    }

    /// Starts to fetch the file at `url`, of at most `cap` bytes.
    ///
    /// # Errors
    ///
    /// Any [`UpdateFetchError`].
    pub async fn open(&self, url: &str, cap: u64) -> Result<UpdateDownload, UpdateFetchError> {
        let url = Url::parse(url).map_err(|_| UpdateFetchError::Blocked)?;
        let mut url = self.rules.check(url)?;
        let until = tokio::time::Instant::now() + self.rules.limit;
        let mut hops = 0;
        loop {
            let request = self.client.get(url.clone()).send();
            let response = tokio::time::timeout(self.rules.stall, request)
                .await
                .map_err(|_| UpdateFetchError::Unreachable)?
                .map_err(|_| UpdateFetchError::Unreachable)?;
            let status = response.status();
            if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
                hops += 1;
                let next = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|to| url.join(to).ok())
                    .filter(|_| hops <= MAX_REDIRECTS)
                    .ok_or(UpdateFetchError::Blocked)?;
                url = self.rules.check(next)?;
                continue;
            }
            if !status.is_success() {
                return Err(UpdateFetchError::Status(status.as_u16()));
            }
            if response.content_length().is_some_and(|n| n > cap) {
                return Err(UpdateFetchError::TooLarge);
            }
            return Ok(UpdateDownload {
                response,
                stall: self.rules.stall,
                until,
                left: cap,
            });
        }
    }

    /// Fetches a small file whole.
    ///
    /// # Errors
    ///
    /// Any [`UpdateFetchError`].
    pub async fn small(&self, url: &str, cap: u64) -> Result<Vec<u8>, UpdateFetchError> {
        let all = async {
            let mut download = self.open(url, cap).await?;
            let mut body = Vec::new();
            while let Some(piece) = download.chunk().await? {
                body.extend_from_slice(&piece);
            }
            Ok(body)
        };
        tokio::time::timeout(SMALL_LIMIT, all)
            .await
            .map_err(|_| UpdateFetchError::Unreachable)?
    }
}

#[cfg(test)]
#[allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    fn local() -> UpdateFetcher {
        UpdateFetcher::with(Rules {
            https_only: false,
            allowed: |url| url.host_str() == Some("127.0.0.1") && url.path() != "/elsewhere",
            stall: Duration::from_millis(300),
            limit: Duration::from_secs(1),
        })
        .unwrap()
    }

    /// Answers each request with what `reply` gives for its path; an empty
    /// reply keeps the connection open and says nothing.
    async fn serve(reply: fn(&str) -> String) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut buf = vec![0; 4096];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(buf.get(..n).unwrap_or_default());
                    assert!(!head.contains(env!("CARGO_PKG_VERSION")), "{head}");
                    let path = head.split(' ').nth(1).unwrap_or("/").to_owned();
                    let answer = reply(&path);
                    socket.write_all(answer.as_bytes()).await.ok();
                    while path == "/drips" && socket.write_all(b"x").await.is_ok() {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    if answer.is_empty() || path == "/stalls" {
                        tokio::time::sleep(Duration::from_secs(20)).await;
                    }
                });
            }
        });
        base
    }

    fn ok(body: &str) -> String {
        let len = body.len();
        format!("HTTP/1.1 200 OK\r\ncontent-length: {len}\r\nconnection: close\r\n\r\n{body}")
    }

    fn to(place: &str) -> String {
        format!(
            "HTTP/1.1 302 Found\r\nlocation: {place}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        )
    }

    #[test]
    fn only_github_over_https_is_asked() {
        let check = |url: &str| Rules::PRODUCTION.check(Url::parse(url).unwrap()).is_ok();
        assert!(check("https://github.com/J3vb/OwnCord-GPUI/releases"));
        assert!(check("https://objects.githubusercontent.com/x"));
        assert!(check(
            "https://release-assets.githubusercontent.com/x?sig=1"
        ));
        assert!(check("https://a-later-place.githubusercontent.com/x"));
        for bad in [
            "http://github.com/x",
            "https://github.com:8443/x",
            "https://user@github.com/x",
            "https://user:pw@github.com/x",
            "https://github.com.example.org/x",
            "http://release-assets.githubusercontent.com/x",
            "https://githubusercontent.com.example.org/x",
            "https://notgithubusercontent.com/x",
            "https://127.0.0.1/x",
            "file:///etc/passwd",
        ] {
            assert!(!check(bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn a_small_file_comes_whole_and_never_over_its_cap() {
        let base = serve(|path| match path {
            "/moved" => to("/file"),
            "/chunked" => "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n5\r\nhello\r\n5\r\nworld\r\n0\r\n\r\n".into(),
            "/file" => ok("hello"),
            _ => "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".into(),
        })
        .await;
        let get = |path: &str, cap| {
            let url = format!("{base}{path}");
            async move { local().small(&url, cap).await }
        };
        assert_eq!(get("/file", 5).await.unwrap(), b"hello");
        assert_eq!(get("/moved", 5).await.unwrap(), b"hello");
        assert_eq!(get("/file", 4).await, Err(UpdateFetchError::TooLarge));
        assert_eq!(get("/chunked", 10).await.unwrap(), b"helloworld");
        assert_eq!(get("/chunked", 9).await, Err(UpdateFetchError::TooLarge));
        assert_eq!(get("/gone", 9).await, Err(UpdateFetchError::Status(404)));
    }

    #[tokio::test]
    async fn a_redirect_off_the_list_or_without_end_is_refused() {
        let base = serve(|path| match path {
            "/away" => to("/elsewhere"),
            "/round" => to("/round"),
            _ => ok("no"),
        })
        .await;
        for path in ["/away", "/round", "/elsewhere"] {
            let got = local().small(&format!("{base}{path}"), 99).await;
            assert_eq!(got, Err(UpdateFetchError::Blocked), "{path}");
        }
    }

    #[tokio::test]
    async fn a_transfer_that_stops_fails_instead_of_waiting() {
        let base = serve(|path| match path {
            "/stalls" => "HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\nhalf".into(),
            "/cut" => "HTTP/1.1 200 OK\r\ncontent-length: 10\r\n\r\nhalf".into(),
            "/drips" => "HTTP/1.1 200 OK\r\ncontent-length: 90\r\n\r\n".into(),
            _ => String::new(),
        })
        .await;
        for path in ["/stalls", "/cut", "/silent", "/drips"] {
            let got = local().small(&format!("{base}{path}"), 99).await;
            assert_eq!(got, Err(UpdateFetchError::Unreachable), "{path}");
        }
    }
}
