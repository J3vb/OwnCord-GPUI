//! Consent for pictures and previews from other sites.

use super::*;

/// Opens the shell with two messages that link images on another site
/// (rows 12 and 13), and the server saved with no choice for such content.
fn with_image_links(
    cx: &mut TestAppContext,
) -> (
    Entity<ServerShell>,
    VisualTestContext,
    Arc<owncord_client::ProfileStore>,
) {
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let profiles = Arc::new(owncord_client::ProfileStore::new(None));
    profiles
        .remember("chat.example:8443", "chat.example:8443", "me", None, 0)
        .unwrap();
    let p = Arc::clone(&profiles);
    vcx.update(|_, cx| {
        owncord_services::init_external_content(owncord_client::Consent::over(p), cx)
    });
    let mut texts = vec!["hello"; 12];
    texts.push("look https://i.example.net/cat.png");
    texts.push("and https://i.example.net/dog.png");
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: vec![Arc::clone(&rows[12]), Arc::clone(&rows[13])],
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    (shell, vcx, profiles)
}

/// A link to an image on another site shows only its Load button (UI-21).
/// The first press asks how this server treats such content, with Cancel
/// focused; Cancel loads nothing and asks again next time; "Ask each time"
/// lets only that item load, and from then on each press loads its own item
/// without asking.
#[gpui::test]
fn image_links_from_other_sites_wait_for_consent(cx: &mut TestAppContext) {
    use owncord_client::ExternalChoice;

    let (shell, mut vcx, profiles) = with_image_links(cx);
    let key = "chat.example:8443";
    assert!(vcx.debug_bounds("external-load-12-0").is_some());
    assert!(vcx.debug_bounds("external-load-13-0").is_some());
    assert!(vcx.debug_bounds("external-image-12-0").is_none());
    assert!(vcx.debug_bounds("external-consent-dialog").is_none());

    click(&mut vcx, "external-load-12-0");
    assert!(vcx.debug_bounds("external-consent-dialog").is_some());
    let focused = vcx.update(|w, cx| shell.read(cx).consent_cancel_focused(w, cx));
    assert_eq!(focused, Some(true), "Cancel has the focus");
    click(&mut vcx, "external-consent-cancel");
    assert!(vcx.debug_bounds("external-consent-dialog").is_none());
    assert!(vcx.debug_bounds("external-image-12-0").is_none());
    assert_eq!(
        profiles.external_content(key),
        None,
        "Cancel changes nothing"
    );

    click(&mut vcx, "external-load-12-0");
    vcx.simulate_keystrokes("escape");
    assert!(vcx.debug_bounds("external-consent-dialog").is_none());
    assert!(vcx.debug_bounds("external-image-12-0").is_none());
    assert_eq!(profiles.external_content(key), None, "Escape is Cancel");

    click(&mut vcx, "external-load-12-0");
    click(&mut vcx, "external-consent-ask");
    assert!(vcx.debug_bounds("external-consent-dialog").is_none());
    assert_eq!(profiles.external_content(key), Some(ExternalChoice::Ask));
    assert!(vcx.debug_bounds("external-image-12-0").is_some());
    assert!(vcx.debug_bounds("external-load-12-0").is_none());
    assert!(
        vcx.debug_bounds("external-load-13-0").is_some(),
        "only the pressed item loads"
    );

    click(&mut vcx, "external-load-13-0");
    assert!(
        vcx.debug_bounds("external-consent-dialog").is_none(),
        "the server's choice is made: no second question"
    );
    assert!(vcx.debug_bounds("external-image-13-0").is_some());
}

