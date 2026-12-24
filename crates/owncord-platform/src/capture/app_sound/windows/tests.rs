//! Against this Windows. A machine without a sound output, such as the one
//! in CI, still opens a process loopback.

use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::time::Duration;

use owncord_testutil::needs;

use super::super::{Capture, Event, SoundProblem, Target};
use super::*;

#[test]
fn the_apps_are_listed_without_this_one() {
    let apps = super::super::apps().unwrap();
    println!("{apps:?}");
    let own = std::process::id();
    assert!(apps.iter().all(|app| app.id.process != own));
}

#[test]
fn this_process_and_those_before_it_are_refused() {
    let parents = parents().unwrap();
    let own = std::process::id();
    let family = family(&parents);
    assert!(family.own.contains(&own));
    for process in [own, parents[&own]] {
        assert!(family.check(process, &parents).is_err());
    }
    assert!(created(own).is_some());
    assert!(path_of(own).unwrap().ends_with(".exe"));
}

#[test]
fn an_icon_comes_from_a_program_of_windows() {
    let icon = icon::of_file(r"C:\Windows\explorer.exe");
    if let Some(icon) = icon {
        assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
        assert!(icon.rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 0));
    }
}

/// Starts, and waits a moment for its end.
fn end_of(target: Target) -> (bool, Option<SoundProblem>) {
    let (tell, told) = sync_channel(16);
    let _capture = Capture::start(target, move |event| {
        let _ = match event {
            Event::Started => tell.try_send(None),
            Event::Ended(problem) => tell.try_send(Some(problem)),
            Event::Sound(_) => Ok(()),
        };
    })
    .unwrap();
    match told.recv_timeout(Duration::from_secs(10)) {
        Ok(None) => match told.recv_timeout(Duration::from_millis(500)) {
            Ok(end) => (true, end),
            Err(RecvTimeoutError::Timeout) => (true, None),
            Err(RecvTimeoutError::Disconnected) => panic!("no end was told"),
        },
        Ok(end) => (false, end),
        Err(error) => panic!("nothing was told: {error}"),
    }
}

#[test]
fn all_sound_but_this_app_s_is_captured() {
    let (started, end) = end_of(Target::Everything);
    // Wine and an old Windows cannot.
    if end != Some(SoundProblem::Unsupported) {
        println!("started: {started}, end: {end:?}");
    }
    if std::env::var_os("CI").is_some() {
        assert_eq!((started, end), (true, None));
    }
}

#[test]
fn an_app_that_ends_ends_its_capture() {
    if needs("sound capture", available().then_some(())).is_none() {
        return;
    }
    let mut app = std::process::Command::new("ping")
        .args(["-n", "30", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let process = app.id();
    // One this test started is part of this app: taken past that check.
    let of = Of::Process(process, open(process, PROCESS_SYNCHRONIZE));
    assert!(!of.ended());
    app.kill().unwrap();
    app.wait().unwrap();
    assert!(of.ended());
    let gone = Target::Window { window: 0, process };
    assert_eq!(end_of(gone), (false, Some(SoundProblem::Gone)));
}
