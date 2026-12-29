//! A client that keeps every frame as the server wrote it, to record the
//! server's shapes (`owncord_testserver::shape`).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use owncord_testserver::Shapes;
use owncord_transport::{Transport, WsEvent, WsWriter};
use secrecy::{ExposeSecret as _, SecretString};
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::{WAIT, password_sign_in};

/// One socket driven by hand, and REST calls as the same account.
pub struct RawClient {
    name: String,
    t: Arc<Transport>,
    token: SecretString,
    writer: WsWriter,
    frames: Arc<Mutex<Vec<Value>>>,
    /// Frames before this index were already waited for.
    seen: usize,
    reader: JoinHandle<()>,
    next_id: u64,
    replies: Vec<(&'static str, Value)>,
}

impl Drop for RawClient {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl RawClient {
    /// Signs `name` in and authenticates a socket.
    pub async fn connect(t: &Arc<Transport>, name: &str) -> Self {
        let token = password_sign_in(t, name).await;
        Self::with_token(t, name, token, 0).await
    }

    /// A new socket of the same device session, resuming after `last_seq`
    /// (0: the full state).
    pub async fn again(&self, last_seq: u64) -> Self {
        Self::with_token(&self.t, &self.name, self.token.clone(), last_seq).await
    }

    /// The account of this client.
    pub async fn me(&self) -> Value {
        let me = self.t.get("/api/v1/auth/me", Some(&self.token), None).await;
        serde_json::from_slice(&me.unwrap()).unwrap()
    }

    /// Signs in as `name` with a client that declares `features` in `auth`.
    pub async fn connect_with(t: &Arc<Transport>, name: &str, features: &[&str]) -> Self {
        let token = password_sign_in(t, name).await;
        Self::open(t, name, token, 0, features).await
    }

    async fn with_token(t: &Arc<Transport>, name: &str, token: SecretString, seq: u64) -> Self {
        Self::open(t, name, token, seq, &[]).await
    }

    async fn open(
        t: &Arc<Transport>,
        name: &str,
        token: SecretString,
        seq: u64,
        features: &[&str],
    ) -> Self {
        let mut c = Self::socket(t, name, token).await;
        let mut auth = json!({
            "token": c.token.expose_secret(), "last_seq": seq,
            "epoch": owncord_proto::PROTOCOL_EPOCH,
        });
        if !features.is_empty() {
            auth["features"] = json!(features);
        }
        c.send("auth", auth).await;
        let ok = c.wait("auth_ok").await;
        if ok["replay_source"] == "none" {
            c.wait("ready").await;
        }
        c
    }

    /// Opens a socket with an `auth` the server refuses.
    pub async fn refused(t: &Arc<Transport>, auth: Value) -> Self {
        let mut c = Self::socket(t, "nobody", SecretString::from("")).await;
        c.send("auth", auth).await;
        c.wait("auth_error").await;
        c
    }

    /// A socket nothing was sent on yet.
    async fn socket(t: &Arc<Transport>, name: &str, token: SecretString) -> Self {
        let (mut r, writer) = t.connect_ws().await.unwrap();
        let frames = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&frames);
        let reader = tokio::spawn(async move {
            while let Ok(e) = r.next().await {
                match e {
                    WsEvent::Text(text) => {
                        sink.lock()
                            .unwrap()
                            .push(serde_json::from_str(&text).unwrap());
                    }
                    WsEvent::Activity => {}
                    WsEvent::Closed { .. } => break,
                }
            }
        });
        Self {
            name: name.to_owned(),
            t: Arc::clone(t),
            token,
            writer,
            frames,
            seen: 0,
            reader,
            next_id: 0,
            replies: Vec::new(),
        }
    }

    /// Sends a command with a request id.
    pub async fn send(&mut self, kind: &str, payload: Value) {
        self.next_id += 1;
        let id = format!("00000000-0000-4000-8000-{:012}", self.next_id);
        let f = json!({"type": kind, "id": id, "payload": payload});
        self.writer.send_text(f.to_string()).await.unwrap();
    }

