// Ported from J3vb/OwnCord (AGPL-3.0),
// Client/src-tauri/src/external_content/tests.rs at
// c3477503efaf6f982c526e99558ea17a44bd0d13, adapted to the multi-partition
// broker (D-159).

#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::cache::Reservation;
use super::clients::ClientKey;
use super::destination::{VettedResolver, classify_addr, v4_in, v6_in, vet_addrs, vet_url};
use super::fetch::Fetched;
use super::handles::MAX_HANDLES;
use super::page::{MAX_FIELD_CHARS, OgTags, parse_oembed, parse_og_tags, sniff_image};
use super::*;
use crate::provider::crypto_provider;
use crate::web_pki::web_pki_config;
use rustls::pki_types::CertificateDer;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;

mod server_list;

// --- The shared corpus ------------------------------------------------

#[derive(serde::Deserialize)]
struct Vector {
    address: String,
    allowed: bool,
    note: String,
}

/// OwnCord's classifier corpus, `Server/safefetch/testdata/classify_vectors.json`
/// at c3477503efaf6f982c526e99558ea17a44bd0d13, copied verbatim. Read at run
/// time, not with include_str!, so a corpus-only change reruns the test.
fn corpus() -> Vec<Vector> {
    #[derive(serde::Deserialize)]
    struct Corpus {
        vectors: Vec<Vector>,
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/classify_vectors.json");
    let raw =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let corpus: Corpus = serde_json::from_str(&raw).expect("parse corpus");
    assert!(!corpus.vectors.is_empty(), "the corpus has no vectors");
    corpus.vectors
}

#[test]
fn classifier_agrees_with_every_corpus_vector() {
    let mut wrong = Vec::new();
    for v in corpus() {
        let ip: IpAddr = v
            .address
            .parse()
            .unwrap_or_else(|e| panic!("{}: {e}", v.address));
        if classify_addr(ip).is_ok() != v.allowed {
            wrong.push(format!("{} ({}) allowed={}", v.address, v.note, !v.allowed));
        }
    }
    assert!(
        wrong.is_empty(),
        "classifier disagrees with the corpus: {wrong:#?}"
    );
}

#[test]
fn prefix_lengths_at_the_edges() {
    // /0 matches everything, /32 and /128 only the address itself.
    let a = Ipv4Addr::new(8, 8, 8, 8);
    assert!(v4_in(a, [1, 2, 3, 4], 0));
    assert!(v4_in(a, [8, 8, 8, 8], 32));
    assert!(!v4_in(a, [8, 8, 8, 9], 32));
    let b: Ipv6Addr = "2606:4700::1".parse().unwrap();
    assert!(v6_in(b, [1, 2, 3, 4, 5, 6, 7, 8], 0));
    assert!(v6_in(b, [0x2606, 0x4700, 0, 0, 0, 0, 0, 1], 128));
    assert!(!v6_in(b, [0x2606, 0x4700, 0, 0, 0, 0, 0, 2], 128));
}

// --- URL vetting ---------------------------------------------

#[test]
fn vet_url_refuses_everything_but_https_on_443() {
    let p = Policy::PRODUCTION;
    assert!(vet_url(&p, "https://example.com/a").is_ok());
    assert!(vet_url(&p, "https://example.com:443/a").is_ok());
    for bad in [
        "http://example.com/",
        "https://example.com:8443/",
        "https://user:pw@example.com/",
        "https://user@example.com/",
        "ftp://example.com/",
        "file:///etc/passwd",
        "not a url",
        "https://exa mple.com/",
    ] {
        assert_eq!(
            vet_url(&p, bad).err(),
            Some(Failure::BlockedDestination),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn names_and_literals_in_blocked_classes_are_refused() {
    let p = Policy::PRODUCTION;
    for host in [
        "localhost",
        "127.0.0.2",
        "[::1]",
        "[fd00::1]",
        "[::ffff:127.0.0.1]",
        "[64:ff9b::a00:1]",
        "10.0.0.1",
        "0x7f.1",
        "169.254.169.254",
    ] {
        let raw = format!("https://{host}/");
        let url = vet_url(&p, &raw).unwrap();
        assert_eq!(
            vet_addrs(&p, &url).await.err(),
            Some(Failure::BlockedDestination),
            "{raw}"
        );
    }
}

#[tokio::test]
async fn the_resolver_answers_only_for_the_vetted_host() {
    use reqwest::dns::Resolve;
    use std::str::FromStr;
    let resolver = VettedResolver {
        host: "example.com".into(),
        addrs: vec!["93.184.216.34:443".parse().unwrap()],
        classify: classify_addr,
    };
    let ok = resolver
        .resolve(reqwest::dns::Name::from_str("example.com").unwrap())
        .await;
    assert_eq!(ok.unwrap().count(), 1);
    let other = resolver
        .resolve(reqwest::dns::Name::from_str("evil.test").unwrap())
        .await;
    assert!(
        other.is_err(),
        "a name the hop did not vet must not resolve"
    );
}

// --- A local server for the fetch pipeline --------------------------------

/// Loopback plain HTTP stands in for the internet: 127.0.0.1 is allowed,
/// every other address is judged by the real classifier.
fn loopback_policy() -> Policy {
    Policy {
        allow_http: true,
        port_allowed: |_| true,
        classify: |ip| {
            if ip == IpAddr::V4(Ipv4Addr::LOCALHOST) {
                Ok(())
            } else {
                classify_addr(ip)
            }
        },
    }
}

fn small_limits() -> Limits {
    Limits {
        html_bytes: 64,
        json_bytes: 256,
        image_bytes: 32,
        list_bytes: 1024,
        in_flight_bytes: 1024,
        cache_bytes: 1024,
        page_deadline: Duration::from_secs(2),
        image_deadline: Duration::from_secs(2),
        list_deadline: Duration::from_secs(2),
    }
}

type Route = fn(&str) -> Option<Vec<u8>>;

/// Answer one request on `sock` with `route(path)` (raw response bytes, or
/// None to hang). A `/slow` prefix delays the answer by 300 ms.
async fn answer<S>(sock: &mut S, route: Route)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut buf = vec![0u8; 4096];
    let n = sock.read(&mut buf).await.unwrap_or(0);
    let head = String::from_utf8_lossy(&buf[..n]);
    let mut path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
    if let Some(rest) = path.strip_prefix("/slow") {
        tokio::time::sleep(Duration::from_millis(300)).await;
        path = rest.to_string();
    }
    match route(&path) {
        Some(resp) => {
            let _ = sock.write_all(&resp).await;
            let _ = sock.shutdown().await;
        }
        None => std::future::pending::<()>().await,
    }
}

/// Serve `route` over plain HTTP on a fresh loopback port. Returns the base
/// URL and the number of connections accepted.
async fn serve_counted(route: Route) -> (String, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let accepted = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&accepted);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            count.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move { answer(&mut sock, route).await });
        }
    });
    (base, accepted)
}