/// Edge case 2 for content from other sites (D-210): choosing "Load
/// automatically" while several items are concealed redraws every row, so
/// all of them load, not only the one whose button was pressed.
#[gpui::test]
fn choosing_auto_loads_every_concealed_item_on_the_server(cx: &mut TestAppContext) {
    use owncord_client::ExternalChoice;

    let (_, mut vcx, profiles) = with_image_links(cx);
    click(&mut vcx, "external-load-12-0");
    click(&mut vcx, "external-consent-auto");
    assert_eq!(
        profiles.external_content("chat.example:8443"),
        Some(ExternalChoice::Auto)
    );
    assert!(vcx.debug_bounds("external-consent-dialog").is_none());
    for (load, image) in [
        ("external-load-12-0", "external-image-12-0"),
        ("external-load-13-0", "external-image-13-0"),
    ] {
        assert!(vcx.debug_bounds(load).is_none(), "{load}");
        assert!(vcx.debug_bounds(image).is_some(), "{image}");
    }
    let picture = bounds(&mut vcx, "external-image-13-0");
    assert_eq!(
        (picture.size.width, picture.size.height),
        (px(320.), px(240.)),
        "a picture of unknown size reserves 320 x 240 until it decodes"
    );
    let row = bounds(&mut vcx, "message-row-13");
    assert!(
        row.size.height < picture.size.height + px(80.),
        "the row is as tall as its picture (G-454): {row:?}"
    );
}

/// Taking the consent back conceals every item again and the next press asks
/// anew, also after "Load automatically"; pictures turned off leave the link
/// as text only, and turned on again they wait for consent.
#[gpui::test]
fn taking_the_consent_back_conceals_everything_again(cx: &mut TestAppContext) {
    use owncord_services::{ExternalContent, set_shown_embeds};
    use owncord_viewmodel::embeds::EmbedKinds;

    let (_, mut vcx, profiles) = with_image_links(cx);
    let change = |vcx: &mut VisualTestContext, f: fn(&mut gpui::App)| {
        vcx.update(|window, cx| {
            f(cx);
            window.refresh();
        });
        vcx.run_until_parked();
    };
    vcx.update(|_, cx| set_shown_embeds(EmbedKinds::default(), cx));
    click(&mut vcx, "external-load-12-0");
    click(&mut vcx, "external-consent-auto");
    assert!(vcx.debug_bounds("external-image-13-0").is_some());

    change(&mut vcx, ExternalContent::reset_all);
    assert_eq!(profiles.external_content("chat.example:8443"), None);
    assert!(vcx.debug_bounds("external-image-12-0").is_none());
    click(&mut vcx, "external-load-12-0");
    assert!(vcx.debug_bounds("external-consent-dialog").is_some());
    click(&mut vcx, "external-consent-ask");
    assert!(vcx.debug_bounds("external-image-12-0").is_some());

    change(&mut vcx, |cx| {
        let kinds = EmbedKinds {
            images: false,
            ..EmbedKinds::default()
        };
        set_shown_embeds(kinds, cx);
    });
    for gone in ["external-image-12-0", "external-load-13-0"] {
        assert!(vcx.debug_bounds(gone).is_none(), "{gone}");
    }
    change(&mut vcx, |cx| set_shown_embeds(EmbedKinds::default(), cx));
    assert!(vcx.debug_bounds("external-load-12-0").is_some());
}

/// A fake broker for links on a server without cards: a page with a
/// title, a page with no usable metadata, a YouTube oEmbed answer, a site
/// that is unreachable while `down`, and one the broker refuses.
#[derive(Default)]
struct Sites {
    /// Preview fetches, by URL.
    previews: std::sync::Mutex<Vec<String>>,
    down: std::sync::atomic::AtomicBool,
}

impl Sites {
    fn fetched(&self, host: &str) -> usize {
        (self.previews.lock().unwrap().iter())
            .filter(|u| u.contains(host))
            .count()
    }
}

impl owncord_client::images::MediaFetch for Sites {
    fn fetch(
        &self,
        session: SessionId,
        _: String,
        _: u64,
    ) -> owncord_client::images::BoxFuture<
        '_,
        Result<owncord_client::images::MediaReply, owncord_client::images::TransportError>,
    > {
        assert_eq!(session, super::session());
        Box::pin(async { Err(owncord_client::images::TransportError::Closed) })
    }

