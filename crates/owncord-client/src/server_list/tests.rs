#![expect(
    clippy::disallowed_methods,
    reason = "G-070: #[tokio::test] expands to Runtime::block_on; tests only"
)]

use super::*;

const CERT: &str = "0a:1b:2c:3d:4e:5f:60:71:82:93:a4:b5:c6:d7:e8:f9:0a:1b:2c:3d:4e:5f:60:71:82:93:a4:b5:c6:d7:e8:f9";

fn row() -> ListedRow {
    ListedRow {
        host: "Play.Example:8443".into(),
        name: "Game Night".into(),
        description: "Weekly co-op nights.".into(),
        tags: vec!["gaming".into(), "movies-tv".into()],
        languages: vec!["en".into(), "nl".into()],
        region: "EU".into(),
        registration: "open".into(),
        cert_sha256: CERT.into(),
        protocol_epoch: owncord_proto::PROTOCOL_EPOCH,
        status: "online".into(),
    }
}

fn with(change: impl FnOnce(&mut ListedRow)) -> ListedRow {
    let mut row = row();
    change(&mut row);
    row
}

fn read(change: impl FnOnce(&mut ListedRow)) -> Option<ListedServer> {
    rows::read(&with(change))
}

#[test]
fn a_good_row_becomes_a_server() {
    let server = read(|_| {}).unwrap();
    assert_eq!(server.host, "play.example:8443");
    assert_eq!(server.tags, [Tag::Gaming, Tag::MoviesTv]);
    assert_eq!(server.region, Some(Region::Europe));
    assert_eq!(server.cert_sha256.as_deref(), Some(CERT));
    assert!(!server.needs_approval);
    assert_eq!(server.needs_update(), None);
    assert_eq!(
        server.report_url(),
        "https://github.com/J3vb/OwnCord-Directory/issues/new\
         ?template=report.yml&host=play.example%3A8443"
    );

    let plain = read(|r| {
        r.region.clear();
        r.cert_sha256.clear();
        r.registration = "approval".into();
        r.tags.push("knitting".into());
        r.protocol_epoch += 1;
    });
    let plain = plain.unwrap();
    assert_eq!((plain.region, plain.cert_sha256.as_ref()), (None, None));
    assert!(plain.needs_approval);
    assert_eq!(plain.tags.len(), 2, "an unknown tag is only not shown");
    assert_eq!(plain.needs_update(), Some(ServerHealth::NeedsAppUpdate));
}

/// A name of 100 long characters is in the list, and more than the saved
/// servers take.
#[test]
fn a_long_name_is_cut_to_what_can_be_saved() {
    let server = read(|r| r.name = "a".to_owned() + &"𝒜".repeat(99)).unwrap();
    assert_eq!(server.name_to_save().len(), 297);
    assert!(server.name.starts_with(server.name_to_save()));
    let store = crate::profiles::ProfileStore::new(None);
    store.add(server.name_to_save(), &server.host).unwrap();
}

#[test]
fn a_row_that_breaks_a_rule_is_left_out() {
    let many = |n: usize, s: &str| vec![s.to_owned(); n];
    assert!(read(|r| r.status = "offline".into()).is_none());
    assert!(read(|r| r.registration = "invite".into()).is_none());
    assert!(read(|r| r.region = "XX".into()).is_none());
    assert!(read(|r| r.tags = many(6, "music")).is_none());
    assert!(read(|r| r.languages = many(4, "en")).is_none());
    assert!(read(|r| r.languages = many(1, "EN")).is_none());
    assert!(read(|r| r.languages = many(1, "é")).is_none());
    assert!(read(|r| r.cert_sha256 = CERT.to_uppercase()).is_none());
    assert!(read(|r| r.cert_sha256 = format!("{CERT}\n")).is_none());
}

#[test]
fn only_an_address_is_an_address() {
    for good in [
        "chat.example",
        "192.0.2.1:8443",
        "[2001:db8::1]:8443",
        "2001:db8::1",
    ] {
        assert!(read(|r| r.host = good.into()).is_some(), "{good}");
    }
    let long = format!("{}.example", "a".repeat(250));
    for bad in [
        "",
        "https://chat.example",
        "chat.example/path",
        "me@chat.example",
        "chat.example\n",
        "chat example",
        "chat.example:",
        "chat.example:99999",
        "chät.example",
        long.as_str(),
    ] {
        assert!(read(|r| r.host = bad.into()).is_none(), "{bad:?}");
    }
}

#[test]
fn text_shows_as_what_it_is() {
    let long = "x".repeat(100);
    for good in [
        "Café",
        "日本語サーバー",
        "Family 👨\u{200d}👩\u{200d}👧",
        "❤\u{fe0f}",
        "!",
        long.as_str(),
    ] {
        assert!(read(|r| r.name = good.into()).is_some(), "{good:?}");
    }
    let too_long = "x".repeat(101);
    for bad in [
        "",
        "   ",
        "two\nlines",
        "bell\u{7}",
        "turned \u{202e}round",
        "zero\u{200b}width",
        "\u{feff}mark",
        "filler\u{3164}",
        "a\u{34f}b",
        "line\u{2028}break",
        "tag\u{e0101}",
        "z\u{300}\u{301}\u{302}algo",
        too_long.as_str(),
    ] {
        assert!(read(|r| r.name = bad.into()).is_none(), "{bad:?}");
        let as_description = read(|r| r.description = bad.into());
        assert_eq!(as_description.is_some(), bad == too_long, "{bad:?}");
    }
    assert!(read(|r| r.description = "x".repeat(300)).is_some());
    assert!(read(|r| r.description = "x".repeat(301)).is_none());
}

