//! The download of the public server list, and how its file is read.

#![allow(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::*;

/// The longest list [`small_limits`] lets through, in bytes.
const LIST_CAP: usize = 1024;

fn row(host: &str) -> serde_json::Value {
    serde_json::json!({
        "host": host,
        "name": "Game Night",
        "description": "Board games.",
        "tags": ["gaming"],
        "languages": ["en"],
        "region": "EU",
        "registration": "open",
        "icon_hash": "",
        "cert_sha256": "",
        "protocol_epoch": 2,
        "status": "online",
    })
}

fn list_of(rows: &[serde_json::Value]) -> Vec<u8> {
    let list = serde_json::json!({ "schema": 1, "generated_at": "", "servers": rows });
    list.to_string().into_bytes()
}

/// A list of one row, padded with spaces to `len` bytes.
fn padded(len: usize) -> Vec<u8> {
    let mut list = list_of(&[row("games.example")]);
    list.resize(len, b' ');
    list
}

fn list_routes(path: &str) -> Option<Vec<u8>> {
    const TEXT: [(&str, &str); 1] = [("Content-Type", "text/plain; charset=utf-8")];
    const JSON: [(&str, &str); 1] = [("Content-Type", "application/json")];
    const HTML: [(&str, &str); 1] = [("Content-Type", "text/html")];
    let list = || list_of(&[row("games.example")]);
    Some(match path {
        "/text" => response("200 OK", &TEXT, &list()),
        "/json" => response("200 OK", &JSON, &list()),
        "/moved" => response("302 Found", &[("Location", "/text")], b""),
        "/private" => response("302 Found", &[("Location", "http://10.0.0.1/")], b""),
        "/html" => response("200 OK", &HTML, &list()),
        "/other-format" => response("200 OK", &JSON, br#"{"schema":2,"servers":[]}"#),
        "/prose" => response("200 OK", &TEXT, b"404: Not Found"),
        "/exact" => response("200 OK", &TEXT, &padded(LIST_CAP)),
        "/over" => response("200 OK", &TEXT, &padded(LIST_CAP + 1)),
        "/over-untold" => {
            let mut raw =
                b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/plain\r\n\r\n"
                    .to_vec();
            raw.extend(padded(LIST_CAP + 1));
            raw
        }
        "/hang" => return None,
        _ => response("404 Not Found", &[], b""),
    })
}

#[tokio::test]
async fn the_list_is_read_as_text_and_as_json() {
    let base = serve(list_routes).await;
    let b = broker();
    for path in ["/text", "/json", "/moved", "/exact"] {
        let rows = b.server_list(&format!("{base}{path}")).await.unwrap();
        let hosts: Vec<_> = rows.iter().map(|r| r.host.as_str()).collect();
        assert_eq!(hosts, ["games.example"], "{path}");
    }
}

#[tokio::test]
async fn what_is_no_list_is_refused() {
    let base = serve(list_routes).await;
    let b = broker();
    for (path, why) in [
        ("/html", Failure::WrongType),
        ("/other-format", Failure::WrongType),
        ("/prose", Failure::WrongType),
        ("/over", Failure::Oversized),
        ("/over-untold", Failure::Oversized),
        ("/gone", Failure::Unavailable),
        ("/private", Failure::BlockedDestination),
        ("/hang", Failure::Unavailable),
    ] {
        let answer = b.server_list(&format!("{base}{path}")).await;
        assert_eq!(answer.unwrap_err(), why, "{path}");
    }
}

#[tokio::test]
async fn the_list_leaves_the_partitions_of_the_servers_alone() {
    let (base, accepted) = serve_counted(list_routes).await;
    let b = broker();
    for _ in 0..2 {
        b.server_list(&format!("{base}/text")).await.unwrap();
    }
    assert_eq!(accepted.load(Ordering::SeqCst), 2, "nothing is kept");
    assert!(
        lock(&b.clients).by_key.is_empty(),
        "no connection is shared"
    );
    assert_eq!(b.in_flight.used.load(Ordering::SeqCst), 0);
    let state = lock(&b.state);
    assert!(!state.live.contains_key("server-list"));
}

/// Everything the one request to a fresh server says before its blank line.
async fn head_of(ask: impl AsyncFnOnce(Broker, String)) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 4096];
        let n = sock.read(&mut buf).await.unwrap();
        sock.write_all(&response("404 Not Found", &[], b""))
            .await
            .unwrap();
        String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase()
    });
    ask(broker(), base).await;
    seen.await.unwrap()
}

#[tokio::test]
async fn the_request_names_the_app_and_no_version() {
    let head = head_of(async |b, base| {
        let _ = b.server_list(&format!("{base}/list")).await;
    });
    let head = head.await;
    assert!(head.contains("user-agent: owncord\r\n"), "{head}");
    assert!(head.contains("accept: application/json, text/plain\r\n"));
    assert_eq!(head.matches("user-agent:").count(), 1, "{head}");
}

#[tokio::test]
async fn a_picture_is_still_asked_for_as_a_crawler() {
    let head = head_of(async |b, base| {
        let _ = b.image("p", url(&format!("{base}/i.gif"))).await;
    });
    let wanted = format!("user-agent: {USER_AGENT}\r\n").to_ascii_lowercase();
    let head = head.await;
    assert!(head.contains(&wanted), "{head}");
}

#[test]
fn good_rows_survive_beside_damaged_ones() {
    let mut mistyped = row("b.example");
    mistyped["tags"] = serde_json::json!("gaming");
    let mut short = row("c.example");
    short.as_object_mut().unwrap().remove("status");
    let rows = [
        row("a.example"),
        serde_json::Value::Null,
        mistyped,
        short,
        serde_json::json!("d.example"),
        row("e.example"),
    ];
    let read = parse_server_list(&list_of(&rows)).unwrap();
    let hosts: Vec<_> = read.iter().map(|r| r.host.as_str()).collect();
    assert_eq!(hosts, ["a.example", "e.example"]);
}

#[test]
fn a_list_cut_off_anywhere_is_refused() {
    let list = list_of(&[row("a.example")]);
    for end in 0..list.len() {
        assert_eq!(parse_server_list(&list[..end]), None, "{end}");
    }
}

#[test]
fn a_very_long_list_is_cut() {
    let list = list_of(&vec![row("a.example"); 5001]);
    assert_eq!(parse_server_list(&list).unwrap().len(), 5000);
}
