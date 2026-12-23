//! Which links in a message get an embed, and how a link is matched to the
//! card the server built for it (UI-20, D-158).
//!
//! Ported from J3vb/OwnCord `Client/src/features/messaging/content/media.ts`
//! (`extractUrls`, `isDirectImageUrl`), `mediaYouTube.ts`
//! (`extractYouTubeId`) and `serverPreviews.ts` (`normalizeLinkUrl`,
//! `cardForUrl`). The normalisation cases both sides agree on are
//! OwnCord's `protocol/fixtures/link-url-normalisation.json`, copied into
//! this crate's tests.

use crate::{BlockKind, LinkForm, RichText, RunKind, Style};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::Arc;
use url::Url;

/// The most embeds one message draws; further links stay plain links.
pub const MAX_EMBEDS: usize = 5;

/// The most links of one message looked at for embeds.
const MAX_LINKS: usize = 50;

/// The links of `rich` that may get an embed, in order, each once: bare
/// URLs that are not inside a spoiler or another link. A masked link
/// (`[text](url)`) hides its address on purpose and `<url>` asks for no
/// embed, so neither gets one.
pub fn embed_links(rich: &RichText) -> Vec<Arc<str>> {
    let mut hidden = vec![false; rich.links().len()];
    for run in rich.runs() {
        if let (Some(link), Some(_)) = (run.link, run.spoiler)
            && let Some(slot) = usize::try_from(link).ok().and_then(|i| hidden.get_mut(i))
        {
            *slot = true;
        }
    }
    let mut out: Vec<Arc<str>> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for (link, hidden) in rich.links().iter().zip(hidden) {
        if out.len() >= MAX_LINKS {
            break;
        }
        if hidden || link.form != LinkForm::Bare || link.parent.is_some() {
            continue;
        }
        if seen.insert(&link.target) {
            out.push(Arc::clone(&link.target));
        }
    }
    out
}

/// Whether `url` names an image file (`.gif`, `.png`, `.jpg`, `.jpeg` or
/// `.webp` at the end of its path).
pub fn is_direct_image_url(url: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    let path = parsed.path().to_ascii_lowercase();
    [".gif", ".png", ".jpg", ".jpeg", ".webp"]
        .iter()
        .any(|ext| path.ends_with(ext))
}

/// The address and the text before it, when `rich` is only a bare link to an
/// image or ends with one on a line of its own: the picture can stand in for
/// that line. `None` for any other text, also when the address is linked
/// twice. The text before has no blocks when the link is all there is; its
/// links and spoilers keep their numbers.
///
/// Rule of J3vb/OwnCord `Client/src/features/messaging/content/media.ts`
/// (`isLoneImageEmbed`, `splitTrailingImageEmbed`).
pub fn before_image_link(rich: &RichText) -> Option<(RichText, Arc<str>)> {
    let last = rich.links().last()?;
    let id = u32::try_from(rich.links().len().checked_sub(1)?).ok()?;
    let once = (rich.links().iter())
        .filter(|l| l.target == last.target)
        .count()
        == 1;
    if last.form != LinkForm::Bare
        || last.parent.is_some()
        || !once
        || !is_direct_image_url(&last.target)
    {
        return None;
    }
    let mut parts = rich.to_parts();
    let block = parts.blocks.pop()?;
    if block.kind != BlockKind::Paragraph || block.quote_depth != 0 {
        return None;
    }
    let first = usize::try_from(block.first_run).ok()?;
    let plain =
        |r: &crate::Run| r.kind == RunKind::Text && r.style == Style::NONE && r.spoiler.is_none();
    // Blank text after the link, then the link itself.
    let mut linked = false;
    while let Some(run) = parts.runs.get(first..).and_then(<[_]>::last) {
        let blank = rich.run_text(run).trim().is_empty();
        if run.link == Some(id) && plain(run) {
            linked = true;
        } else if linked || run.link.is_some() || !blank {
            break;
        }
        parts.runs.pop();
    }
    if !linked {
        return None;
    }
    // The line break before the link, with the blanks around it.
    let mut broken = false;
    while let Some(run) = parts.runs.get_mut(first..).and_then(<[_]>::last_mut) {
        if run.link.is_some() || !plain(run) {
            break;
        }
        let text = rich.run_text(run);
        let kept = text.trim_end();
        broken |= text.get(kept.len()..).is_some_and(|t| t.contains('\n'));
        if !kept.is_empty() {
            let len = u32::try_from(kept.len()).ok()?;
            run.range.end = run.range.start.checked_add(len)?;
            break;
        }
        parts.runs.pop();
    }
    if parts.runs.len() > first {
        if !broken {
            return None;
        }
        parts.blocks.push(crate::Block {
            end_run: u32::try_from(parts.runs.len()).ok()?,
            ..block
        });
    }
    let end = parts.runs.last().map_or(0, |r| r.range.end);
    parts.text.truncate(usize::try_from(end).ok()?);
    let link = parts.links.pop()?;
    Some((RichText::new(parts).ok()?, link.target))
}