#[test]
fn every_chosen_part_of_a_filter_counts() {
    let server = read(|_| {}).unwrap();
    let all = ListFilter::default();
    assert!(all.matches(&server));
    let text = |text: &str| ListFilter {
        text: text.into(),
        ..ListFilter::default()
    };
    assert!(text("  GAME ").matches(&server));
    assert!(text("co-op").matches(&server));
    assert!(!text("play.example").matches(&server), "not the address");
    let good = ListFilter {
        text: "night".into(),
        tag: Some(Tag::Gaming),
        language: Some("nl".into()),
        region: Some(Region::Europe),
    };
    assert!(good.matches(&server));
    let other = |change: fn(&mut ListFilter)| {
        let mut filter = good.clone();
        change(&mut filter);
        filter.matches(&server)
    };
    assert!(!other(|f| f.tag = Some(Tag::Music)));
    assert!(!other(|f| f.language = Some("de".into())));
    assert!(!other(|f| f.region = Some(Region::Asia)));
    assert!(!other(|f| f.text = "chess".into()));
}

fn hours(n: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_hours(100 + n)
}

#[tokio::test]
async fn the_list_is_kept_for_six_hours_and_an_old_copy_beats_none() {
    let list = PublicServers::default();
    assert_eq!(list.load_with(hours(0), async || None).await, None);
    let first = list.load_with(hours(0), async || Some(vec![row()])).await;
    assert_eq!(first.as_ref().unwrap().len(), 1);
    let never = async || -> Option<Vec<ListedRow>> { panic!("there is a fresh copy") };
    let again = list.load_with(hours(5), never).await;
    assert!(Arc::ptr_eq(&again.unwrap(), first.as_ref().unwrap()));
    assert_eq!(list.load_with(hours(6), async || None).await, first);
    let back = list.load_with(hours(6), async || Some(vec![])).await;
    assert_eq!(back.unwrap().len(), 0);
    // The clock was set back: the copy's age says nothing.
    let earlier = list.load_with(hours(1), async || Some(vec![row()])).await;
    assert_eq!(earlier.unwrap().len(), 1);
}

#[tokio::test]
async fn two_who_ask_at_once_get_one_download() {
    let list = PublicServers::default();
    let asked = std::sync::atomic::AtomicUsize::new(0);
    let download = async || {
        asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        tokio::task::yield_now().await;
        Some(vec![row()])
    };
    let (a, b) = tokio::join!(
        list.load_with(hours(0), download),
        list.load_with(hours(0), download)
    );
    assert_eq!(a, b);
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn a_server_is_listed_once() {
    let twice = [
        row(),
        with(|r| {
            r.host = "PLAY.example:8443".into();
            r.name = "Copy".into();
        }),
        with(|r| r.host = "other.example".into()),
    ];
    let servers = joinable(&twice);
    let names: Vec<_> = servers.iter().map(|s| (&*s.host, &*s.name)).collect();
    assert_eq!(
        names,
        [
            ("play.example:8443", "Game Night"),
            ("other.example", "Game Night")
        ]
    );
}

#[tokio::test]
async fn the_list_speaks_of_the_certificate_of_a_joined_server_only() {
    let list = PublicServers::default();
    let servers = list.load_with(hours(0), async || Some(vec![row()])).await;
    let server = servers.unwrap()[0].clone();
    assert_eq!(list.cert_matches(&server.key, CERT), None);
    list.join(&server);
    let matches = |cert: &str| list.cert_matches(&server.key, cert);
    assert_eq!(matches(&CERT.to_uppercase()), Some(true));
    assert_eq!(matches("00:11"), Some(false));

    // A newer copy replaces what the older one said.
    let renewed = CERT.replace("0a", "ff");
    let newer = with(|r| r.cert_sha256.clone_from(&renewed));
    list.load_with(hours(7), async || Some(vec![newer])).await;
    assert_eq!(matches(CERT), Some(false));
    assert_eq!(matches(&renewed), Some(true));
    let without = with(|r| r.cert_sha256.clear());
    list.load_with(hours(14), async || Some(vec![without]))
        .await;
    assert_eq!(matches(&renewed), None);
}

#[test]
fn each_code_has_one_value() {
    for tag in Tag::ALL {
        assert_eq!(Tag::of(tag.code()), Some(*tag));
    }
    for region in Region::ALL {
        assert_eq!(Region::of(region.code()), Some(*region));
    }
    assert_eq!((Tag::ALL.len(), Region::ALL.len()), (18, 6));
}