async fn serve(route: Route) -> String {
    serve_counted(route).await.0
}

fn port_of(base: &str) -> u16 {
    Url::parse(base).unwrap().port().unwrap()
}

fn response(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in headers {
        out.push_str(&format!("{k}: {v}\r\n"));
    }
    out.push_str("\r\n");
    let mut bytes = out.into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

/// An RFC 1918 redirect target.
const PRIVATE: &str = "10.0.0.1";

const GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";

fn routes(path: &str) -> Option<Vec<u8>> {
    Some(match path {
        "/page" => response(
            "200 OK",
            &[("Content-Type", "text/html; charset=utf-8")],
            br#"<title>T</title><meta property="og:image" content="/i.gif">"#,
        ),
        "/i.gif" => response("200 OK", &[("Content-Type", "image/gif")], GIF),
        "/private" => response(
            "302 Found",
            &[("Location", &format!("http://{PRIVATE}/"))],
            b"",
        ),
        "/loop" => response("302 Found", &[("Location", "/loop")], b""),
        "/hop3" => response("302 Found", &[("Location", "/hop2")], b""),
        "/hop2" => response("302 Found", &[("Location", "/hop1")], b""),
        "/hop1" => response("302 Found", &[("Location", "/i.gif")], b""),
        "/exact" => response(
            "200 OK",
            &[("Content-Type", "image/gif")],
            &[GIF, &[0u8; 18]].concat(),
        ),
        "/over" => response(
            "200 OK",
            &[("Content-Type", "image/gif")],
            &[GIF, &[0u8; 19]].concat(),
        ),
        "/svg" => response("200 OK", &[("Content-Type", "image/svg+xml")], b"<svg/>"),
        "/liar" => response("200 OK", &[("Content-Type", "image/png")], GIF),
        "/json" => response(
            "200 OK",
            &[("Content-Type", "application/json")],
            br#"{"title":"x"}"#,
        ),
        "/oembed" => response(
            "200 OK",
            &[("Content-Type", "application/json")],
            br#"{"type":"video","version":"1.0","title":"Video"}"#,
        ),
        "/hang" => return None,
        p if p.starts_with("/to-port/") => {
            let port = p.trim_start_matches("/to-port/");
            response(
                "302 Found",
                &[("Location", &format!("http://127.0.0.1:{port}/i.gif"))],
                b"",
            )
        }
        _ => response("404 Not Found", &[], b""),
    })
}

/// The partitions the test brokers open.
const OPEN: [&str; 3] = ["p", "a", "b"];

fn broker_with(policy: Policy, limits: Limits, roots: Arc<RootCertStore>) -> Broker {
    let b = Broker::with(policy, limits, roots);
    for p in OPEN {
        b.open_partition(p);
    }
    b
}

fn broker() -> Broker {
    broker_with(loopback_policy(), small_limits(), web_pki_roots())
}

fn broker_limits(limits: Limits) -> Broker {
    broker_with(loopback_policy(), limits, web_pki_roots())
}

fn url(u: &str) -> ImageRef<'_> {
    ImageRef::Url(u)
}

/// Names `partition` (making it live) and returns its generation.
fn live(b: &Broker, partition: &str) -> u64 {
    b.open_partition(partition);
    b.opened(partition).unwrap().1
}

/// Entries the cache holds for `partition`.
fn cached(b: &Broker, partition: &str) -> usize {
    lock(&b.state)
        .cache
        .entries
        .keys()
        .filter(|(p, _)| p == partition)
        .count()
}

#[tokio::test]
async fn a_preview_carries_a_handle_not_the_image_url() {
    let base = serve(routes).await;
    let b = broker();
    let preview = b.preview("p", &format!("{base}/page")).await.unwrap();
    assert_eq!(preview.title.as_deref(), Some("T"));
    let handle = preview.image.expect("a handle for og:image");
    assert!(
        !format!("{handle:?}").contains("i.gif"),
        "the handle must not leak the URL"
    );
    let bytes = b.image("p", ImageRef::Handle(&handle)).await.unwrap();
    assert_eq!(bytes.as_slice(), GIF);
}

#[tokio::test]
async fn a_handle_does_not_cross_partitions() {
    let base = serve(routes).await;
    let b = broker();
    let handle = b
        .preview("a", &format!("{base}/page"))
        .await
        .unwrap()
        .image
        .unwrap();
    // b mints its own handle first, so a counter per partition would collide.
    b.preview("b", &format!("{base}/page")).await.unwrap();
    assert_eq!(
        b.image("b", ImageRef::Handle(&handle)).await.err(),
        Some(Failure::ExpiredHandle)
    );
    assert!(b.image("a", ImageRef::Handle(&handle)).await.is_ok());
}

#[tokio::test]
async fn a_second_partition_does_not_evict_the_first() {
    let base = serve(routes).await;
    let b = broker();
    let page = format!("{base}/page");
    let a_handle = b.preview("a", &page).await.unwrap().image.unwrap();
    let b_handle = b.preview("b", &page).await.unwrap().image.unwrap();
    assert_eq!(cached(&b, "a"), 1, "a's preview stays cached");
    assert_eq!(cached(&b, "b"), 1);
    assert_ne!(a_handle, b_handle);
    assert_eq!(
        b.image("a", ImageRef::Handle(&a_handle))
            .await
            .unwrap()
            .as_slice(),
        GIF
    );
    assert_eq!(
        b.image("b", ImageRef::Handle(&b_handle))
            .await
            .unwrap()
            .as_slice(),
        GIF
    );
}

