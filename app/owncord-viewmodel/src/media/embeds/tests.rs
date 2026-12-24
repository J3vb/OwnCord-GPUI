//! Tests of `embeds`.

use super::*;

const ALL: EmbedKinds = EmbedKinds {
    pages: true,
    videos: true,
    images: true,
};
use owncord_client::types::ImageHash;

fn image(width: u32, height: u32) -> Option<LinkPreviewImage> {
    Some(LinkPreviewImage {
        hash: ImageHash::parse(&"a".repeat(64))?,
        width,
        height,
    })
}

fn card(url: &str, title: Option<&str>, image: Option<LinkPreviewImage>) -> LinkPreview {
    LinkPreview {
        url: url.into(),
        title: title.map(Into::into),
        description: None,
        site_name: None,
        image,
    }
}

/// The text goes only when a picture is drawn in its place.
#[test]
fn a_link_shows_as_text_when_no_picture_stands_in_for_it() {
    let over = |text: &str, kinds| {
        let rich = owncord_text::parse(text);
        let list = embeds(&rich, &[], false, kinds);
        text_over(&rich, &list).map(|t| t.text().to_owned())
    };
    let gif = "look\nhttps://i.example.net/cat.gif";
    assert_eq!(over(gif, ALL).as_deref(), Some("look"));
    let off = EmbedKinds {
        images: false,
        ..ALL
    };
    assert_eq!(over(gif, off), None, "linked images are off");
    let plain = "http://i.example.net/cat.gif";
    assert_eq!(over(plain, ALL), None, "only https is fetched");
    let mut many: String = (0..5)
        .map(|n| format!("https://i.example.net/{n}.png\n"))
        .collect();
    many.push_str("https://i.example.net/cat.gif");
    assert_eq!(over(&many, ALL), None, "past the fifth embed");
}

#[test]
fn cards_follow_the_links_in_the_text() {
    let rich = owncord_text::parse(
        "https://blog.example.org/a https://youtu.be/abc123 https://i.example.net/cat.png",
    );
    let mut blog = card(
        "https://blog.example.org/a",
        Some(" Self-hosting "),
        image(200, 200),
    );
    blog.description = Some("What we learned".into());
    let cards = [
        card("https://youtu.be/abc123", Some("Speedrun"), image(640, 360)),
        blog,
        card("https://i.example.net/cat.png", None, image(640, 480)),
    ];
    let e = embeds(&rich, &cards, true, ALL);
    assert_eq!(e.len(), 3);
    assert_eq!(
        e[2],
        Embed::ExternalImage {
            url: "https://i.example.net/cat.png".into(),
            host: "i.example.net".into(),
        },
        "the image link is fetched from its site, card or not"
    );
    let Embed::Card {
        host, title, image, ..
    } = &e[0]
    else {
        panic!("card first: {e:?}");
    };
    assert_eq!(&**host, "blog.example.org");
    assert_eq!(title.as_deref(), Some("Self-hosting"));
    assert!(matches!(image, CardImage::Side(_)));
    assert!(matches!(&e[1], Embed::Video { title: Some(t), .. } if &**t == "Speedrun"));
    let local = embeds(&rich, &cards, false, ALL);
    assert_eq!(local.len(), 3, "no cards built: every link from its site");
    assert_eq!(
        local[0],
        Embed::SitePage {
            url: "https://blog.example.org/a".into(),
            host: "blog.example.org".into(),
        }
    );
    assert_eq!(
        local[1],
        Embed::SiteVideo {
            url: "https://youtu.be/abc123".into(),
            host: "youtu.be".into(),
            still: "https://img.youtube.com/vi/abc123/mqdefault.jpg".into(),
            oembed: "https://www.youtube.com/oembed?url=https://www.youtube.com/watch?v=abc123&format=json".into(),
        }
    );
    assert_eq!(local[2], e[2]);
}

/// Where the server builds cards, a link it has no card for shows
/// nothing and never asks; a card holding only an image falls back to
/// the preview from the site, as in the current client.
#[test]
fn a_server_that_builds_cards_never_hands_its_links_to_the_broker() {
    let rich = owncord_text::parse(
        "https://blog.example.org/a https://youtu.be/abc123 https://pics.example/p",
    );
    let cards = [card("https://pics.example/p", None, image(640, 480))];
    assert!(cards[0].is_image_only());
    let e = embeds(&rich, &cards, true, ALL);
    assert_eq!(
        e,
        [Embed::SitePage {
            url: "https://pics.example/p".into(),
            host: "pics.example".into(),
        }]
    );
}

/// Only `https` pages are previewed (the broker fetches nothing else);
/// a YouTube link of either scheme gets its video card, as its still and
/// title come from fixed `https` addresses. Links with user information
/// get nothing; five embeds at most.
#[test]
fn links_without_cards_are_https_pages_or_videos() {
    let rich = owncord_text::parse(
        "http://blog.example.org/a https://me@blog.example.org/b              http://www.youtube.com/watch?v=abc123 https://blog.example.org/c",
    );
    let e = embeds(&rich, &[], false, ALL);
    assert_eq!(e.len(), 2, "{e:?}");
    assert!(matches!(&e[0], Embed::SiteVideo { url, .. } if url.starts_with("http://")));
    assert!(matches!(&e[1], Embed::SitePage { url, .. } if url.ends_with("/c")));
    let many: Vec<String> = (0..7)
        .map(|i| format!("https://blog.example.org/{i}"))
        .collect();
    assert_eq!(
        embeds(&owncord_text::parse(&many.join(" ")), &[], false, ALL).len(),
        MAX_EMBEDS
    );
}

