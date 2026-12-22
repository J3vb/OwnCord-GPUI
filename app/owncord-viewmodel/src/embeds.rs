//! Link previews (UI-20, D-158): which embeds a message shows under its
//! text, from the cards the server built, and the links that are images on
//! another site (UI-21, D-210).
//!
//! A server-built card needs no consent: the viewer's computer contacts only
//! that server (the card text came with the message, the thumbnail from
//! `/api/v1/link-previews/images/{hash}`). A link that is itself an image is
//! fetched from its site, so it shows only once the user lets it
//! ([`concealed`]). Every other link on a server that builds no cards waits
//! for local previews.

use std::collections::HashSet;
use std::sync::Arc;

use owncord_client::ExternalChoice;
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
    /// A link to an image on another site, shown as a picture (UI-18) once
    /// the user lets it load (UI-21).
    ExternalImage {
        /// The `https` URL fetched, re-serialised by the link policy.
        url: Arc<str>,
        /// Its host as the link policy shows it.
        host: Arc<str>,
    },
}

/// Whether an item from another site shows only its "Load external content"
/// button: unless the server's choice is to load automatically, an item
/// shows once the user admitted it this run.
pub fn concealed(choice: Option<ExternalChoice>, admitted: &HashSet<Arc<str>>, url: &str) -> bool {
    choice != Some(ExternalChoice::Auto) && !admitted.contains(url)
}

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
/// nothing else) and no user information in the URL.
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
/// most five, in link order. A link that is itself an image always shows
/// as one, as the current client does, even when the server built a card
/// for it. `server_builds` is the session's `link_cards` policy; without it
/// no card shows.
pub fn embeds(rich: &RichText, cards: &[LinkPreview], server_builds: bool) -> Vec<Embed> {
    let mut out = Vec::new();
    for url in embed_links(rich) {
        if out.len() >= MAX_EMBEDS {
            break;
        }
        if is_direct_image_url(&url) {
            out.extend(external_image(&url));
            continue;
        }
        if !server_builds {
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
        assert_eq!(
            embeds(&rich, &cards, false),
            [e[2].clone()],
            "no cards built: only the image link"
        );
    }

    #[test]
    fn image_links_are_https_without_user_information_and_five_at_most() {
        let rich = owncord_text::parse(
            "http://i.example.net/a.png https://me@i.example.net/b.png \
             https://i.example.net/c.PNG https://i.example.net/page",
        );
        let e = embeds(&rich, &[], false);
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(matches!(&e[0], Embed::ExternalImage { url, .. } if url.ends_with("/c.PNG")));
        let many: Vec<String> = (0..7)
            .map(|i| format!("https://i.example.net/{i}.gif"))
            .collect();
        assert_eq!(
            embeds(&owncord_text::parse(&many.join(" ")), &[], true).len(),
            MAX_EMBEDS
        );
    }

    #[test]
    fn an_item_from_another_site_shows_after_auto_or_its_own_admission() {
        let url = "https://i.example.net/cat.png";
        let mut admitted = HashSet::new();
        assert!(concealed(None, &admitted, url));
        assert!(concealed(Some(ExternalChoice::Ask), &admitted, url));
        assert!(!concealed(Some(ExternalChoice::Auto), &admitted, url));
        admitted.insert(Arc::from(url));
        assert!(!concealed(Some(ExternalChoice::Ask), &admitted, url));
        assert!(!concealed(None, &admitted, url));
        assert!(
            concealed(
                Some(ExternalChoice::Ask),
                &admitted,
                "https://i.example.net/dog.png"
            ),
            "admitting one item admits only that one"
        );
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