#[tokio::test]
async fn end_partition_drops_its_cache_and_handles_only() {
    let base = serve(routes).await;
    let b = broker();
    let page = format!("{base}/page");
    let a_handle = b.preview("a", &page).await.unwrap().image.unwrap();
    let b_handle = b.preview("b", &page).await.unwrap().image.unwrap();
    b.image("a", ImageRef::Handle(&a_handle)).await.unwrap();
    assert_eq!(cached(&b, "a"), 2);
    let before = lock(&b.state).cache.used;

    b.end_partition("a");
    assert_eq!(cached(&b, "a"), 0);
    assert_eq!(cached(&b, "b"), 1, "b keeps its entries");
    assert!(lock(&b.state).cache.used < before, "the bytes are returned");
    assert!(lock(&b.clients).by_key.keys().all(|k| k.0 != "a"));
    assert_eq!(
        b.image("a", ImageRef::Handle(&a_handle)).await.err(),
        Some(Failure::Unavailable),
        "an ended partition is refused"
    );
    assert!(b.image("b", ImageRef::Handle(&b_handle)).await.is_ok());
    // Opening the partition again starts it afresh, without the old handles.
    b.open_partition("a");
    assert_eq!(
        b.image("a", ImageRef::Handle(&a_handle)).await.err(),
        Some(Failure::ExpiredHandle),
        "a handle does not outlive its partition"
    );
    assert!(b.preview("a", &page).await.unwrap().image.is_some());
}

#[tokio::test]
async fn a_fetch_that_finishes_after_end_partition_is_not_cached() {
    let base = serve(routes).await;
    let b = broker();
    let (page, gif) = (format!("{base}/slow/page"), format!("{base}/slow/i.gif"));
    let slow = async { tokio::join!(b.preview("a", &page), b.image("a", url(&gif))) };
    let end = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        b.end_partition("a");
        // Opened again while the old fetches are still out: a new
        // generation, which the late results must not land in either.
        b.open_partition("a");
        b.preview("a", &format!("{base}/page"))
            .await
            .unwrap()
            .image
            .unwrap()
    };
    let ((late_preview, late_image), handle) = tokio::join!(slow, end);
    let late_preview = late_preview.unwrap();
    assert_eq!(late_preview.title.as_deref(), Some("T"), "still returned");
    assert_eq!(late_preview.image, None, "no handle minted after the end");
    assert_eq!(late_image.unwrap().as_slice(), GIF, "still returned");
    {
        let mut state = lock(&b.state);
        assert_eq!(state.cache.entries.len(), 1, "only the new preview");
        assert!(
            state
                .cache
                .get("a", &format!("preview:{base}/page"))
                .is_some()
        );
    }
    assert_eq!(
        b.image("a", ImageRef::Handle(&handle))
            .await
            .unwrap()
            .as_slice(),
        GIF
    );
}

#[tokio::test]
async fn a_fetch_for_an_ended_partition_leaves_nothing_behind() {
    let base = serve(routes).await;
    let b = broker();
    let gif = format!("{base}/slow/i.gif");
    let slow = b.image("a", url(&gif));
    let end = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        b.end_partition("a");
    };
    let (got, ()) = tokio::join!(slow, end);
    assert_eq!(got.unwrap().as_slice(), GIF);
    let state = lock(&b.state);
    assert!(state.cache.entries.is_empty());
    assert_eq!(state.cache.used, 0);
    assert!(
        !state.live.contains_key("a"),
        "a late result does not revive it"
    );
}

#[tokio::test]
async fn a_redirect_to_a_private_address_is_refused() {
    let base = serve(routes).await;
    let got = broker().image("p", url(&format!("{base}/private"))).await;
    assert_eq!(got.err(), Some(Failure::BlockedDestination));
}

#[tokio::test]
async fn the_redirect_budget_is_exact() {
    let base = serve(routes).await;
    let b = broker();
    // Three hops is the budget: followed.
    assert!(b.image("p", url(&format!("{base}/hop3"))).await.is_ok());
    // One more is refused.
    assert_eq!(
        b.image("p", url(&format!("{base}/loop"))).await.err(),
        Some(Failure::TooManyRedirects)
    );
}

#[tokio::test]
async fn the_byte_ceiling_is_exact() {
    let base = serve(routes).await;
    let b = broker();
    // image_bytes is 32: exactly 32 is served, 33 refused.
    assert_eq!(
        b.image("p", url(&format!("{base}/exact")))
            .await
            .unwrap()
            .len(),
        32
    );
    assert_eq!(
        b.image("p", url(&format!("{base}/over"))).await.err(),
        Some(Failure::Oversized)
    );
}

#[tokio::test]
async fn types_are_checked_declared_and_sniffed() {
    let base = serve(routes).await;
    let b = broker();
    for path in ["/svg", "/liar", "/page"] {
        assert_eq!(
            b.image("p", url(&format!("{base}{path}"))).await.err(),
            Some(Failure::WrongType),
            "{path}"
        );
    }
    // JSON that is not an oEmbed document is not a preview.
    assert_eq!(
        b.preview("p", &format!("{base}/json")).await.err(),
        Some(Failure::WrongType)
    );
    let oembed = b.preview("p", &format!("{base}/oembed")).await.unwrap();
    assert_eq!(oembed.title.as_deref(), Some("Video"));
}