    /// Waits for the next frame of `kind` and returns its payload.
    pub async fn wait(&mut self, kind: &str) -> Value {
        let end = Instant::now() + WAIT / 4;
        loop {
            {
                let frames = self.frames.lock().unwrap();
                if let Some(i) = frames
                    .iter()
                    .skip(self.seen)
                    .position(|f| f["type"] == kind)
                {
                    let at = self.seen + i;
                    self.seen = at + 1;
                    return frames[at]["payload"].clone();
                }
                assert!(
                    Instant::now() < end,
                    "{}: no {kind}; after the last one waited for: {:?}",
                    self.name,
                    frames.iter().skip(self.seen).collect::<Vec<_>>()
                );
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Sends a message and returns its id.
    pub async fn say(&mut self, channel: i64, content: &str, extra: Value) -> i64 {
        let mut p = json!({"channel_id": channel, "content": content});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        self.send("chat_send", p).await;
        self.wait("chat_send_ok").await["message_id"]
            .as_i64()
            .unwrap()
    }

    /// The highest sequence number received.
    pub fn last_seq(&self) -> u64 {
        let frames = self.frames.lock().unwrap();
        frames
            .iter()
            .filter_map(|f| f["seq"].as_u64())
            .max()
            .unwrap_or(0)
    }

    /// Reads `path` and keeps the reply under `name`.
    pub async fn get(&mut self, name: &'static str, path: &str) -> Value {
        let body = self.t.get(path, Some(&self.token), None).await;
        let body = body.unwrap_or_else(|e| panic!("GET {path}: {e:?}"));
        let v: Value = serde_json::from_slice(&body).unwrap();
        self.replies.push((name, v.clone()));
        v
    }

    /// Writes to `path` and keeps a reply that has a body under `name`.
    pub async fn write(
        &mut self,
        name: &'static str,
        method: &str,
        path: &str,
        body: Value,
    ) -> Value {
        let v = self.admin(method, path, body).await;
        if !v.is_null() {
            self.replies.push((name, v.clone()));
        }
        v
    }

    /// Writes to `path` without keeping the reply: for requests this client
    /// never makes.
    pub async fn admin(&self, method: &str, path: &str, body: Value) -> Value {
        let token = Some(&self.token);
        let reply = match method {
            "POST" => self.t.post_json(path, &body, token, None).await,
            "PATCH" => self.t.patch_json(path, &body, token, None).await,
            "PUT" => self.t.put_json(path, &body, token, None).await,
            "DELETE" => self.t.delete(path, token, None).await,
            other => panic!("{other}"),
        };
        let reply = reply.unwrap_or_else(|e| panic!("{method} {path}: {e:?}"));
        if reply.is_empty() {
            return Value::Null;
        }
        serde_json::from_slice(&reply).unwrap()
    }

    /// Uploads `bytes` as `file_name` and returns the upload's id.
    pub async fn upload(&mut self, file_name: &str, mime: &str, bytes: &[u8]) -> String {
        let v = self
            .multipart("/api/v1/uploads", &[], file_name, mime, bytes)
            .await;
        self.replies.push(("POST uploads", v.clone()));
        v["id"].as_str().unwrap().to_owned()
    }

    /// Posts `fields` and a file to `path`. The client has no upload yet, so
    /// this goes through `curl`.
    pub async fn multipart(
        &self,
        path: &str,
        fields: &[(&str, &str)],
        file_name: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Value {
        use tokio::io::AsyncWriteExt as _;
        let addr = self.t.addr().key().as_str().to_owned();
        let mut command = tokio::process::Command::new("curl");
        command
            .args(["--silent", "--show-error", "--fail-with-body"])
            // The test's own server on 127.0.0.1, with a certificate made a
            // moment ago.
            .args(["--insecure", "--noproxy", "*"])
            .arg("--header")
            .arg(format!(
                "Authorization: Bearer {}",
                self.token.expose_secret()
            ));
        for (name, value) in fields {
            command.arg("--form-string").arg(format!("{name}={value}"));
        }
        let mut child = command
            .arg("--form")
            .arg(format!("file=@-;filename={file_name};type={mime}"))
            .arg(format!("https://{addr}{path}"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("curl");
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(bytes).await.unwrap();
        drop(stdin);
        let out = child.wait_with_output().await.unwrap();
        assert!(
            out.status.success(),
            "upload: {} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }

    /// Adds everything received to `shapes`.
    pub fn record(&self, shapes: &mut Shapes) {
        for f in self.frames.lock().unwrap().iter() {
            shapes.observe(f["type"].as_str().unwrap(), &f["payload"]);
        }
        for (name, v) in &self.replies {
            shapes.observe(name, v);
        }
    }
}
