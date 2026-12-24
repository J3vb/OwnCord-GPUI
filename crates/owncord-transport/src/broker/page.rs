// Ported from J3vb/OwnCord (AGPL-3.0), Client/src-tauri/src/external_content.rs
// at c3477503efaf6f982c526e99558ea17a44bd0d13, adapted for several servers
// shown at once (D-159).

//! What a fetched body is: the sniffed image type, or a page reduced to the
//! preview fields (Open Graph, oEmbed).

use std::collections::HashMap;

use super::Failure;
use super::cache::PreviewData;
use super::fetch::Fetched;
use super::handles::MAX_URL_BYTES;

pub(super) fn is_json(content_type: &str) -> bool {
    content_type == "application/json" || content_type.ends_with("+json")
}

/// The raster type `bytes` actually is, by signature.
pub(super) fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    let at = |range: std::ops::Range<usize>| bytes.get(range);
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if at(0..4) == Some(b"RIFF") && at(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else if at(4..8) == Some(b"ftyp") && matches!(at(8..12), Some(b"avif" | b"avis")) {
        Some("image/avif")
    } else if bytes.starts_with(b"BM") {
        Some("image/bmp")
    } else {
        None
    }
}

// --- Parsing (the caller never sees a body) --------------------------------------

/// Reduce a fetched page to its preview: Open Graph for HTML, the title for
/// an oEmbed document. Any other JSON is not a preview.
pub(super) fn reduce_page(fetched: &Fetched) -> Result<PreviewData, Failure> {
    if is_json(&fetched.content_type) {
        return parse_oembed(&fetched.body).ok_or(Failure::WrongType);
    }
    let html = String::from_utf8_lossy(&fetched.body);
    let tags = parse_og_tags(&html);
    // Resolved against the page, then vetted like any other destination: the
    // image is fetched later, by handle, under the same policy.
    let image_url = tags
        .image
        .as_deref()
        .filter(|s| !s.is_empty())
        .and_then(|s| fetched.url.join(s).ok())
        .map(String::from)
        .filter(|u| u.len() <= MAX_URL_BYTES);
    Ok(PreviewData {
        title: tags.title,
        description: tags.description,
        site_name: tags.site_name,
        image_url,
        image_width: tags.image_width,
        image_height: tags.image_height,
    })
}

/// Reads `body` as a page of another site, for the target in `fuzz/`.
#[cfg(fuzzing)]
#[expect(clippy::expect_used, reason = "only in the fuzz target")]
pub fn fuzz_page(content_type: &str, body: &[u8]) {
    let url = reqwest::Url::parse("https://example.org/a/");
    let _ = reduce_page(&Fetched {
        body: body.to_vec(),
        content_type: content_type.to_owned(),
        url: url.expect("a valid address"),
    });
}

/// The title of an oEmbed document (a JSON object with `type` and
/// `version`).
pub(super) fn parse_oembed(body: &[u8]) -> Option<PreviewData> {
    let doc: serde_json::Value = serde_json::from_slice(body).ok()?;
    let obj = doc.as_object()?;
    if !obj.contains_key("type") || !obj.contains_key("version") {
        return None;
    }
    Some(PreviewData {
        title: obj
            .get("title")
            .and_then(serde_json::Value::as_str)
            .map(cap_text),
        ..PreviewData::default()
    })
}

/// Longest string any preview field carries out of the broker.
pub(super) const MAX_FIELD_CHARS: usize = 1024;

fn cap_text(s: &str) -> String {
    s.chars().take(MAX_FIELD_CHARS).collect()
}

/// Open Graph fields, as the current client's old `parseOgTags` read them.
#[derive(Debug, Default, PartialEq)]
pub(super) struct OgTags {
    pub(super) title: Option<String>,
    pub(super) description: Option<String>,
    pub(super) image: Option<String>,
    pub(super) site_name: Option<String>,
    pub(super) image_width: Option<u32>,
    pub(super) image_height: Option<u32>,
}