#[test]
fn sniffing_reads_each_raster_signature() {
    let png = b"\x89PNG\r\n\x1a\n....";
    let webp = b"RIFF\0\0\0\0WEBPVP8 ";
    let avif = b"\0\0\0\x1cftypavif";
    assert_eq!(sniff_image(png), Some("image/png"));
    assert_eq!(sniff_image(&[0xff, 0xd8, 0xff, 0xe0]), Some("image/jpeg"));
    assert_eq!(sniff_image(GIF), Some("image/gif"));
    assert_eq!(sniff_image(webp), Some("image/webp"));
    assert_eq!(sniff_image(avif), Some("image/avif"));
    assert_eq!(sniff_image(b"BM...."), Some("image/bmp"));
    assert_eq!(sniff_image(b"<svg/>"), None);
    assert_eq!(
        sniff_image(b"RIFF"),
        None,
        "short input is not indexed past"
    );
    assert_eq!(sniff_image(b""), None);
}

#[tokio::test]
async fn the_deadline_bounds_a_response_that_never_comes() {
    let base = serve(routes).await;
    let limits = Limits {
        image_deadline: Duration::from_millis(200),
        ..small_limits()
    };
    let b = broker_limits(limits);
    let got = b.image("p", url(&format!("{base}/hang"))).await;
    assert_eq!(got.err(), Some(Failure::Unavailable));
}

#[tokio::test]
async fn fetch_deadline_includes_the_wait_for_a_permit() {
    // Real time with a short deadline: this crate's tokio has no test-util.
    let limits = Limits {
        image_deadline: Duration::from_millis(200),
        ..small_limits()
    };
    let b = broker_limits(limits);
    let _held = b
        .gate
        .acquire_many(u32::try_from(MAX_CONCURRENT).unwrap())
        .await
        .unwrap();
    let generation = live(&b, "p");
    let fetch = b.fetch(
        "p",
        generation,
        "http://127.0.0.1:1/",
        Want::Image,
        "image:http://127.0.0.1:1/",
    );
    tokio::pin!(fetch);
    // Past the image deadline with every permit held, the call must give up.
    let got = tokio::time::timeout(limits.image_deadline + Duration::from_secs(1), &mut fetch)
        .await
        .expect("fetch must end by its own deadline, not wait on the gate");
    assert_eq!(got.err(), Some(Failure::Unavailable));
}

#[test]
fn overlong_og_image_is_dropped() {
    let page = |img: &str| Fetched {
        body: format!(r#"<meta property="og:image" content="{img}">"#).into_bytes(),
        content_type: "text/html".into(),
        url: Url::parse("https://example.com/p").unwrap(),
    };
    let long = format!("/{}", "a".repeat(3000));
    assert_eq!(reduce_page(&page(&long)).unwrap().image_url, None);
    let short = format!("/{}", "a".repeat(200));
    assert!(reduce_page(&page(&short)).unwrap().image_url.is_some());
}

#[test]
fn preview_fields_are_capped() {
    let long = "x".repeat(MAX_FIELD_CHARS + 10);
    let t = parse_og_tags(&format!(
        r#"<meta property="og:title" content="{long}"><meta property="og:site_name" content="{long}">"#
    ));
    assert_eq!(t.title.unwrap().chars().count(), MAX_FIELD_CHARS);
    assert_eq!(t.site_name.unwrap().chars().count(), MAX_FIELD_CHARS);
    let oembed = format!(r#"{{"type":"rich","version":"1.0","title":"{long}"}}"#);
    let data = parse_oembed(oembed.as_bytes()).unwrap();
    assert_eq!(data.title.unwrap().chars().count(), MAX_FIELD_CHARS);
}

#[tokio::test]
async fn the_aggregate_budget_refuses_a_read_that_would_exceed_it() {
    let base = serve(routes).await;
    let limits = Limits {
        in_flight_bytes: 13, // one byte short of the 14-byte GIF
        ..small_limits()
    };
    let b = broker_limits(limits);
    assert_eq!(
        b.image("p", url(&format!("{base}/i.gif"))).await.err(),
        Some(Failure::Oversized)
    );
    assert_eq!(
        b.in_flight.used.load(Ordering::Acquire),
        0,
        "reservations are returned"
    );
}

// --- Wiring: resolver, proxy, ports, schemes ---------------------------------

#[tokio::test]
async fn a_client_dials_only_through_the_vetted_resolver() {
    let base = serve(routes).await;
    let port = port_of(&base);
    let b = broker();
    // `.invalid` never resolves (RFC 6761): only the vetted answer can
    // reach the loopback server.
    let named = Url::parse(&format!("http://name.invalid:{port}/i.gif")).unwrap();
    let vetted = [SocketAddr::from((Ipv4Addr::LOCALHOST, port))];
    let client = b.build_client(&named, &vetted).unwrap();
    let resp = client.get(named).send().await.unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    assert_eq!(resp.bytes().await.unwrap().as_ref(), GIF);
    let other = Url::parse(&format!("http://other.invalid:{port}/i.gif")).unwrap();
    assert!(
        client.get(other).send().await.is_err(),
        "another name on the same client must not resolve"
    );
    // A client for an IP literal resolves nothing at all.
    let literal = Url::parse(&format!("{base}/i.gif")).unwrap();
    let client = b.build_client(&literal, &vetted).unwrap();
    assert!(client.get(literal).send().await.is_ok());
    let by_name = format!("http://localhost:{port}/i.gif");
    assert!(client.get(by_name).send().await.is_err());
}

/// The variable that tells `proxy_child` which side of the check to run.
const PROXY_CHILD: &str = "OWNCORD_BROKER_PROXY_CHILD";

/// Run by `proxy_variables_are_ignored` in a child process with the proxy
/// variables set; environment variables are process-wide, so setting them
/// here would race every other test (and `set_var` is unsafe).
#[tokio::test]
// ast-grep-ignore: ignored-test (see above)
#[ignore = "run by proxy_variables_are_ignored in a child process"]
async fn proxy_child() {
    let Ok(mode) = std::env::var(PROXY_CHILD) else {
        return;
    };
    let base = serve(routes).await;
    let port = port_of(&base);
    let named = Url::parse(&format!("http://name.invalid:{port}/i.gif")).unwrap();
    if mode == "control" {
        // A client that reads the environment, showing the variables work.
        let client = reqwest::Client::builder()
            .tls_backend_preconfigured(web_pki_config(web_pki_roots()).unwrap())
            .build()
            .unwrap();
        let _ = client.get(named).send().await;
        return;
    }
    let b = broker();
    let got = b.image("p", url(&format!("{base}/i.gif"))).await.unwrap();
    assert_eq!(got.as_slice(), GIF);
    let vetted = [SocketAddr::from((Ipv4Addr::LOCALHOST, port))];
    let client = b.build_client(&named, &vetted).unwrap();
    assert_eq!(
        client.get(named).send().await.unwrap().status().as_u16(),
        200
    );
}

#[test]
fn proxy_variables_are_ignored() {
    use std::io::{Read, Write};
    use std::sync::mpsc::sync_channel;

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy_addr = listener.local_addr().unwrap();
    let proxy = format!("http://{proxy_addr}");
    // Each connection's first bytes, in accept order.
    let (tx, rx) = sync_channel::<String>(16);
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { return };
            let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = [0u8; 64];
            let n = conn.read(&mut buf).unwrap_or(0);
            if tx
                .send(String::from_utf8_lossy(&buf[..n]).into_owned())
                .is_err()
            {
                return;
            }
        }
    });
    let run = |mode: &str| {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "broker::tests::proxy_child",
                "--ignored",
                "--test-threads=1",
            ])
            // Removals first: Windows names are case-insensitive, so removing
            // `http_proxy` after setting `HTTP_PROXY` would remove both.
            .env_remove("http_proxy")
            .env_remove("https_proxy")
            .env_remove("all_proxy")
            .env_remove("NO_PROXY")
            .env_remove("no_proxy")
            .env(PROXY_CHILD, mode)
            .env("HTTP_PROXY", &proxy)
            .env("HTTPS_PROXY", &proxy)
            .env("ALL_PROXY", &proxy)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "{mode} child failed:\n{stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };

    run("broker");
    // A sentinel after the child exited: the proxy accepts in order, so
    // anything the broker sent it would arrive first.
    std::net::TcpStream::connect(proxy_addr)
        .unwrap()
        .write_all(b"SENTINEL")
        .unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        "SENTINEL",
        "the broker must not connect to the proxy"
    );

    run("control");
    let first = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(
        first.starts_with("GET ") || first.starts_with("CONNECT "),
        "the control client should have used the proxy, got {first:?}"
    );
}

