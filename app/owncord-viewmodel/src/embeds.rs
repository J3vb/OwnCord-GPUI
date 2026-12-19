//! Link previews (UI-20, D-158): which embeds a message shows under its
//! text, from the cards the server built.
//!
//! A server that builds cards (`ready.capabilities.link_previews`) is the
//! only source here: the viewer's computer contacts only that server (the
//! card text came with the message, the thumbnail from
//! `/api/v1/link-previews/images/{hash}`), so no external-content consent
//! applies. A link that is itself an image, and every link on a server that
//! builds no cards, is fetched from its site and waits for UI-21.

use std::sync::Arc;

use owncord_client::types::{LinkPreview, LinkPreviewImage};
use owncord_text::embed_link::{
    MAX_EMBEDS, card_matches, embed_links, is_direct_image_url, youtube_id,
};
use owncord_text::link::check_link;
use owncord_text::{LinkForm, PlainTextLimits, RichText, sanitize_plain};

/// Where a card shows its thumbnail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardImage {
    /// No thumbnail.
    None,
    /// 80 px at the right of the text.
    Side(LinkPreviewImage),
    /// Full card width under the text: the site gave a wide picture.
    Wide(LinkPreviewImage),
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
}

/// Smallest width of a wide picture, in pixels (the server stores at most
/// 640).
const WIDE_MIN_WIDTH: u32 = 320;

/// A picture is wide when it is at least 1.5 times as wide as it is tall.
fn is_wide(i: &LinkPreviewImage) -> bool {
    i.width >= WIDE_MIN_WIDTH && u64::from(i.width) * 2 >= u64::from(i.height) * 3
}

/// Card text: no bidi or zero-width tricks, trimmed, `None` when blank.
fn shown(text: Option<&str>, limits: PlainTextLimits) -> Option<Arc<str>> {
    let clean = sanitize_plain(text?, limits);
    let t = clean.trim();
    (!t.is_empty()).then(|| Arc::from(t))
}

const DESCRIPTION: PlainTextLimits = PlainTextLimits {
    max_chars: 600,
    single_line: false,
    max_combining_run: 4,
};

const TITLE: PlainTextLimits = PlainTextLimits {
    max_chars: 300,
    single_line: true,
    max_combining_run: 4,
};

/// The embeds of a message with text `rich` and server cards `cards`, at
/// most five. `server_builds` is the session's `link_cards` policy; without
/// it nothing shows yet.
pub fn embeds(rich: &RichText, cards: &[LinkPreview], server_builds: bool) -> Vec<Embed> {
    if !server_builds || cards.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for url in embed_links(rich) {
        if out.len() >= MAX_EMBEDS {
            break;
        }
        if is_direct_image_url(&url) {
            continue;
        }
        let Some(card) = cards.iter().find(|c| card_matches(&c.url, &url)) else {
            continue;
        };
        if card.is_image_only() {
            continue;
        }
        let Some(check) = check_link(&url, LinkForm::Bare, |_| false) else {
            continue;
        };
        let open: Arc<str> = Arc::from(String::from(check.url));
        let title = shown(card.title.as_deref(), TITLE);
        if youtube_id(&url).is_some() {
            out.push(Embed::Video {
                open,
                title,
                still: card.image.clone(),
            });
            continue;
        }
        let description = shown(card.description.as_deref(), DESCRIPTION);
        let image = match &card.image {
            Some(i) if is_wide(i) => CardImage::Wide(i.clone()),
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
        let e = embeds(&rich, &cards, true);
        assert_eq!(e.len(), 2, "the image link waits for the local fetch");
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
        assert!(
            embeds(&rich, &cards, false).is_empty(),
            "no cards built: none yet"
        );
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
        let e = embeds(&rich, &cards, true);
        assert_eq!(e.len(), 1);
        assert!(matches!(
            &e[0],
            Embed::Card {
                image: CardImage::Wide(_),
                ..
            }
        ));
    }
}
