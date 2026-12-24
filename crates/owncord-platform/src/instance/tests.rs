use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// Options with a name (and on Unix a directory) no other test uses.
fn options() -> InstanceOptions {
    let n = NEXT.fetch_add(1, Ordering::SeqCst);
    let name = format!("com.owncord.native.test-{}-{n}", std::process::id());
    InstanceOptions {
        dir: Some(std::env::temp_dir().join(&name)),
        data: None,
        name,
        connect_wait: Duration::from_millis(500),
        reply_wait: Duration::from_secs(2),
        shutdown_wait: Duration::from_secs(3),
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

fn activate() -> InstanceRequest {
    InstanceRequest {
        launch: Launch::Activate,
        activation_token: None,
    }
}

fn open(link: &str) -> InstanceRequest {
    InstanceRequest {
        launch: Launch::OpenLink(link.into()),
        activation_token: Some("token-1".into()),
    }
}

/// A primary serving with a handler that records requests and answers
/// `reply`.
fn primary(
    opts: &InstanceOptions,
    rt: &tokio::runtime::Runtime,
    reply: Reply,
) -> (
    InstanceLock,
    InstanceServer,
    Arc<Mutex<Vec<InstanceRequest>>>,
) {
    let Startup::Primary(lock) = start(opts.clone(), &activate()).unwrap() else {
        panic!("the first launch must be the primary");
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let _rt = rt.enter();
    let server = lock
        .serve(Arc::new(move |r| {
            log.lock().unwrap().push(r);
            reply
        }))
        .unwrap();
    (lock, server, seen)
}

/// Runs a second launch on its own thread, as a separate process would.
fn second(opts: &InstanceOptions, req: InstanceRequest) -> Result<Startup, InstanceError> {
    let opts = opts.clone();
    std::thread::spawn(move || start(opts, &req))
        .join()
        .unwrap()
}

#[test]
fn a_second_launch_forwards_its_link_and_does_not_start() {
    let rt = runtime();
    let opts = options();
    let (_lock, _server, seen) = primary(&opts, &rt, Reply::Accepted);
    let got = second(&opts, open("owncord-next://channel/7")).unwrap();
    assert!(matches!(got, Startup::Forwarded(Reply::Accepted)));
    let got = second(&opts, activate()).unwrap();
    assert!(matches!(got, Startup::Forwarded(Reply::Accepted)));
    let seen = seen.lock().unwrap();
    assert_eq!(*seen, [open("owncord-next://channel/7"), activate()]);
}

#[test]
fn a_full_app_queue_is_reported_as_busy() {
    let rt = runtime();
    let opts = options();
    let (_lock, _server, _) = primary(&opts, &rt, Reply::Busy);
    assert!(matches!(
        second(&opts, activate()).unwrap(),
        Startup::Forwarded(Reply::Busy)
    ));
}

#[test]
fn a_launch_during_shutdown_waits_for_the_lock_and_becomes_the_primary() {
    let rt = runtime();
    let opts = options();
    let (lock, server, seen) = primary(&opts, &rt, Reply::Accepted);
    server.begin_shutdown();
    let o = opts.clone();
    let late = std::thread::spawn(move || start(o, &open("owncord-next://channel/1")));
    #[expect(
        clippy::disallowed_methods,
        reason = "test: the late launch must meet the quitting primary first"
    )]
    std::thread::sleep(Duration::from_millis(400));
    drop(server);
    drop(lock);
    let got = late.join().unwrap().unwrap();
    assert!(matches!(got, Startup::Primary(_)), "{got:?}");
    assert!(
        seen.lock().unwrap().is_empty(),
        "nothing reaches a quitting app"
    );
}

#[test]
fn a_lock_without_a_listener_is_no_answer_not_a_second_instance() {
    let opts = options();
    let Startup::Primary(_lock) = start(opts.clone(), &activate()).unwrap() else {
        panic!("first launch");
    };
    let got = second(&opts, activate());
    assert!(matches!(got, Err(InstanceError::NoAnswer)), "{got:?}");
}

/// A primary that stops listening (it is past its quit step, or died)
/// frees the lock soon after: the launch that found no listener takes it.
#[test]
fn a_launch_that_finds_no_listener_starts_once_the_lock_is_freed() {
    let opts = options();
    let Startup::Primary(lock) = start(opts.clone(), &activate()).unwrap() else {
        panic!("first launch");
    };
    let o = opts.clone();
    let late = std::thread::spawn(move || start(o, &open("owncord-next://channel/1")));
    #[expect(
        clippy::disallowed_methods,
        reason = "test: the late launch must find the lock held first"
    )]
    std::thread::sleep(Duration::from_millis(300));
    drop(lock);
    let got = late.join().unwrap().unwrap();
    assert!(matches!(got, Startup::Primary(_)), "{got:?}");
}