/// The one port `port_pinned_policy` allows; only the test below sets it.
static ALLOWED_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

#[tokio::test]
async fn a_redirect_to_another_port_is_refused() {
    let base = serve(routes).await;
    let other = serve(routes).await;
    ALLOWED_PORT.store(port_of(&base), Ordering::SeqCst);
    let policy = Policy {
        port_allowed: |port| port == ALLOWED_PORT.load(Ordering::SeqCst),
        ..loopback_policy()
    };
    let b = broker_with(policy, small_limits(), web_pki_roots());
    assert!(b.image("p", url(&format!("{base}/hop1"))).await.is_ok());
    assert_eq!(
        b.image("p", url(&format!("{base}/to-port/{}", port_of(&other))))
            .await
            .err(),
        Some(Failure::BlockedDestination),
        "the other port is a live server: only the policy refuses it"
    );
    assert_eq!(
        b.image("p", url(&format!("{other}/i.gif"))).await.err(),
        Some(Failure::BlockedDestination)
    );
}

// --- Web PKI (EXT-4) --------------------------------------------------------

/// Serve `route` over TLS with a fresh self-signed certificate for
/// 127.0.0.1. Returns the base URL and the certificate.
async fn serve_tls(route: Route) -> (String, CertificateDer<'static>) {
    use rustls::ServerConfig;
    use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};
    let ck = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
    let cert = ck.cert.der().clone();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(ck.signing_key.serialize_der()));
    let mut config = ServerConfig::builder_with_provider(crypto_provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert.clone()], key)
        .unwrap();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!(
        "https://127.0.0.1:{}",
        listener.local_addr().unwrap().port()
    );
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else {
                return;
            };
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if let Ok(mut tls) = acceptor.accept(sock).await {
                    answer(&mut tls, route).await;
                }
            });
        }
    });
    (base, cert)
}

/// A root store holding only `cert`.
fn trusting(cert: CertificateDer<'static>) -> Arc<RootCertStore> {
    let mut roots = RootCertStore::empty();
    roots.add(cert).unwrap();
    Arc::new(roots)
}

#[tokio::test]
async fn only_the_configured_roots_are_trusted() {
    let (base, cert) = serve_tls(routes).await;
    let gif = format!("{base}/i.gif");
    // The production roots: a self-signed server is refused.
    assert_eq!(
        broker().image("p", url(&gif)).await.err(),
        Some(Failure::Unavailable)
    );
    // The same server with its certificate as the only root: fetched. So
    // the refusal above is the certificate check, nothing else.
    let b = broker_with(loopback_policy(), small_limits(), trusting(cert));
    assert_eq!(b.image("p", url(&gif)).await.unwrap().as_slice(), GIF);
}

#[tokio::test]
async fn a_redirect_from_https_to_http_is_refused() {
    let (tls, cert) = serve_tls(routes).await;
    let plain = serve(routes).await;
    let https_only = Policy {
        allow_http: false,
        ..loopback_policy()
    };
    let b = broker_with(https_only, small_limits(), trusting(cert));
    assert!(b.image("p", url(&format!("{tls}/hop1"))).await.is_ok());
    assert_eq!(
        b.image("p", url(&format!("{tls}/to-port/{}", port_of(&plain))))
            .await
            .err(),
        Some(Failure::BlockedDestination),
        "the http target is a live server: only the scheme rule refuses it"
    );
}

// --- Partitions, permits and handles ------------------------------------------

#[tokio::test]
async fn a_call_after_end_partition_is_refused_and_leaves_nothing() {
    let base = serve(routes).await;
    let b = broker();
    b.end_partition("a");
    assert_eq!(
        b.image("a", url(&format!("{base}/i.gif"))).await.err(),
        Some(Failure::Unavailable)
    );
    assert_eq!(
        b.preview("a", &format!("{base}/page")).await.err(),
        Some(Failure::Unavailable)
    );
    assert_eq!(
        b.preview("never-opened", &format!("{base}/page"))
            .await
            .err(),
        Some(Failure::Unavailable)
    );
    assert_eq!(cached(&b, "a"), 0);
    assert!(lock(&b.clients).by_key.is_empty(), "no client was built");
    assert!(!lock(&b.state).live.contains_key("a"), "not reopened");
}

