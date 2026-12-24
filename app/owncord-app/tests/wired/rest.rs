//! A plain HTTP server that keeps what it was asked.

use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

/// One request: `"METHOD /path?query"` and its body, `null` without one.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub line: String,
    pub body: Value,
}

#[derive(Default)]
struct Told {
    asked: Vec<Asked>,
    /// What a request that starts with this line gets, newest last.
    answers: Vec<(String, u16, Value)>,
}

#[derive(Clone)]
pub struct Rest {
    pub port: u16,
    told: Arc<Mutex<Told>>,
}

impl Rest {
    /// Listens until the runtime ends; every request that [`Self::answer`]
    /// names nothing for gets an empty object.
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let told = Arc::new(Mutex::new(Told::default()));
        let kept = Arc::clone(&told);
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, Arc::clone(&kept)));
            }
        });
        Self { port, told }
    }

    /// A request whose line starts with `line` gets `status` and `body`.
    pub fn answer(&self, line: &str, status: u16, body: Value) {
        let mut told = self.told.lock().unwrap();
        told.answers.push((line.to_owned(), status, body));
    }

    pub fn asked(&self) -> Vec<Asked> {
        self.told.lock().unwrap().asked.clone()
    }

    /// The bodies of the requests with this line.
    pub fn bodies(&self, line: &str) -> Vec<Value> {
        let asked = self.asked().into_iter();
        asked.filter(|a| a.line == line).map(|a| a.body).collect()
    }
}

/// Reads one request, keeps it and answers it; a socket that ends early
/// asked nothing.
async fn serve(mut socket: TcpStream, told: Arc<Mutex<Told>>) {
    let Some(asked) = read(&mut socket).await else {
        return;
    };
    let (status, body) = {
        let mut told = told.lock().unwrap();
        let answer = (told.answers.iter().rev())
            .find(|(line, ..)| asked.line.starts_with(line.as_str()))
            .map_or((200, serde_json::json!({})), |(_, s, b)| (*s, b.clone()));
        told.asked.push(asked);
        answer
    };
    let body = body.to_string();
    let head = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
         connection: close\r\n\r\n",
        body.len()
    );
    let _ = socket.write_all((head + &body).as_bytes()).await;
}

async fn read(socket: &mut TcpStream) -> Option<Asked> {
    let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
    loop {
        let n = socket.read(&mut buf).await.ok().filter(|n| *n > 0)?;
        got.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&got);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            continue;
        };
        let length = head.lines().find_map(|l| {
            let (name, value) = l.split_once(':')?;
            (name.eq_ignore_ascii_case("content-length")).then(|| value.trim().parse().ok())?
        });
        if body.len() >= length.unwrap_or(0usize) {
            let line = head.lines().next()?.trim_end_matches(" HTTP/1.1");
            return Some(Asked {
                line: line.to_owned(),
                body: serde_json::from_str(body).unwrap_or(Value::Null),
            });
        }
    }
}
