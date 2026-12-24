//! Link previews (UI-20, D-158): which embeds a message shows under its
//! text, from the cards the server built, and the links that are images on
//! another site (UI-21, D-210).
//!
//! A server-built card needs no consent: the viewer's computer contacts only
//! that server (the card text came with the message, the thumbnail from
//! `/api/v1/link-previews/images/{hash}`). A link that is itself an image is
//! fetched from its site, so it shows only once the user lets it
//! (`external::concealed` in owncord-services). So does every other link on a server that builds no
//! cards, or whose card holds only an image: it is previewed through the
//! broker (D-211), a YouTube link as a video card.

use std::sync::Arc;

use owncord_client::ExternalChoice;
use owncord_client::images::SitePreview;
use owncord_client::types::{LinkPreview, LinkPreviewImage};
pub use owncord_text::embed_link::youtube_id;
use owncord_text::embed_link::{
    MAX_EMBEDS, before_image_link, card_matches, embed_links, is_direct_image_url, youtube_oembed,
    youtube_still,
};
use owncord_text::link::check_link;
use owncord_text::{LinkForm, PlainTextLimits, RichText, is_blank, sanitize_plain};

/// Where a card shows its thumbnail: a server-stored picture, or
/// [`SitePicture`] for a card previewed through the broker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardImage<I = LinkPreviewImage> {
    /// No thumbnail.
    None,
    /// 80 px at the right of the text.
    Side(I),
    /// Full card width under the text: the site gave a wide picture.
    Wide(I),
}

/// The picture of a page previewed through the broker, fetched by the
/// page's URL (`ImageSource::PreviewImage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SitePicture {
    /// Its size as the page states it; always known for a wide one.
    pub size: Option<(u32, u32)>,
}

/// A card previewed through the broker, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteCard {
    /// Page title, one line.
    pub title: Option<Arc<str>>,
    /// Page description.
    pub description: Option<Arc<str>>,
    /// The picture and where it goes.
    pub image: CardImage<SitePicture>,
}

/// One embed under a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Embed {
    /// A page card.
    Card {
        /// The URL to open, re-serialised by the link policy.
        open: Arc<str>,
        /// The link's host as the link policy shows it.
        host: Arc<str>,
        /// Page title, one line.
        title: Option<Arc<str>>,
        /// Page description.
        description: Option<Arc<str>>,
        /// The thumbnail and where it goes.
        image: CardImage,
    },
    /// A YouTube video: title and still; playing opens the browser.
    Video {
        /// The URL to open.
        open: Arc<str>,
        /// The video title, if the server found one.
        title: Option<Arc<str>>,
        /// The still the server stored.
        still: Option<LinkPreviewImage>,
    },
    /// A link to an image on another site, shown as a picture (UI-18) once
    /// the user lets it load (UI-21).
    ExternalImage {
        /// The `https` URL fetched, re-serialised by the link policy.
        url: Arc<str>,
        /// Its host as the link policy shows it.
        host: Arc<str>,
    },
    /// A page with no server card, previewed through the broker once the
    /// user lets it load (UI-21); drawn as a page card ([`site_card`]), or
    /// not at all when the page gives nothing to show.
    SitePage {
        /// The `https` URL previewed and opened, re-serialised.
        url: Arc<str>,
        /// Its host as the link policy shows it.
        host: Arc<str>,
    },
    /// A YouTube video with no server card, once the user lets it load: the
    /// still from YouTube and the title from its oEmbed answer.
    SiteVideo {
        /// The URL to open, re-serialised; the consent is for it.
        url: Arc<str>,
        /// Its host as the link policy shows it.
        host: Arc<str>,
        /// The still, `mqdefault.jpg` (320 x 180).
        still: Arc<str>,
        /// The oEmbed document whose title the broker reads.
        oembed: Arc<str>,
    },
}

/// The kinds of embed the user wants to see (Settings > Text & images);
/// a kind turned off leaves its link as text and fetches nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmbedKinds {
    /// Cards of linked pages.
    pub pages: bool,
    /// Video cards.
    pub videos: bool,
    /// Linked images.
    pub images: bool,
}

impl Default for EmbedKinds {
    fn default() -> Self {
        Self {
            pages: true,
            videos: true,
            images: true,
        }
    }
}

impl EmbedKinds {
    /// Whether a kind that was shown in `before` no longer is.
    pub fn hides_more_than(self, before: Self) -> bool {
        (before.pages && !self.pages)
            || (before.videos && !self.videos)
            || (before.images && !self.images)
    }
}

/// The size of YouTube's `mqdefault.jpg` still.
pub const YOUTUBE_STILL: (u32, u32) = (320, 180);

/// What the Load button of a concealed item does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadPress {
    /// Ask how this server treats content from other sites (the dialog).
    AskServer,
    /// Load just this item.
    Admit,
}

/// The Load button's action under the server's `choice`.
pub fn load_press(choice: Option<ExternalChoice>) -> LoadPress {
    match choice {
        None => LoadPress::AskServer,
        Some(_) => LoadPress::Admit,
    }
}

/// The embed for a bare link to an image: only `https` (the broker fetches
/// nothing else) that opens without asking.
fn external_image(url: &str) -> Option<Embed> {
    let check = check_link(url, LinkForm::Bare, |_| false)?;
    if check.confirm || check.url.scheme() != "https" {
        return None;
    }
    Some(Embed::ExternalImage {
        url: Arc::from(String::from(check.url)),
        host: Arc::from(check.display_host),
    })
}