/// Two launches during one quit: one becomes the primary, the other then
/// reaches it instead of giving up.
#[test]
fn two_launches_during_one_quit_end_in_one_primary_that_gets_the_other() {
    let rt = runtime();
    let opts = options();
    let (lock, server, _) = primary(&opts, &rt, Reply::Accepted);
    server.begin_shutdown();
    let (tx, rx) = std::sync::mpsc::sync_channel(2);
    for link in ["owncord-next://channel/1", "owncord-next://channel/2"] {
        let (o, tx) = (opts.clone(), tx.clone());
        std::thread::spawn(move || tx.send(start(o, &open(link))).unwrap());
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "test: both launches must meet the quitting primary first"
    )]
    std::thread::sleep(Duration::from_millis(300));
    drop(server);
    drop(lock);
    let first = rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    let Startup::Primary(new_lock) = first else {
        panic!("the first to finish takes the lock: {first:?}");
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let _rt = rt.enter();
    let _server = new_lock
        .serve(Arc::new(move |r| {
            log.lock().unwrap().push(r);
            Reply::Accepted
        }))
        .unwrap();
    let second = rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    assert!(
        matches!(second, Startup::Forwarded(Reply::Accepted)),
        "{second:?}"
    );
    assert_eq!(seen.lock().unwrap().len(), 1);
}

/// Idle connections that take every slot, plus one more, do not stop the
/// listener: once they close, a launch is served again.
#[test]
fn idle_connections_past_every_slot_do_not_stop_the_listener() {
    let rt = runtime();
    let opts = options();
    let (_lock, _server, seen) = primary(&opts, &rt, Reply::Accepted);
    let paths = os::Paths::new(&opts).unwrap();
    #[expect(
        clippy::disallowed_methods,
        reason = "test: holds raw connections from the test thread"
    )]
    rt.block_on(async {
        let mut idle = Vec::new();
        for _ in 0..=MAX_CONNECTIONS {
            idle.push(os::connect(&paths).await.unwrap());
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    });
    assert!(matches!(
        second(&opts, activate()).unwrap(),
        Startup::Forwarded(Reply::Accepted)
    ));
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[test]
fn malformed_and_oversize_frames_get_no_reply() {
    let rt = runtime();
    let opts = options();
    let (_lock, _server, seen) = primary(&opts, &rt, Reply::Accepted);
    let paths = os::Paths::new(&opts).unwrap();
    let frames: [Vec<u8>; 3] = [
        vec![2, 0, 0, 0, 9, 9],
        u32::try_from(MAX_FRAME + 1).unwrap().to_le_bytes().to_vec(),
        vec![10, 0, 0, 0, 1, 2],
    ];
    #[expect(
        clippy::disallowed_methods,
        reason = "test: drives raw frames from the test thread"
    )]
    rt.block_on(async {
        for frame in frames {
            let mut conn = os::connect(&paths).await.unwrap();
            conn.write_all(&frame).await.unwrap();
            let mut buf = Vec::new();
            let read =
                tokio::time::timeout(Duration::from_secs(4), conn.read_to_end(&mut buf)).await;
            assert!(
                matches!(read, Ok(Ok(0)) | Ok(Err(_))),
                "closed without a reply: {read:?} {buf:?}"
            );
        }
    });
    assert!(seen.lock().unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn a_stale_socket_file_from_a_killed_primary_is_replaced() {
    let rt = runtime();
    let opts = options();
    let dir = opts.dir.clone().unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    std::fs::write(dir.join("instance.sock"), b"stale").unwrap();
    let (_lock, _server, seen) = primary(&opts, &rt, Reply::Accepted);
    assert!(matches!(
        second(&opts, activate()).unwrap(),
        Startup::Forwarded(Reply::Accepted)
    ));
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[cfg(unix)]
#[test]
fn a_directory_others_can_enter_is_refused() {
    use std::os::unix::fs::PermissionsExt as _;
    let opts = options();
    let dir = opts.dir.clone().unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(
        start(opts, &activate()),
        Err(InstanceError::InsecureDir)
    ));
}

/// Started from a shell without the session's runtime directory, a second
/// launch has a lock of its own there: the lock in the data folder keeps it
/// from writing the same files, until the first one ends.
#[cfg(unix)]
#[test]
fn two_runtime_directories_still_mean_one_instance_per_data_folder() {
    let root = options();
    let data = root.dir.clone().unwrap().join("data");
    let with_data = || InstanceOptions {
        data: Some(data.clone()),
        shutdown_wait: Duration::from_millis(300),
        ..options()
    };
    let Startup::Primary(lock) = start(with_data(), &activate()).unwrap() else {
        panic!("first launch");
    };
    let got = second(&with_data(), activate());
    assert!(matches!(got, Err(InstanceError::NoAnswer)), "{got:?}");
    drop(lock);
    let got = second(&with_data(), activate()).unwrap();
    assert!(matches!(got, Startup::Primary(_)), "{got:?}");
}

/// A data folder that takes no lock keeps nobody from starting.
#[cfg(unix)]
#[test]
fn a_data_folder_without_locks_still_starts() {
    let opts = options();
    let file = std::env::temp_dir().join(format!("{}-file", opts.name));
    std::fs::write(&file, b"x").unwrap();
    let opts = InstanceOptions {
        data: Some(file.join("data")),
        ..opts
    };
    let got = start(opts, &activate()).unwrap();
    assert!(matches!(got, Startup::Primary(_)), "{got:?}");
    std::fs::remove_file(&file).unwrap();
}