    fn preview(
        &self,
        session: SessionId,
        url: Arc<str>,
    ) -> owncord_client::images::BoxFuture<
        '_,
        Result<owncord_client::images::SitePreview, owncord_client::images::ExternalFailure>,
    > {
        assert_eq!(session, super::session());
        use owncord_client::images::{ExternalFailure, SitePreview};
        self.previews.lock().unwrap().push(url.to_string());
        let down = self.down.load(std::sync::atomic::Ordering::SeqCst);
        if url.contains("blocked.example.org") {
            return Box::pin(async { Err(ExternalFailure::BlockedDestination) });
        }
        if down && url.contains("down.example.org") {
            return Box::pin(async { Err(ExternalFailure::Unavailable) });
        }
        let title = if url.contains("blog.example.org") || url.contains("down.example.org") {
            Some("A post".to_owned())
        } else if url.contains("/oembed?") {
            Some("A video".to_owned())
        } else {
            None
        };
        Box::pin(async move {
            Ok(SitePreview {
                title,
                ..SitePreview::default()
            })
        })
    }
}

/// Opens the shell on a server without link cards, saved with no choice
/// for content from other sites, with `texts` as rows 12 onwards and the
/// [`Sites`] fake behind the broker.
fn with_site_links(
    cx: &mut TestAppContext,
    texts: &[&str],
) -> (
    Arc<Sites>,
    VisualTestContext,
    Arc<owncord_client::ProfileStore>,
) {
    use owncord_bridge::{RuntimeSlot, Tokio};
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

    let sites = Arc::new(Sites::default());
    let fetch = Arc::clone(&sites) as Arc<dyn owncord_client::images::MediaFetch>;
    cx.executor().allow_parking();
    cx.update(|cx| {
        Tokio::init(cx, RuntimeSlot::build().unwrap());
        owncord_services::init_pictures(fetch, cx);
    });
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let profiles = Arc::new(owncord_client::ProfileStore::new(None));
    profiles
        .remember("chat.example:8443", "chat.example:8443", "me", None, 0)
        .unwrap();
    let p = Arc::clone(&profiles);
    vcx.update(|_, cx| {
        owncord_services::init_external_content(owncord_client::Consent::over(p), cx)
    });
    let mut all = vec!["hello"; 12];
    all.extend_from_slice(texts);
    let rows = fixtures::messages_with(fixtures::GENERAL, &all);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: rows[12..].to_vec(),
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    (sites, vcx, profiles)
}

/// On a server that builds no link cards (UI-20, UI-21, D-211), a page
/// link, a page without metadata and a YouTube link each show only their
/// Load button. Once admitted, the page shows its card from the site, the
/// video its card with the oEmbed title; the empty page draws nothing,
/// leaves no button, and is fetched once however often its row redraws.
#[gpui::test]
fn links_on_a_server_without_cards_wait_for_consent_then_show_their_cards(cx: &mut TestAppContext) {
    use owncord_bridge::Tokio;
    use owncord_client::ExternalChoice;

    let texts = [
        "read https://blog.example.org/a",
        "and https://empty.example.org/",
        "watch https://youtu.be/abc123",
    ];
    let (sites, mut vcx, profiles) = with_site_links(cx, &texts);
    for row in 12..15 {
        let name: &'static str = format!("external-load-{row}-0").leak();
        assert!(vcx.debug_bounds(name).is_some(), "{name}");
    }
    assert!(vcx.debug_bounds("link-card-12-0").is_none());
    assert!(sites.previews.lock().unwrap().is_empty(), "nothing fetched");

    click(&mut vcx, "external-load-12-0");
    click(&mut vcx, "external-consent-ask");
    assert_eq!(
        profiles.external_content("chat.example:8443"),
        Some(ExternalChoice::Ask)
    );
    assert!(drawn_soon(&mut vcx, "link-card-12-0"), "the card shows");
    assert!(vcx.debug_bounds("external-load-12-0").is_none());
    assert!(
        vcx.debug_bounds("external-load-13-0").is_some(),
        "only the pressed link loads"
    );

    click(&mut vcx, "external-load-13-0");
    assert!(!drawn_soon(&mut vcx, "link-card-13-0"), "nothing to show");
    assert!(
        vcx.debug_bounds("external-load-13-0").is_none(),
        "no button"
    );
    assert_eq!(
        sites.fetched("empty.example.org"),
        1,
        "fetched once, not on every frame"
    );

    click(&mut vcx, "external-load-14-0");
    assert!(drawn_soon(&mut vcx, "video-link-14-0"));
    assert!(vcx.debug_bounds("video-link-play-14-0").is_some());
    assert!(
        (sites.previews.lock().unwrap().iter()).any(|u| u
            == "https://www.youtube.com/oembed?url=https://www.youtube.com/watch?v=abc123&format=json"),
        "the title comes from YouTube's oEmbed answer"
    );
    assert_eq!(sites.fetched("empty.example.org"), 1);
    vcx.update(|_, cx| {
        Tokio::shutdown(cx, std::time::Duration::from_secs(1));
    });
}