#[tokio::test]
async fn queued_duplicates_are_answered_from_the_cache() {
    let (base, accepted) = serve_counted(routes).await;
    let b = broker();
    // One process-wide permit left: the duplicates queue behind the first.
    let _held = b
        .gate
        .acquire_many(u32::try_from(MAX_CONCURRENT - 1).unwrap())
        .await
        .unwrap();
    let gif = format!("{base}/slow/i.gif");
    let (x, y, z) = tokio::join!(
        b.image("p", url(&gif)),
        b.image("p", url(&gif)),
        b.image("p", url(&gif))
    );
    for got in [x, y, z] {
        assert_eq!(got.unwrap().as_slice(), GIF);
    }
    assert_eq!(accepted.load(Ordering::SeqCst), 1, "downloaded once");
}

#[tokio::test]
async fn one_partition_cannot_take_every_permit() {
    let (hang, hung) = serve_counted(routes).await;
    let base = serve(routes).await;
    let limits = Limits {
        image_deadline: Duration::from_secs(1),
        ..small_limits()
    };
    let b = broker_limits(limits);
    let stuck = format!("{hang}/hang");
    let flood =
        futures_util::future::join_all((0..MAX_CONCURRENT).map(|_| b.image("a", url(&stuck))));
    let other = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        let got = tokio::time::timeout(
            Duration::from_millis(500),
            b.image("b", url(&format!("{base}/i.gif"))),
        )
        .await
        .expect("b must not wait for a's fetches");
        assert_eq!(got.unwrap().as_slice(), GIF);
        hung.load(Ordering::SeqCst)
    };
    let (flooded, in_flight) = tokio::join!(flood, other);
    assert_eq!(
        in_flight, MAX_CONCURRENT_PER_PARTITION,
        "a's share, no more"
    );
    assert!(flooded.iter().all(|r| r.is_err()));
}

#[tokio::test]
async fn the_same_image_keeps_its_handle() {
    let base = serve(routes).await;
    let b = broker();
    let page = format!("{base}/page");
    let first = b.preview("p", &page).await.unwrap().image.unwrap();
    let again = b.preview("p", &page).await.unwrap().image.unwrap();
    assert_eq!(first, again);
    let state = lock(&b.state);
    let handles = &state.live.get("p").unwrap().handles;
    assert_eq!(handles.by_id.len(), 1);
    assert_eq!(handles.order.len(), 1);
}

#[test]
fn a_forgotten_handle_frees_its_url() {
    let mut h = Handles::new();
    for i in 0..=MAX_HANDLES {
        h.insert(format!("h{i}"), format!("https://x/{i}"));
    }
    assert_eq!(h.by_id.len(), MAX_HANDLES);
    assert_eq!(h.by_url.len(), MAX_HANDLES);
    assert!(!h.by_url.contains_key("https://x/0"));
}

#[tokio::test]
async fn a_returned_body_holds_no_spare_capacity() {
    let base = serve(routes).await;
    let bytes = broker()
        .image("p", url(&format!("{base}/i.gif")))
        .await
        .unwrap();
    assert_eq!(bytes.capacity(), bytes.len());
}

// --- Budgets and cache ------------------------------------------------------

#[test]
fn the_byte_budget_boundary() {
    let budget = ByteBudget::new(10);
    assert!(budget.try_reserve(10), "exactly the budget fits");
    assert!(!budget.try_reserve(1), "one byte past it does not");
    budget.release(10);
    let mut r = Reservation {
        budget: &budget,
        held: 0,
    };
    assert!(r.grow(4));
    assert!(r.grow(6));
    assert!(!r.grow(1));
    drop(r);
    assert_eq!(budget.used.load(Ordering::Acquire), 0);
}

fn image(n: usize) -> Cached {
    Cached::Image(Arc::new(vec![0; n]))
}

#[test]
fn the_cache_key_includes_the_partition() {
    let mut cache = ByteCache::new(1024);
    cache.put("server-a", "image:https://x/y.png", image(8));
    assert!(cache.get("server-a", "image:https://x/y.png").is_some());
    assert!(
        cache.get("server-b", "image:https://x/y.png").is_none(),
        "another partition must never be served this entry"
    );
}

#[test]
fn eviction_is_byte_weighted_lru() {
    let mut cache = ByteCache::new(100);
    cache.put("p", "a", image(40));
    cache.put("p", "b", image(40));
    cache.get("p", "a"); // b is now least recently used
    // Each entry also pays 2 x ("p" + key) = 4 bytes for its key.
    cache.put("p", "c", image(40)); // 132 > 100: evict b
    assert!(cache.get("p", "a").is_some());
    assert!(cache.get("p", "b").is_none());
    assert!(cache.get("p", "c").is_some());
    assert_eq!(cache.used, 88);
    cache.put("p", "huge", image(101)); // larger than the whole budget
    assert!(cache.get("p", "huge").is_none());
    assert_eq!(cache.used, 88);
    cache.put("p", "fill", image(2)); // 2 + 2 x 5: exactly at budget
    assert_eq!(cache.used, 100);
    assert!(cache.get("p", "a").is_some() && cache.get("p", "c").is_some());
}

#[test]
fn the_byte_budget_is_shared_across_partitions() {
    let mut cache = ByteCache::new(100);
    cache.put("a", "k", image(60));
    cache.put("b", "k", image(60)); // 128 > 100: a's older entry goes
    assert!(cache.get("a", "k").is_none());
    assert!(cache.get("b", "k").is_some());
    assert_eq!(cache.used, 64);
}