/// Edge case (b): a page whose preview has no title, description or
/// picture gets no card; a picture goes at the side, or under the text
/// when the page states a wide size.
#[test]
fn site_cards_show_what_the_page_gave() {
    assert_eq!(site_card(&SitePreview::default()), None);
    let blank = SitePreview {
        title: Some(" \u{200b}\u{200d}\u{feff} ".into()),
        site_name: Some("Example".into()),
        image_size: Some((640, 336)),
        ..SitePreview::default()
    };
    assert_eq!(site_card(&blank), None, "a size without a picture is none");
    let page = |size| SitePreview {
        title: Some(" Cable clip ".into()),
        has_image: true,
        image_size: size,
        ..SitePreview::default()
    };
    let c = site_card(&page(Some((640, 336)))).unwrap();
    assert_eq!(c.title.as_deref(), Some("Cable clip"));
    assert_eq!(
        c.image,
        CardImage::Wide(SitePicture {
            size: Some((640, 336))
        })
    );
    assert_eq!(
        site_card(&page(None)).unwrap().image,
        CardImage::Side(SitePicture { size: None })
    );
    assert_eq!(
        site_card(&page(Some((200, 200)))).unwrap().image,
        CardImage::Side(SitePicture {
            size: Some((200, 200))
        })
    );
    let only_picture = SitePreview {
        has_image: true,
        ..SitePreview::default()
    };
    assert!(site_card(&only_picture).is_some());
    assert_eq!(site_video_title(&page(None)).as_deref(), Some("Cable clip"));
    assert_eq!(site_video_title(&SitePreview::default()), None);
}

#[test]
fn image_links_are_https_without_user_information_and_five_at_most() {
    let rich = owncord_text::parse(
        "http://i.example.net/a.png https://me@i.example.net/b.png \
         https://i.example.net/c.PNG https://i.example.net/page",
    );
    let e = embeds(&rich, &[], true, ALL);
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(matches!(&e[0], Embed::ExternalImage { url, .. } if url.ends_with("/c.PNG")));
    let many: Vec<String> = (0..7)
        .map(|i| format!("https://i.example.net/{i}.gif"))
        .collect();
    assert_eq!(
        embeds(&owncord_text::parse(&many.join(" ")), &[], true, ALL).len(),
        MAX_EMBEDS
    );
}

#[test]
fn the_first_load_press_on_a_server_asks() {
    assert_eq!(load_press(None), LoadPress::AskServer);
    assert_eq!(load_press(Some(ExternalChoice::Ask)), LoadPress::Admit);
}

#[test]
fn a_wide_picture_goes_under_the_text_and_empty_cards_show_nothing() {
    let rich = owncord_text::parse("https://printables.example/model/1182 https://x.example/");
    let mut empty = card("https://x.example/", Some("  "), None);
    empty.site_name = Some("Example".into());
    let cards = [
        card(
            "https://printables.example/model/1182",
            Some("Cable clip"),
            image(640, 336),
        ),
        empty,
    ];
    let e = embeds(&rich, &cards, true, ALL);
    assert_eq!(e.len(), 1);
    assert!(matches!(
        &e[0],
        Embed::Card {
            image: CardImage::Wide(_),
            ..
        }
    ));
}

/// A kind turned off shows nothing, on servers with and without cards,
/// and leaves its place to the links after it.
#[test]
fn a_kind_turned_off_shows_nothing_and_takes_no_place() {
    let text = "https://i.example.net/cat.png https://youtu.be/abc123 https://a.example.org/";
    let rich = owncord_text::parse(text);
    let cards = [
        card("https://youtu.be/abc123", Some("Speedrun"), None),
        card("https://a.example.org/", Some("A"), None),
    ];
    let off = |pages, videos, images| EmbedKinds {
        pages,
        videos,
        images,
    };
    for builds in [true, false] {
        let kinds = |k| embeds(&rich, &cards, builds, k);
        let all = kinds(ALL);
        assert_eq!(all.len(), 3);
        assert_eq!(kinds(off(true, true, false)), all[1..]);
        assert_eq!(kinds(off(false, true, true)), all[..2]);
        assert_eq!(
            kinds(off(true, false, true)),
            [all[0].clone(), all[2].clone()]
        );
        assert_eq!(kinds(off(false, false, false)), []);
    }
    let mut many: Vec<String> = (0..5)
        .map(|i| format!("https://i.example.net/{i}.png"))
        .collect();
    many.push("https://a.example.org/".into());
    let rich = owncord_text::parse(&many.join(" "));
    assert_eq!(embeds(&rich, &cards, true, off(true, true, false)).len(), 1);
    assert!(off(false, true, true).hides_more_than(ALL));
    assert!(!ALL.hides_more_than(off(false, false, false)));
}
