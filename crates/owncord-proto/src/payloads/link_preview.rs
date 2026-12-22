//! Link preview cards the server builds: `message_link_previews` and the
//! `link_previews` array on history messages (protocol.md
//! "message_link_previews", api.md message object).
//!
//! A card is read one by one: a malformed card is dropped, not the frame.
//! Text is capped, a card with nothing to show is dropped, and an image hash
//! that is not 64 lower-case hex characters drops the image (the hash becomes
//! a URL path segment).

use super::ServerPayload;
use crate::ServerMsgType;
use crate::ids::{ChannelId, MessageId};
use serde::{Deserialize, Deserializer};
use std::fmt;

/// Most cards a message carries (the server previews at most five links).
pub const MAX_LINK_PREVIEWS: usize = 5;

/// Longest card text kept, in bytes; longer text is cut at a character
/// boundary.
pub const MAX_CARD_TEXT_BYTES: usize = 2048;

/// Longest card URL kept, in bytes; a longer URL drops the card.
pub const MAX_CARD_URL_BYTES: usize = 2048;

/// Largest thumbnail side the client accepts (the server sends <= 640).
const MAX_THUMB_SIDE: u32 = 4096;

/// The SHA-256 name of a stored thumbnail: 64 lower-case hex characters,
/// checked on decode, so it is safe as a URL path segment.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImageHash(String);

impl ImageHash {
    /// Checks `raw`.
    pub fn parse(raw: &str) -> Option<Self> {
        (raw.len() == 64 && raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .then(|| Self(raw.to_owned()))
    }

    /// The hash text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A card's thumbnail, fetched from `/api/v1/link-previews/images/{hash}`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LinkPreviewImage {
    /// The thumbnail's name.
    pub hash: ImageHash,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// One link card. Content-bearing: `Debug` prints sizes only.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct LinkPreview {
    /// The link, normalised by the server; `http` or `https` only.
    pub url: String,
    /// Page title.
    pub title: Option<String>,
    /// Page description.
    pub description: Option<String>,
    /// Site name (`"YouTube"` for a YouTube card).
    pub site_name: Option<String>,
    /// Thumbnail; a link that is a picture has only this.
    pub image: Option<LinkPreviewImage>,
}

impl LinkPreview {
    /// Whether the card is a bare picture (a link to an image).
    pub fn is_image_only(&self) -> bool {
        self.image.is_some()
            && self.title.is_none()
            && self.description.is_none()
            && self.site_name.is_none()
    }

    fn from_value(v: serde_json::Value) -> Option<Self> {
        #[derive(Deserialize)]
        struct RawImage {
            hash: String,
            width: u32,
            height: u32,
        }
        #[derive(Deserialize)]
        struct Raw {
            url: String,
            #[serde(default)]
            title: Option<String>,
            #[serde(default)]
            description: Option<String>,
            #[serde(default)]
            site_name: Option<String>,
            #[serde(default)]
            image: Option<serde_json::Value>,
        }
        let raw: Raw = serde_json::from_value(v).ok()?;
        if raw.url.len() > MAX_CARD_URL_BYTES || !web_url(&raw.url) {
            return None;
        }
        let image = raw
            .image
            .and_then(|i| serde_json::from_value::<RawImage>(i).ok())
            .and_then(|i| {
                let sides = 1..=MAX_THUMB_SIDE;
                (sides.contains(&i.width) && sides.contains(&i.height)).then_some(i)
            })
            .and_then(|i| {
                Some(LinkPreviewImage {
                    hash: ImageHash::parse(&i.hash)?,
                    width: i.width,
                    height: i.height,
                })
            });
        let card = Self {
            url: raw.url,
            title: text(raw.title),
            description: text(raw.description),
            site_name: text(raw.site_name),
            image,
        };
        let shows = card.title.is_some()
            || card.description.is_some()
            || card.site_name.is_some()
            || card.image.is_some();
        shows.then_some(card)
    }
}

impl fmt::Debug for LinkPreview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LinkPreview")
            .field("url_len", &self.url.len())
            .field("title", &self.title.is_some())
            .field("description", &self.description.is_some())
            .field("site_name", &self.site_name.is_some())
            .field("image", &self.image.is_some())
            .finish()
    }
}

/// `http://` or `https://` (any case), with something after it.
fn web_url(url: &str) -> bool {
    let lower = |n: usize| url.get(..n).map(str::to_ascii_lowercase);
    let rest = if lower(8).as_deref() == Some("https://") {
        &url[8..]
    } else if lower(7).as_deref() == Some("http://") {
        &url[7..]
    } else {
        return false;
    };
    !rest.is_empty() && !url.chars().any(char::is_control)
}

/// Blank text reads as absent; long text is cut at a character boundary.
fn text(s: Option<String>) -> Option<String> {
    let mut s = s?;
    if s.trim().is_empty() {
        return None;
    }
    if s.len() > MAX_CARD_TEXT_BYTES {
        let end = s.floor_char_boundary(MAX_CARD_TEXT_BYTES);
        s.truncate(end);
    }
    Some(s)
}

/// Reads a card array card by card: malformed or empty cards are dropped and
/// at most [`MAX_LINK_PREVIEWS`] are kept. `null` reads as no cards.
pub(super) fn cards<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<LinkPreview>, D::Error> {
    let raw = Option::<Vec<serde_json::Value>>::deserialize(d)?;
    Ok(raw
        .unwrap_or_default()
        .into_iter()
        .filter_map(LinkPreview::from_value)
        .take(MAX_LINK_PREVIEWS)
        .collect())
}