/// The text to draw over `embeds`, the embeds of `rich`, when the last of
/// them is a picture that stands in for its link: a message that is only a
/// link to an image, or ends with one on a line of its own, such as a picked
/// GIF. `None` when all of the text shows.
pub fn text_over(rich: &RichText, embeds: &[Embed]) -> Option<RichText> {
    let picture = embeds.last()?;
    if !matches!(picture, Embed::ExternalImage { .. }) {
        return None;
    }
    let (text, link) = before_image_link(rich)?;
    (external_image(&link).as_ref() == Some(picture)).then_some(text)
}

/// The embed for a link with no server card: a YouTube video, or a page
/// preview for an `https` link. Never a link that asks before it opens.
fn site(url: &str) -> Option<Embed> {
    let check = check_link(url, LinkForm::Bare, |_| false)?;
    if check.confirm {
        return None;
    }
    let host: Arc<str> = Arc::from(check.display_host);
    let open: Arc<str> = Arc::from(String::from(check.url));
    if let Some(id) = youtube_id(url) {
        return Some(Embed::SiteVideo {
            url: open,
            host,
            still: Arc::from(youtube_still(&id)),
            oembed: Arc::from(youtube_oembed(&id)),
        });
    }
    (open.starts_with("https://")).then_some(Embed::SitePage { url: open, host })
}

/// Smallest width of a wide picture, in pixels (the server stores at most
/// 640).
const WIDE_MIN_WIDTH: u32 = 320;

/// A picture is wide when it is at least 1.5 times as wide as it is tall.
fn is_wide((width, height): (u32, u32)) -> bool {
    width >= WIDE_MIN_WIDTH && u64::from(width) * 2 >= u64::from(height) * 3
}

/// The card for a page previewed through the broker; `None` when it has no
/// title, description or picture, so nothing is drawn for it.
pub fn site_card(p: &SitePreview) -> Option<SiteCard> {
    let title = shown(p.title.as_deref(), TITLE);
    let description = shown(p.description.as_deref(), DESCRIPTION);
    let picture = SitePicture { size: p.image_size };
    let image = match p.image_size {
        _ if !p.has_image => CardImage::None,
        Some(size) if is_wide(size) => CardImage::Wide(picture),
        _ => CardImage::Side(picture),
    };
    if title.is_none() && description.is_none() && image == CardImage::None {
        return None;
    }
    Some(SiteCard {
        title,
        description,
        image,
    })
}

/// A video's title from its oEmbed answer, if it has a usable one.
pub fn site_video_title(p: &SitePreview) -> Option<Arc<str>> {
    shown(p.title.as_deref(), TITLE)
}

/// Card text: no bidi or zero-width tricks, trimmed, `None` when it shows
/// nothing (zero-width characters alone count as blank).
fn shown(text: Option<&str>, limits: PlainTextLimits) -> Option<Arc<str>> {
    let clean = sanitize_plain(text?, limits);
    let t = clean.trim();
    (!is_blank(t)).then(|| Arc::from(t))
}

const DESCRIPTION: PlainTextLimits = PlainTextLimits {
    max_chars: 600,
    single_line: false,
    max_combining_run: PlainTextLimits::TEXT.max_combining_run,
};

const TITLE: PlainTextLimits = PlainTextLimits {
    max_chars: 300,
    single_line: true,
    max_combining_run: PlainTextLimits::TEXT.max_combining_run,
};

/// The embeds of a message with text `rich` and server cards `cards`, at
/// most five, in link order. A link that is itself an image always shows
/// as one, as the current client does, even when the server built a card
/// for it. `server_builds` is the session's `link_cards` policy: with it a
/// link shows its server card and a link without one shows nothing; without
/// it, and for a card that holds only an image, the link is previewed
/// through the broker ([`Embed::SitePage`], [`Embed::SiteVideo`]). A link
/// whose kind is not in `kinds` shows nothing and takes none of the five.
pub fn embeds(
    rich: &RichText,
    cards: &[LinkPreview],
    server_builds: bool,
    kinds: EmbedKinds,
) -> Vec<Embed> {
    let mut out = Vec::new();
    for url in embed_links(rich) {
        if out.len() >= MAX_EMBEDS {
            break;
        }
        if is_direct_image_url(&url) {
            if kinds.images {
                out.extend(external_image(&url));
            }
            continue;
        }
        let video = youtube_id(&url).is_some();
        if !(if video { kinds.videos } else { kinds.pages }) {
            continue;
        }
        if !server_builds {
            out.extend(site(&url));
            continue;
        }
        let Some(card) = cards.iter().find(|c| card_matches(&c.url, &url)) else {
            continue;
        };
        if card.is_image_only() {
            out.extend(site(&url));
            continue;
        }
        let Some(check) = check_link(&url, LinkForm::Bare, |_| false).filter(|c| !c.confirm) else {
            continue;
        };
        let open: Arc<str> = Arc::from(String::from(check.url));
        let title = shown(card.title.as_deref(), TITLE);
        if video {
            out.push(Embed::Video {
                open,
                title,
                still: card.image.clone(),
            });
            continue;
        }
        let description = shown(card.description.as_deref(), DESCRIPTION);
        let image = match &card.image {
            Some(i) if is_wide((i.width, i.height)) => CardImage::Wide(i.clone()),
            Some(i) => CardImage::Side(i.clone()),
            None => CardImage::None,
        };
        if title.is_none() && description.is_none() && image == CardImage::None {
            continue;
        }
        out.push(Embed::Card {
            open,
            host: Arc::from(check.display_host),
            title,
            description,
            image,
        });
    }
    out
}

#[cfg(test)]
mod tests {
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
}