/// Open Graph tags on html5ever's spec tokenizer rather than a regex: linear
/// time on hostile input, and meta-like text inside comments, scripts and
/// styles is not a tag.
///
/// Precedence:
/// - For each name in order, the FIRST `meta[property=name]` in document
///   order wins, else the first `meta[name=name]`. An element that matches
///   but has no `content` attribute yields nothing and the next name is
///   tried; an empty `content` is an empty string, not absent.
/// - title = og:title, else the first `<title>`'s text, trimmed.
/// - description = og:description, else description.
pub(super) fn parse_og_tags(html: &str) -> OgTags {
    use std::cell::RefCell;

    use html5ever::tendril::StrTendril;
    use html5ever::tokenizer::states::RawKind;
    use html5ever::tokenizer::{
        BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
    };

    #[derive(Default)]
    struct TagState {
        by_property: HashMap<String, Option<String>>,
        by_name: HashMap<String, Option<String>>,
        title: Option<String>,
        in_first_title: bool,
    }
    struct Sink(RefCell<TagState>);

    impl TokenSink for Sink {
        type Handle = ();
        fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
            let mut s = self.0.borrow_mut();
            match token {
                Token::TagToken(tag) if tag.kind == TagKind::StartTag => match &*tag.name {
                    "meta" => {
                        let attr = |n: &str| {
                            tag.attrs
                                .iter()
                                .find(|a| &*a.name.local == n)
                                .map(|a| a.value.to_string())
                        };
                        let content = attr("content");
                        if let Some(p) = attr("property") {
                            s.by_property.entry(p).or_insert_with(|| content.clone());
                        }
                        if let Some(n) = attr("name") {
                            s.by_name.entry(n).or_insert(content);
                        }
                    }
                    "title" => {
                        if s.title.is_none() {
                            s.title = Some(String::new());
                            s.in_first_title = true;
                        }
                        return TokenSinkResult::RawData(RawKind::Rcdata);
                    }
                    "textarea" => return TokenSinkResult::RawData(RawKind::Rcdata),
                    "script" => return TokenSinkResult::RawData(RawKind::ScriptData),
                    "style" | "xmp" | "iframe" | "noembed" | "noframes" => {
                        return TokenSinkResult::RawData(RawKind::Rawtext);
                    }
                    "plaintext" => return TokenSinkResult::Plaintext,
                    _ => {}
                },
                Token::TagToken(tag) if &*tag.name == "title" => s.in_first_title = false,
                Token::CharacterTokens(text) if s.in_first_title => {
                    if let Some(t) = s.title.as_mut() {
                        t.push_str(&text);
                    }
                }
                _ => {}
            }
            TokenSinkResult::Continue
        }
    }

    let tokenizer = Tokenizer::new(
        Sink(RefCell::new(TagState::default())),
        TokenizerOpts::default(),
    );
    let input = BufferQueue::default();
    input.push_back(StrTendril::from_slice(html));
    let _ = tokenizer.feed(&input);
    tokenizer.end();
    let state = tokenizer.sink.0.into_inner();

    let meta = |names: &[&str]| -> Option<String> {
        names.iter().find_map(|n| {
            state
                .by_property
                .get(*n)
                .or_else(|| state.by_name.get(*n))
                .cloned()
                .flatten()
        })
    };
    let dimension = |n: &str| meta(&[n]).and_then(|v| v.trim().parse::<u32>().ok());
    OgTags {
        title: meta(&["og:title"])
            .or_else(|| state.title.as_deref().map(|t| t.trim().to_owned()))
            .map(|t| cap_text(&t)),
        description: meta(&["og:description", "description"]).map(|t| cap_text(&t)),
        image: meta(&["og:image"]),
        site_name: meta(&["og:site_name"]).map(|t| cap_text(&t)),
        image_width: dimension("og:image:width"),
        image_height: dimension("og:image:height"),
    }
}