/// `message_link_previews` (server to client, sequenced): the cards for one
/// message, replacing what the client holds unless it holds cards for a
/// newer `content_version`. Content-bearing: `Debug` prints ids and counts.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct MessageLinkPreviews {
    /// The message.
    pub message_id: MessageId,
    /// Its channel or DM.
    pub channel_id: ChannelId,
    /// The message version the cards were built for (its `edited_at`, else
    /// its `timestamp`); plain string order is time order.
    #[serde(deserialize_with = "super::wire::time")]
    pub content_version: String,
    /// The cards; empty removes them.
    #[serde(deserialize_with = "cards")]
    pub link_previews: Vec<LinkPreview>,
}

impl ServerPayload for MessageLinkPreviews {
    const TYPE: ServerMsgType = ServerMsgType::MessageLinkPreviews;
}

impl fmt::Debug for MessageLinkPreviews {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageLinkPreviews")
            .field("message_id", &self.message_id)
            .field("channel_id", &self.channel_id)
            .field("cards", &self.link_previews.len())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const HASH: &str = "3a20c1b0e5f9d6a7b8c9d0e1f2a3b4c5d6e7f8091a2b3c4d5e6f708192a3a316";

    fn frame(cards: serde_json::Value) -> serde_json::Value {
        json!({
            "message_id": 1104,
            "channel_id": 9,
            "content_version": "2026-11-13 10:15:30",
            "link_previews": cards,
        })
    }

    #[test]
    fn doc_sample_decodes() {
        let f: MessageLinkPreviews = serde_json::from_value(frame(json!([{
            "url": "https://example.com/post",
            "title": "A post",
            "description": "What it says",
            "site_name": "Example",
            "image": { "hash": HASH, "width": 640, "height": 336 }
        }])))
        .unwrap();
        assert_eq!(f.message_id.get(), 1104);
        assert_eq!(f.content_version, "2026-11-13T10:15:30Z");
        let c = &f.link_previews[0];
        assert_eq!(c.title.as_deref(), Some("A post"));
        let img = c.image.as_ref().unwrap();
        assert_eq!((img.hash.as_str(), img.width, img.height), (HASH, 640, 336));
        assert!(!c.is_image_only());
    }

    #[test]
    fn bad_cards_are_dropped_one_by_one() {
        let f: MessageLinkPreviews = serde_json::from_value(frame(json!([
            { "url": "javascript:alert(1)", "title": "x" },
            { "url": "https://a.example/", "title": 5 },
            { "url": "https://b.example/" },
            { "url": "https://c.example/", "title": "   " },
            { "title": "no url" },
            "nonsense",
            { "url": "HTTPS://d.example/", "title": "kept" },
        ])))
        .unwrap();
        assert_eq!(f.link_previews.len(), 1);
        assert_eq!(f.link_previews[0].url, "HTTPS://d.example/");
    }

    #[test]
    fn bad_hash_or_size_drops_only_the_image() {
        for image in [
            json!({ "hash": "../../etc/passwd", "width": 1, "height": 1 }),
            json!({ "hash": HASH.to_uppercase(), "width": 1, "height": 1 }),
            json!({ "hash": HASH, "width": 0, "height": 1 }),
            json!({ "hash": HASH, "width": 1, "height": 100_000 }),
            json!({ "hash": HASH }),
        ] {
            let f: MessageLinkPreviews = serde_json::from_value(frame(json!([
                { "url": "https://e.example/", "title": "t", "image": image }
            ])))
            .unwrap();
            assert_eq!(f.link_previews.len(), 1);
            assert!(f.link_previews[0].image.is_none());
        }
        let f: MessageLinkPreviews = serde_json::from_value(frame(json!([
            { "url": "https://e.example/a.png", "image": { "hash": "zz", "width": 1, "height": 1 } }
        ])))
        .unwrap();
        assert!(
            f.link_previews.is_empty(),
            "image-only card without a valid image shows nothing"
        );
    }

    #[test]
    fn at_most_five_cards_and_text_is_capped() {
        let many: Vec<_> = (0..9)
            .map(|i| json!({ "url": format!("https://x.example/{i}"), "title": "é".repeat(2000) }))
            .collect();
        let f: MessageLinkPreviews = serde_json::from_value(frame(json!(many))).unwrap();
        assert_eq!(f.link_previews.len(), MAX_LINK_PREVIEWS);
        let t = f.link_previews[0].title.as_ref().unwrap();
        assert!(t.len() <= MAX_CARD_TEXT_BYTES);
        assert!(t.chars().all(|c| c == 'é'));
    }

    #[test]
    fn missing_array_fails_the_frame_but_null_is_empty() {
        let mut v = frame(json!([]));
        v.as_object_mut().unwrap().remove("link_previews");
        assert!(serde_json::from_value::<MessageLinkPreviews>(v).is_err());
        let f: MessageLinkPreviews = serde_json::from_value(frame(json!(null))).unwrap();
        assert!(f.link_previews.is_empty());
    }

    #[test]
    fn debug_hides_text() {
        let f: MessageLinkPreviews = serde_json::from_value(frame(json!([
            { "url": "https://secret.example/", "title": "secret title" }
        ])))
        .unwrap();
        let s = format!("{f:?} {:?}", f.link_previews[0]);
        assert!(!s.contains("secret"));
    }
}