#[test]
fn the_entry_count_is_capped_oldest_first() {
    let mut cache = ByteCache::new(1024);
    cache.max_entries = 3;
    for k in ["1", "2", "3"] {
        cache.put("p", k, image(1));
    }
    cache.get("p", "1"); // 2 is now the oldest
    cache.put("p", "4", image(1));
    assert_eq!(cache.entries.len(), 3);
    assert_eq!(cache.order.len(), 3, "the index follows the entries");
    assert!(cache.get("p", "2").is_none());
    assert!(cache.get("p", "1").is_some());
    assert_eq!(cache.used, 3 * (1 + 4));
}

#[test]
fn dropping_a_partition_keeps_the_others() {
    let mut cache = ByteCache::new(1024);
    cache.put("a", "1", image(8));
    cache.put("a", "2", image(8));
    cache.put("b", "1", image(8));
    cache.drop_partition("a");
    assert_eq!(cache.used, 8 + 4);
    assert!(cache.get("a", "1").is_none());
    assert!(cache.get("b", "1").is_some());
}

#[test]
fn keys_count_towards_the_byte_budget() {
    let mut cache = ByteCache::new(10_000);
    let long = "k".repeat(1000);
    cache.put("p", &long, image(1));
    assert_eq!(
        cache.used,
        1 + 2 * 1001,
        "both copies of the key are paid for"
    );
    cache.put("p", &long, image(3)); // a replacement frees the old weight
    assert_eq!(cache.used, 3 + 2 * 1001);
    for i in 0..10 {
        cache.put("p", &format!("{i}{long}"), image(1));
    }
    assert!(cache.used <= 10_000, "long keys alone evict entries");
    assert!(cache.get("p", &long).is_none());
}

#[tokio::test]
async fn an_overlong_url_is_refused_before_any_work() {
    let b = broker();
    b.open_partition("p");
    let url = format!("https://example.com/{}", "a".repeat(2048));
    assert_eq!(
        b.preview("p", &url).await.err(),
        Some(Failure::BlockedDestination)
    );
    assert_eq!(
        b.image("p", ImageRef::Url(&url)).await.err(),
        Some(Failure::BlockedDestination)
    );
    assert!(lock(&b.state).cache.entries.is_empty());
}

#[tokio::test]
async fn opening_another_partition_clears_nothing() {
    let b = broker();
    b.open_partition("old");
    lock(&b.state).cache.put("old", "k", image(8));
    b.open_partition("new");
    assert_eq!(
        b.preview("new", "").await.err(),
        Some(Failure::BlockedDestination)
    );
    assert_eq!(
        cached(&b, "old"),
        1,
        "opening another partition clears nothing"
    );
}

// --- The User-Agent ---------------------------------------------

#[test]
fn the_user_agent_is_a_crawler_token_with_no_owncord_version() {
    assert!(USER_AGENT.starts_with("facebookexternalhit/"));
    assert!(!USER_AGENT.to_ascii_lowercase().contains("owncord"));
    assert!(!USER_AGENT.contains(env!("CARGO_PKG_VERSION")));
}

// --- parse_og_tags ---------------------------------------------------------

#[test]
fn og_extracts_title_description_image_site_name() {
    let t = parse_og_tags(
        r#"<html><head>
            <meta property="og:title" content="My Page">
            <meta property="og:description" content="A page description">
            <meta property="og:image" content="https://example.com/img.jpg">
            <meta property="og:site_name" content="Example">
            </head></html>"#,
    );
    assert_eq!(t.title.as_deref(), Some("My Page"));
    assert_eq!(t.description.as_deref(), Some("A page description"));
    assert_eq!(t.image.as_deref(), Some("https://example.com/img.jpg"));
    assert_eq!(t.site_name.as_deref(), Some("Example"));
}

#[test]
fn og_falls_back_to_title_element() {
    let t = parse_og_tags("<html><head><title>Fallback Title</title></head></html>");
    assert_eq!(t.title.as_deref(), Some("Fallback Title"));
}

