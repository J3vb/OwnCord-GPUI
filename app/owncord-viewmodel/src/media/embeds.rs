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
mod tests;