/// Hosts whose URLs name a YouTube video.
const YOUTUBE_HOSTS: [&str; 6] = [
    "www.youtube.com",
    "youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "www.youtube-nocookie.com",
    "youtube-nocookie.com",
];

/// Where a video card takes its still from (`mqdefault.jpg`, 320 x 180).
#[must_use]
pub fn youtube_still(id: &str) -> String {
    format!("https://img.youtube.com/vi/{id}/mqdefault.jpg")
}

/// The oEmbed document a video card takes its title from.
#[must_use]
pub fn youtube_oembed(id: &str) -> String {
    format!("https://www.youtube.com/oembed?url=https://www.youtube.com/watch?v={id}&format=json")
}

/// The YouTube video `url` names, or `None`. The id is 1 to 20 of
/// `[A-Za-z0-9_-]`; a YouTube link whose id is anything else gets no video
/// card (the current client shows the bare link then).
pub fn youtube_id(url: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    let path = parsed.path();
    let id = if host == "youtu.be" {
        path.strip_prefix('/').unwrap_or(path).to_owned()
    } else if YOUTUBE_HOSTS.contains(&host) {
        if path == "/watch" {
            parsed
                .query_pairs()
                .find(|(k, _)| k == "v")
                .map(|(_, v)| v.into_owned())?
        } else {
            ["/embed/", "/shorts/", "/live/"]
                .iter()
                .find_map(|p| path.strip_prefix(p))
                .and_then(|rest| rest.split('/').next())
                .map(str::to_owned)?
        }
    } else {
        return None;
    };
    let ok = (1..=20).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    ok.then_some(id)
}

/// A link spelled the way the server stores it (OwnCord's
/// `Server/linkpreview/url.go`): scheme and host lower-cased, trailing host
/// dot and default port dropped, path as Go's `EscapedPath` writes it (`/`
/// when empty), fragment dropped, query as written. `None` for a link the
/// server never previews (credentials, no host, a bad escape).
pub fn normalize_link_url(raw: &str) -> Option<String> {
    let s = raw.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    let (scheme, rest) = split_scheme(s)?;
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, rest) = rest.split_at(authority_end);
    let path_end = rest.find(['?', '#']).unwrap_or(rest.len());
    let (path, rest) = rest.split_at(path_end);
    let query_end = rest.find('#').unwrap_or(rest.len());
    let (query, fragment) = rest.split_at(query_end);
    // The current client's pattern ends `(#.*)?$`: a fragment holding a
    // line break does not match.
    if fragment.contains(['\n', '\r', '\u{2028}', '\u{2029}']) || authority.contains('@') {
        return None;
    }
    let (host, port) = split_authority(authority)?;
    let path = normalize_path(path)?;
    let default_port = (scheme == "http" && port == "80") || (scheme == "https" && port == "443");
    let host_port = if port.is_empty() || default_port {
        host
    } else {
        format!("{host}:{port}")
    };
    Some(format!("{scheme}://{host_port}{path}{query}"))
}

/// `http` or `https` (any case) and what follows `://`.
fn split_scheme(s: &str) -> Option<(&'static str, &str)> {
    for scheme in ["https", "http"] {
        let head = s.get(..scheme.len())?;
        if head.eq_ignore_ascii_case(scheme)
            && let Some(rest) = s.get(scheme.len()..).and_then(|r| r.strip_prefix("://"))
        {
            return Some((scheme, rest));
        }
    }
    None
}

/// An authority's host (lower-cased, no trailing dot, punycode) and port.
fn split_authority(authority: &str) -> Option<(String, &str)> {
    let colon = authority.rfind(':');
    let has_port = match (colon, authority.rfind(']')) {
        (Some(c), Some(b)) => c > b,
        (Some(_), None) => true,
        (None, _) => false,
    };
    let (raw_host, port) = match colon {
        Some(c) if has_port => (authority.get(..c)?, authority.get(c..)?.get(1..)?),
        _ => (authority, ""),
    };
    let lower = raw_host.to_lowercase();
    let host = lower.strip_suffix('.').unwrap_or(&lower);
    if host.is_empty() || host.contains('%') {
        return None;
    }
    if host.chars().all(|c| (' '..='~').contains(&c)) {
        return Some((host.to_owned(), port));
    }
    let parsed = Url::parse(&format!("http://{host}/")).ok()?;
    Some((parsed.host_str()?.to_owned(), port))
}

/// Bytes Go's `shouldEscape` leaves alone in a path.
fn path_plain(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-_.~$&+=:@/;,".contains(&b)
}

/// Characters a path may hold for Go to keep it as written.
fn path_valid(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-_.~$&+=:@/;,!'()*[]%".contains(c)
}

