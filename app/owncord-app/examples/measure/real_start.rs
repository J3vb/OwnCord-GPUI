//! `MEASURE_MODE=start`: a start as somebody has it every day. The saved
//! files, the log and the run's file are on disk, one server signs in by
//! itself and left its lists behind (100 channels, 500 members), and its
//! first byte takes `MEASURE_SERVER_MS` (100). Left out: the instance lock,
//! the tray and the system's keychain, whose place one in memory takes.
//!
//! Prints `LIVE ms=..`, when the server is connected, beside `B1` and `B1c`:
//! `B1` far below it means that the kept lists did not wait for the server.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::sync_channel;
use std::time::Duration;

use gpui::{App, AsyncApp};
use owncord_app::process::logging::{self, LogSettings};
use owncord_app::process::metrics;
use owncord_app::{RunConfig, Started};
use owncord_bridge::RuntimeSlot;
use owncord_client::PersistRoot;
use owncord_client::flow::SignInSteps;
use owncord_client::last_run::RunWatch;
use owncord_client::logs::logs_dir;
use owncord_client::test_support::EarlierRun;
use owncord_client::types::{SecretString, UserId};
use owncord_testserver::{FakeServer, TcpRelay, TlsFake};
use owncord_viewmodel::ConnectionBadge;

use super::{TOKEN, env_u64, report, window_size};

/// Measures one such start.
///
/// # Errors
///
/// What could not be prepared or started, in words.
pub fn run() -> Result<(), String> {
    let folder = Folder::new();
    let root = PersistRoot::At(folder.0.clone());
    let server = RuntimeSlot::build().map_err(|e| e.to_string())?;
    let rt = server.handle().ok_or("no runtime")?;
    let (tell, prepared) = sync_channel(1);
    let earlier = root.clone();
    rt.spawn(async move { tell.send(earlier_run(&earlier).await).ok() });
    let (sign_in, _server, relay) = prepared.recv().map_err(|e| e.to_string())??;
    let wait = Duration::from_millis(env_u64("MEASURE_SERVER_MS", 100));
    println!("START server_ms={}", wait.as_millis());

    metrics::mark_start();
    relay.set_hold(!wait.is_zero());
    rt.spawn(async move {
        tokio::time::sleep(wait).await;
        relay.set_hold(false);
        // It relays until the end of the run.
        std::future::pending::<()>().await;
    });
    start(root, sign_in)
}

/// The part of the app's `main` that a start waits for.
fn start(root: PersistRoot, sign_in: Arc<dyn SignInSteps>) -> Result<(), String> {
    let dir = logs_dir(&root);
    let (logs, _guards) =
        logging::init(&LogSettings::from_env(), dir.as_deref()).map_err(|e| e.to_string())?;
    let run = dir
        .as_deref()
        .map(|dir| RunWatch::start(dir, env!("CARGO_PKG_VERSION")));
    let watch = run.as_ref().map(|(watch, _)| watch.clone());
    let config = RunConfig {
        window_size: window_size(),
        on_started: Some(Box::new(|started, cx| {
            report_live(&started, cx);
            report(cx);
        })),
        persist: Some(root),
        logs,
        run,
        sign_in: Some(sign_in),
        ..RunConfig::default()
    };
    owncord_app::run(config).map_err(|e| e.to_string())?;
    if let Some(watch) = watch {
        watch.ended();
    }
    Ok(())
}

/// Leaves what a run before this one leaves; the server stays for the next.
async fn earlier_run(
    root: &PersistRoot,
) -> Result<(Arc<dyn SignInSteps>, TlsFake, TcpRelay), String> {
    let server = FakeServer::new();
    server.add_account(TOKEN, 1, "owl");
    server.populate(100, 500);
    let server = TlsFake::start(server).await.map_err(|e| e.to_string())?;
    let relay = TcpRelay::start(server.addr())
        .await
        .map_err(|e| e.to_string())?;
    let earlier = EarlierRun {
        address: relay.local_addr().to_string(),
        fingerprint: server.fingerprint(),
        token: SecretString::from(TOKEN),
        user: UserId::new(1).ok_or("no such user")?,
        username: "owl".to_owned(),
    };
    Ok((earlier.leave_in(root).await?, server, relay))
}

/// Prints when the server is connected.
fn report_live(started: &Started, cx: &mut App) {
    let servers = started.models.read(cx).servers.clone();
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            let live = cx.update(|cx| {
                let entries = servers.read(cx).entries();
                entries
                    .iter()
                    .any(|e| e.badge == ConnectionBadge::Connected)
            });
            if live {
                println!("LIVE ms={}", metrics::since_start().as_millis());
                return;
            }
            executor.timer(Duration::from_millis(5)).await;
        }
    })
    .detach();
}

/// The folder of this run, removed at the end.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let name = format!("owncord-measure-{}", std::process::id());
        Self(std::env::temp_dir().join(name))
    }
}

impl Drop for Folder {
    #[expect(
        clippy::disallowed_methods,
        reason = "a measurement tool removes the folder it made itself"
    )]
    fn drop(&mut self) {
        let path: &Path = &self.0;
        if let Err(e) = std::fs::remove_dir_all(path) {
            println!("ERROR {} stays: {e}", path.display());
        }
    }
}
