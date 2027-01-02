// Ported from J3vb/OwnCord (AGPL-3.0), Client/src/features/discovery/serverList.ts
// and Client/src/lib/net/hostValidation.ts at
// 4d5402b30524e021e681806a4991361b542128a1.

//! Checks one row of the list.

use std::sync::LazyLock;

use owncord_transport::ListedRow;
use regex::Regex;

use super::{ListedServer, Region, Tag};
use crate::platform::server_key_of;

const MAX_HOST: usize = 253;
const MAX_NAME: usize = 100;
const MAX_DESCRIPTION: usize = 300;
const MAX_TAGS: usize = 5;
const MAX_LANGUAGES: usize = 3;

struct Patterns {
    /// An address in brackets, a bare IPv6 one, or a name, as the server's
    /// own client takes them.
    host: Regex,
    bare_ipv6: Regex,
    fingerprint: Regex,
    /// Something to see.
    ink: Regex,
    /// Control characters, line breaks, and characters that draw nothing or
    /// reorder the text. A joiner (U+200D) is part of emoji.
    unseen: Regex,
    /// Accents piled on each other.
    stacked: Regex,
}

#[allow(
    clippy::expect_used,
    reason = "constant patterns, compiled by every test here"
)]
static PATTERNS: LazyLock<Patterns> = LazyLock::new(|| {
    let regex = |pattern: &str| Regex::new(pattern).expect("a constant pattern");
    Patterns {
        host: regex(r"^(?:\[[0-9A-Fa-f:.]+\]|[A-Za-z0-9.-]+)(?::[0-9]+)?$"),
        bare_ipv6: regex(r"^[0-9A-Fa-f.]*:[0-9A-Fa-f.]*:[0-9A-Fa-f:.]*$"),
        fingerprint: regex(r"^[0-9a-f]{2}(?::[0-9a-f]{2}){31}$"),
        ink: regex(r"[\p{L}\p{N}\p{P}\p{S}]"),
        unseen: regex(concat!(
            r"[\p{Cc}\p{Zl}\p{Zp}\x{115f}\x{1160}\x{3164}\x{ffa0}\x{034f}",
            r"\x{180b}-\x{180f}\x{e0100}-\x{e01ef}[\p{Cf}--\x{200d}]]",
        )),
        stacked: regex(r"[[\p{Mn}\p{Me}]--\p{Variation_Selector}]{3}"),
    }
});

fn is_host(host: &str) -> bool {
    host.len() <= MAX_HOST && (PATTERNS.host.is_match(host) || PATTERNS.bare_ipv6.is_match(host))
}

/// Whether `text` is at most `max` characters that show as what they are.
fn is_plain_text(text: &str, max: usize) -> bool {
    text.chars().count() <= max
        && PATTERNS.ink.is_match(text)
        && !PATTERNS.unseen.is_match(text)
        && !PATTERNS.stacked.is_match(text)
}

fn is_language(code: &str) -> bool {
    code.len() == 2 && code.bytes().all(|b| b.is_ascii_lowercase())
}

/// `row` as the app shows it; `None` when a value breaks the list's rules or
/// the server is not up.
pub(super) fn read(row: &ListedRow) -> Option<ListedServer> {
    let needs_approval = match row.registration.as_str() {
        "open" => false,
        "approval" => true,
        _ => return None,
    };
    let region = match row.region.as_str() {
        "" => None,
        code => Some(Region::of(code)?),
    };
    let cert_sha256 = match row.cert_sha256.as_str() {
        "" => None,
        cert => Some((PATTERNS.fingerprint.is_match(cert)).then(|| cert.to_owned())?),
    };
    let good = row.status == "online"
        && is_host(&row.host)
        && is_plain_text(&row.name, MAX_NAME)
        && is_plain_text(&row.description, MAX_DESCRIPTION)
        && row.tags.len() <= MAX_TAGS
        && row.languages.len() <= MAX_LANGUAGES
        && row.languages.iter().all(|code| is_language(code));
    if !good {
        return None;
    }
    let host = row.host.to_ascii_lowercase();
    Some(ListedServer {
        key: server_key_of(&host)?,
        host,
        name: row.name.clone(),
        description: row.description.clone(),
        // A tag this version does not know yet is only not shown.
        tags: row.tags.iter().filter_map(|tag| Tag::of(tag)).collect(),
        languages: row.languages.clone(),
        region,
        needs_approval,
        cert_sha256,
        protocol_epoch: row.protocol_epoch,
    })
}