/// The bytes a path's `%XX` escapes stand for; `None` for a bad escape.
fn unescape_path(raw: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(raw.len());
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let hi = hex(bytes.next()?)?;
        let lo = hex(bytes.next()?)?;
        out.push(hi.checked_mul(16)? | lo);
    }
    Some(out)
}

fn hex(b: u8) -> Option<u8> {
    char::from(b)
        .to_digit(16)
        .and_then(|d| u8::try_from(d).ok())
}

/// The path as the server writes it: as given when validly encoded, else
/// decoded and encoded again.
fn normalize_path(raw: &str) -> Option<String> {
    let unescaped = unescape_path(raw)?;
    let path = if raw.chars().all(path_valid) {
        raw.to_owned()
    } else {
        let mut out = String::with_capacity(unescaped.len());
        for b in unescaped {
            if path_plain(b) {
                out.push(char::from(b));
            } else {
                let _ = write!(out, "%{b:02X}");
            }
        }
        out
    };
    Some(if path.is_empty() {
        "/".to_owned()
    } else {
        path
    })
}

/// Whether the card the server stored under `card_url` is the one for
/// `url` as the message text writes it.
pub fn card_matches(card_url: &str, url: &str) -> bool {
    card_url == url || normalize_link_url(url).is_some_and(|n| n == card_url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn youtube_ids_come_from_every_form_of_link() {
        for (url, want) in [
            ("https://youtu.be/abc123", Some("abc123")),
            (
                "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=10",
                Some("dQw4w9WgXcQ"),
            ),
            ("https://m.youtube.com/shorts/xyz/extra", Some("xyz")),
            ("https://youtube.com/live/L1", Some("L1")),
            ("https://www.youtube.com/watch", None),
            ("https://youtu.be/a/b", None),
            ("https://example.com/watch?v=abc", None),
            ("https://youtu.be/", None),
        ] {
            assert_eq!(youtube_id(url).as_deref(), want, "{url}");
        }
    }

    #[test]
    fn a_picture_stands_in_for_a_link_that_is_alone_on_the_last_line() {
        const GIF: &str = "https://static.klipy.com/cat.gif";
        for (before, after, want) in [
            ("", "", Some("")),
            ("  ", " \n", Some("")),
            ("look\n", "", Some("look")),
            ("look **here**\n\n", "", Some("look here")),
            (
                "see https://a.example/ and\n",
                "",
                Some("see https://a.example/ and"),
            ),
            ("- one\n- two\n", "", Some("onetwo")),
            // On a line with other text, or not last.
            ("look ", "", None),
            ("", " wow", None),
            ("", "\nwow", None),
            // Marked up, hidden or quoted.
            ("**", "**", None),
            ("<", ">", None),
            ("||", "||", None),
            ("> ", "", None),
            ("```\n", "\n```", None),
            ("- ", "", None),
        ] {
            let text = format!("{before}{GIF}{after}");
            let got = before_image_link(&crate::parse(&text));
            let shown = got.as_ref().map(|(rich, link)| {
                assert_eq!(&**link, GIF);
                (rich.runs().iter().map(|r| rich.run_text(r))).collect::<String>()
            });
            assert_eq!(shown.as_deref(), want, "{text:?}");
        }
        let twice = format!("{GIF}\n{GIF}");
        assert_eq!(before_image_link(&crate::parse(&twice)), None);
        let page = "https://a.example/page";
        assert_eq!(before_image_link(&crate::parse(page)), None);
    }

    #[test]
    fn image_links_are_named_by_their_path() {
        assert!(is_direct_image_url("https://i.example.net/cat.PNG"));
        assert!(is_direct_image_url("https://x.example/a.gif?size=2"));
        assert!(!is_direct_image_url("https://x.example/a.gif.html"));
        assert!(!is_direct_image_url("https://x.example/?f=a.png"));
    }

    #[test]
    fn only_bare_shown_links_get_an_embed() {
        let rich = crate::parse(
            "see https://a.example/1 and <https://b.example/2> [c](https://c.example/3) \
             ||https://d.example/4|| https://a.example/1 https://e.example/5",
        );
        let links = embed_links(&rich);
        assert_eq!(
            links.iter().map(|l| &**l).collect::<Vec<_>>(),
            ["https://a.example/1", "https://e.example/5"]
        );
    }

    #[test]
    fn a_card_matches_its_link_as_written_or_normalised() {
        assert!(card_matches("https://example.com/", "https://Example.COM"));
        assert!(card_matches(
            "https://example.com/a",
            "https://example.com/a"
        ));
        assert!(!card_matches(
            "https://example.com/a",
            "https://example.com/b"
        ));
    }

    #[test]
    fn a_link_counts_once_and_only_the_first_ones_are_looked_at() {
        let text: String = (0..80)
            .map(|n| format!("https://a.example/{n} https://a.example/0 "))
            .collect();
        let found = embed_links(&crate::parse(&text));
        assert_eq!(found.len(), MAX_LINKS);
        assert_eq!(&*found[1], "https://a.example/1");
    }
}