#[test]
fn og_falls_back_to_meta_description() {
    let t =
        parse_og_tags(r#"<html><head><meta name="description" content="Meta desc"></head></html>"#);
    assert_eq!(t.description.as_deref(), Some("Meta desc"));
}

#[test]
fn og_returns_nothing_when_there_is_no_metadata() {
    assert_eq!(
        parse_og_tags("<html><head></head><body>Hello</body></html>"),
        OgTags::default()
    );
}

#[test]
fn og_accepts_reversed_attribute_order() {
    let t = parse_og_tags(r#"<meta content="Reversed Title" property="og:title">"#);
    assert_eq!(t.title.as_deref(), Some("Reversed Title"));
}

#[test]
fn og_tag_and_attribute_names_are_case_insensitive() {
    let t = parse_og_tags(r#"<META PROPERTY="og:title" CONTENT="Upper Case">"#);
    assert_eq!(t.title.as_deref(), Some("Upper Case"));
}

#[test]
fn og_trims_the_title_element() {
    let t = parse_og_tags("<title>  Spaced Title  </title>");
    assert_eq!(t.title.as_deref(), Some("Spaced Title"));
}

#[test]
fn og_ignores_meta_like_text_in_comments_and_scripts() {
    let t = parse_og_tags(
        r#"<html><head>
            <!-- <meta property="og:title" content="Commented Out"> -->
            <script>var s = '<meta property="og:title" content="In Script">';</script>
            <style>/* <meta property="og:title" content="In Style"> */</style>
            </head></html>"#,
    );
    assert_eq!(t.title, None);
}

#[test]
fn og_first_element_in_document_order_wins() {
    let t = parse_og_tags(
        r#"<meta property="og:title" content="First"><meta property="og:title" content="Second">"#,
    );
    assert_eq!(t.title.as_deref(), Some("First"));
}

#[test]
fn og_property_beats_name_and_an_empty_content_is_kept() {
    let t = parse_og_tags(
        r#"<meta name="og:title" content="By Name"><meta property="og:title" content="">
               <title>Doc</title>"#,
    );
    assert_eq!(
        t.title.as_deref(),
        Some(""),
        "empty content is a value, not absent"
    );
}

#[test]
fn og_a_match_without_content_falls_through_to_the_next_name() {
    let t = parse_og_tags(
        r#"<meta property="og:description"><meta name="description" content="Plain">"#,
    );
    assert_eq!(t.description.as_deref(), Some("Plain"));
}

#[test]
fn og_decodes_entities_and_reads_image_dimensions() {
    let t = parse_og_tags(
        r#"<title>A &amp; B</title><meta property="og:image:width" content="1200">
               <meta property="og:image:height" content=" 630 ">"#,
    );
    assert_eq!(t.title.as_deref(), Some("A & B"));
    assert_eq!((t.image_width, t.image_height), (Some(1200), Some(630)));
}

// --- Connection reuse ----------------------------------------------------------

/// A keep-alive server that answers every request on a connection with the
/// GIF and counts the connections it accepted.
async fn serve_keep_alive() -> (String, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let accepted = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&accepted);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            count.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/gif\r\nContent-Length: {}\r\n\r\n",
                    GIF.len()
                );
                let resp = [head.as_bytes(), GIF].concat();
                while sock.read(&mut buf).await.unwrap_or(0) > 0 {
                    if sock.write_all(&resp).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (base, accepted)
}

#[tokio::test]
async fn fetches_from_one_host_share_a_connection() {
    let (base, accepted) = serve_keep_alive().await;
    let b = broker();
    for i in 0..3 {
        let got = b.image("p", url(&format!("{base}/{i}.gif"))).await;
        assert_eq!(got.unwrap().as_slice(), GIF);
    }
    assert_eq!(accepted.load(Ordering::SeqCst), 1, "one connection, reused");
}

#[tokio::test]
async fn partitions_never_share_a_connection() {
    let (base, accepted) = serve_keep_alive().await;
    let b = broker();
    b.image("a", url(&format!("{base}/1.gif"))).await.unwrap();
    b.image("b", url(&format!("{base}/2.gif"))).await.unwrap();
    b.image("a", url(&format!("{base}/3.gif"))).await.unwrap();
    assert_eq!(
        accepted.load(Ordering::SeqCst),
        2,
        "each partition dials its own; a's connection survives b's fetch"
    );
}

const ADDR: &str = "93.184.216.34:443";

fn host(i: usize) -> Url {
    Url::parse(&format!("https://h{i}.example.com/")).unwrap()
}

fn key(partition: &str, i: usize, addr: SocketAddr) -> ClientKey {
    (
        partition.to_owned(),
        format!("h{i}.example.com"),
        443,
        vec![addr],
    )
}

#[test]
fn a_changed_address_set_gets_its_own_client() {
    let b = broker();
    let g = live(&b, "p");
    let url = Url::parse("https://cdn.example.com/x.gif").unwrap();
    let a: SocketAddr = ADDR.parse().unwrap();
    let c: SocketAddr = "93.184.216.35:443".parse().unwrap();
    b.client_for("p", g, &url, vec![a]).unwrap();
    b.client_for("p", g, &url, vec![a]).unwrap();
    assert_eq!(lock(&b.clients).by_key.len(), 1);
    b.client_for("p", g, &url, vec![c, a]).unwrap();
    b.client_for("p", g, &url, vec![a, c]).unwrap();
    assert_eq!(
        lock(&b.clients).by_key.len(),
        2,
        "a new answer is a new client; the order of the answer is not"
    );
}

#[test]
fn the_client_cache_is_bounded_oldest_first() {
    let b = broker();
    let g = live(&b, "p");
    let addr: SocketAddr = ADDR.parse().unwrap();
    for i in 0..=MAX_CLIENTS {
        b.client_for("p", g, &host(i), vec![addr]).unwrap();
    }
    let clients = lock(&b.clients);
    assert_eq!(clients.by_key.len(), MAX_CLIENTS);
    assert_eq!(clients.order.len(), MAX_CLIENTS);
    assert!(!clients.by_key.contains_key(&key("p", 0, addr)));
}

#[test]
fn a_fetch_for_an_ended_partition_leaves_no_client_behind() {
    let b = broker();
    let old = live(&b, "p");
    b.end_partition("p");
    let addr: SocketAddr = ADDR.parse().unwrap();
    b.client_for("p", old, &host(0), vec![addr]).unwrap();
    assert!(
        lock(&b.clients).by_key.is_empty(),
        "a late hop of an ended partition must not seed the pool"
    );
    // Named again: a new generation, and the old one still pools nothing.
    let new = live(&b, "p");
    assert_ne!(old, new);
    b.client_for("p", old, &host(1), vec![addr]).unwrap();
    assert!(lock(&b.clients).by_key.is_empty());
    b.client_for("p", new, &host(1), vec![addr]).unwrap();
    assert_eq!(lock(&b.clients).by_key.len(), 1);
}

#[test]
fn end_partition_drops_only_its_clients() {
    let b = broker();
    let ga = live(&b, "a");
    let gb = live(&b, "b");
    let addr: SocketAddr = ADDR.parse().unwrap();
    b.client_for("a", ga, &host(0), vec![addr]).unwrap();
    b.client_for("b", gb, &host(0), vec![addr]).unwrap();
    assert_eq!(lock(&b.clients).by_key.len(), 2, "one per partition");
    b.end_partition("a");
    let clients = lock(&b.clients);
    assert_eq!(clients.by_key.len(), 1);
    assert!(clients.by_key.contains_key(&key("b", 0, addr)));
    assert_eq!(clients.order.len(), 1);
}

#[test]
fn a_used_client_moves_to_the_back_of_the_eviction_order() {
    let b = broker();
    let g = live(&b, "p");
    let addr: SocketAddr = ADDR.parse().unwrap();
    for i in 0..MAX_CLIENTS {
        b.client_for("p", g, &host(i), vec![addr]).unwrap();
    }
    b.client_for("p", g, &host(0), vec![addr]).unwrap();
    b.client_for("p", g, &host(MAX_CLIENTS), vec![addr])
        .unwrap();
    let clients = lock(&b.clients);
    assert!(clients.by_key.contains_key(&key("p", 0, addr)));
    assert!(!clients.by_key.contains_key(&key("p", 1, addr)));
}