/// A page preview that failed shows as in the current client: the host,
/// "Preview unavailable", and Retry only when the site could not be reached.
/// The failure is not fetched again on redraws; Retry fetches it exactly
/// once more, and the card shows.
#[gpui::test]
fn a_failed_site_preview_shows_its_host_and_retries_once(cx: &mut TestAppContext) {
    use owncord_bridge::Tokio;
    use std::sync::atomic::Ordering;

    let texts = [
        "see https://down.example.org/",
        "and https://blocked.example.org/",
    ];
    let (sites, mut vcx, _) = with_site_links(cx, &texts);
    sites.down.store(true, Ordering::SeqCst);
    click(&mut vcx, "external-load-12-0");
    click(&mut vcx, "external-consent-auto");
    assert!(drawn_soon(&mut vcx, "link-failed-12-0"));
    assert!(vcx.debug_bounds("link-retry-12-0").is_some());
    assert!(drawn_soon(&mut vcx, "link-failed-13-0"));
    assert!(
        vcx.debug_bounds("link-retry-13-0").is_none(),
        "a refusal is final"
    );
    for _ in 0..5 {
        vcx.update(|w, _| w.refresh());
        vcx.run_until_parked();
    }
    assert_eq!(sites.fetched("down.example.org"), 1, "no refetch loop");

    sites.down.store(false, Ordering::SeqCst);
    click(&mut vcx, "link-retry-12-0");
    assert!(drawn_soon(&mut vcx, "link-card-12-0"));
    assert!(vcx.debug_bounds("link-failed-12-0").is_none());
    for _ in 0..5 {
        vcx.update(|w, _| w.refresh());
        vcx.run_until_parked();
    }
    assert_eq!(sites.fetched("down.example.org"), 2, "one more fetch");
    assert_eq!(sites.fetched("blocked.example.org"), 1);
    vcx.update(|_, cx| {
        Tokio::shutdown(cx, std::time::Duration::from_secs(1));
    });
}

/// A single picture's row is measured as tall as the picture's box, not as
/// a picture as wide as the column (G-454).
#[gpui::test]
fn a_single_picture_row_is_as_tall_as_its_picture(cx: &mut TestAppContext) {
    use owncord_client::types::{Attachment, DeltaGroup, DeltaKind, Rev};

    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut texts = vec!["hello"; 12];
    texts.push("a picture");
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts);
    let mut row = (*rows[12]).clone();
    row.attachments = Arc::from(vec![Attachment {
        id: "a1".into(),
        filename: "a.png".into(),
        size: 5,
        mime_type: Some("image/png".into()),
        url: None,
        width: Some(800),
        height: Some(600),
        duration_ms: None,
        waveform: None,
    }]);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: vec![Arc::new(row)],
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    let row = bounds(&mut vcx, "message-row-12");
    // 800 x 600 fits 420 x 315; the text line and padding add under 80 px.
    assert!(row.size.height < px(315. + 80.), "{row:?}");
    assert!(row.size.height > px(315.), "{row:?}");
}
