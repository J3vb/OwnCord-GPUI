//! What the launchers' files may hold: how deep and how large they are read,
//! and which library folders are looked at.

use super::super::epic::read_epic;
use super::super::steam::{is_on_a_drive, read_steam};
use super::super::vdf::{Vdf, parse_vdf};
use super::{TempDir, acf, write};

/// How many groups lie inside each other in `entries`.
fn depth(entries: &[(String, Vdf)]) -> usize {
    let inner = |(_, value): &(String, Vdf)| match value {
        Vdf::Str(_) => 0,
        Vdf::Map(entries) => 1 + depth(entries),
    };
    entries.iter().map(inner).max().unwrap_or(0)
}

#[test]
fn groups_are_read_to_a_fixed_depth() {
    let deep = "\"a\"{".repeat(200_000);
    let read = std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || depth(&parse_vdf(&deep)))
        .unwrap();
    assert_eq!(read.join().unwrap(), 32);
}

/// What comes after a group that is too deep is still read.
#[test]
fn a_group_that_is_too_deep_is_left_out_alone() {
    let open = "\"a\" { ".repeat(40);
    let close = "} ".repeat(40);
    let entries = parse_vdf(&format!("{open}{close} \"b\" \"after\""));
    assert_eq!(depth(&entries), 32);
    assert_eq!(entries[1], ("b".into(), Vdf::Str("after".into())));
}

#[test]
fn a_file_that_is_too_large_gives_no_game() {
    let dir = TempDir::new("large-files");
    let filler = " ".repeat(1 << 20);
    let steam = dir.path().join("steam");
    let apps = steam.join("steamapps");
    write(&apps.join("appmanifest_1.acf"), &acf(1, "Small", "small"));
    write(
        &apps.join("appmanifest_2.acf"),
        &(acf(2, "Large", "large") + &filler),
    );
    let libraries = read_steam(&[steam]);
    let games = libraries.games();
    assert!(!games.is_empty());
    assert!(games.iter().all(|g| g.name == "Small"), "{games:?}");

    let epic = dir.path().join("epic");
    let item = |name: &str| format!(r#"{{"DisplayName":"{name}","InstallLocation":"C:\\{name}"}}"#);
    write(&epic.join("1.item"), &item("Small"));
    write(&epic.join("2.item"), &(item("Large") + &filler));
    let names: Vec<_> = read_epic(&epic).into_iter().map(|g| g.name).collect();
    assert_eq!(names, ["Small"]);
}

#[test]
fn only_a_path_on_a_drive_can_be_a_windows_library() {
    for path in [r"C:\Steam", "d:/Games", r"E:\"] {
        assert!(is_on_a_drive(path), "{path}");
    }
    let elsewhere = [
        r"\\server\share",
        "//server/share",
        r"\\?\UNC\server\share",
        r"\\?\C:\Games",
        r"\\.\pipe\x",
        r"\Games",
        "Games",
        "C:Games",
        "1:/Games",
        "",
    ];
    for path in elsewhere {
        assert!(!is_on_a_drive(path), "{path}");
    }
}
