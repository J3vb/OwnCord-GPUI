//! Takes what looks like a secret or an address out of a text before it goes
//! into a report.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/lib/diagnostics/redact.ts`. The
//! rules know shapes, not values: words that somebody typed have none, and
//! the log's own rules (LOG-1) keep those out.

use std::collections::BTreeMap;
use std::net::Ipv6Addr;
use std::sync::LazyLock;

use regex::{Captures, Regex};

/// How often each rule took something out.
pub type Counts = BTreeMap<&'static str, usize>;

const MASK: &str = "[redacted]";

/// The value of a match and what it is replaced with; `None` keeps it.
type Replace = fn(&Captures<'_>) -> Option<String>;

struct Rule {
    name: &'static str,
    find: Regex,
    replace: Replace,
}

const NAMES: &str = "token|password|passwd|passphrase|pwd|password_hash|secret|api_?key|api-key|\
private_?key|access_?key|secret_?key|signing_?key|session_?id|cookie|invite|invite_?code|\
credentials?|otp|totp|ticket|bearer";

fn part<'a>(c: &Captures<'a>, i: usize) -> &'a str {
    c.get(i).map_or("", |m| m.as_str())
}

/// The scheme and the host of an address stay, without a port's neighbours:
/// the user, the path and the query go.
fn url(c: &Captures<'_>) -> Option<String> {
    let host = part(c, 2).rsplit('@').next().unwrap_or_default();
    // The end of the sentence is not the address's.
    let rest = part(c, 3);
    let path = rest.trim_end_matches(['.', ',', ';', ')', ']']);
    let tail = rest.strip_prefix(path).unwrap_or_default();
    let out = format!("{}://{host}{tail}", part(c, 1));
    (out != part(c, 0)).then_some(out)
}

fn ipv4(c: &Captures<'_>) -> Option<String> {
    let ip = part(c, 2);
    let real = ip.parse::<std::net::Ipv4Addr>().is_ok();
    let local = ip.starts_with("127.") || ip == "0.0.0.0";
    (real && !local).then(|| format!("{}[ip]{}", part(c, 1), part(c, 3)))
}

fn ipv6(c: &Captures<'_>) -> Option<String> {
    let ip = part(c, 2);
    // A time of day has the shape without being one.
    let real = ip.parse::<Ipv6Addr>().is_ok_and(|ip| !ip.is_loopback());
    (real && ip.len() > 2).then(|| format!("{}[ip]", part(c, 1)))
}

fn pair(c: &Captures<'_>) -> Option<String> {
    let quoted = c.get(3).or_else(|| c.get(4));
    let value = quoted.or_else(|| c.get(5))?.as_str();
    let plain = ["", "true", "false", "null", "none", MASK, "[jwt]", "[hex]"];
    if plain.contains(&value.to_lowercase().as_str()) {
        return None;
    }
    let quote = match (c.get(3), c.get(4)) {
        (Some(_), _) => "\"",
        (_, Some(_)) => "'",
        _ => "",
    };
    Some(format!("{}{}{quote}{MASK}{quote}", part(c, 1), part(c, 2)))
}

/// In the order they run: the first ones see whole addresses and headers.
static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let rule = |name, find: &str, replace: Replace| {
        Regex::new(find).ok().map(|find| Rule {
            name,
            find,
            replace,
        })
    };
    [
        rule(
            "url",
            r#"(?i)\b([a-z][a-z0-9+.-]{1,15})://([^\s"'<>\\/?#]*)((?:[/?#][^\s"'<>\\]*)?)"#,
            url,
        ),
        rule(
            "auth_header",
            r#"(?i)\b((?:proxy-)?authorization|(?:set-)?cookie|x-api-key)(["']?\s*:\s*["']?)([^\r\n"']+)"#,
            |c| Some(format!("{}{}{MASK}", part(c, 1), part(c, 2))),
        ),
        rule(
            "bearer",
            r"(?i)\b(bearer\s+)([a-z0-9._~+/=-]{8,})",
            // "Bearer authentication" is prose.
            |c| {
                let token = part(c, 2).contains(|ch: char| !ch.is_ascii_alphabetic());
                token.then(|| format!("{}{MASK}", part(c, 1)))
            },
        ),
        rule(
            "jwt",
            r"\beyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]*",
            |_| Some("[jwt]".into()),
        ),
        rule(
            "secret_pair",
            &format!(
                r#"(?i)([a-z0-9_.-]*(?:{NAMES}))(["']?\s*[:=]\s*)(?:"((?:[^"\\\r\n]|\\.)*)"|'([^'\r\n]*)'|([^\s"'&,;{{}}\[\]<>]+))"#
            ),
            pair,
        ),
        rule(
            "recovery_secret",
            r"\b(?:[A-Z2-7]{4}(?:-[A-Z2-7]{4}){5,7}|[A-HJKMNP-Z2-9]{5}-[A-HJKMNP-Z2-9]{5})\b",
            |_| Some(MASK.into()),
        ),
        // A commit (40) stays readable.
        rule("long_hex", r"\b[0-9a-fA-F]{48,}\b", |_| Some("[hex]".into())),
        rule(
            "email",
            r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,24}\b",
            |_| Some("[email]".into()),
        ),
        // A Windows name may hold a space: it then runs to the next slash.
        rule(
            "home_path",
            r#"(?i)(?:/var)?/home/[^/\s"'\\:]+|/Users/[^/\s"'\\:]+|\b[a-z]:(?:\\{1,2}|/)Users(?:\\{1,2}|/)(?:[^\\/"':\r\n]+[\\/]|[^\\/\s"':]+)"#,
            |c| {
                let all = part(c, 0);
                let end = if all.ends_with('\\') { "\\" } else if all.ends_with('/') { "/" } else { "" };
                Some(format!("~{end}"))
            },
        ),
        // Not in a longer row of numbers, such as a version.
        rule(
            "ipv4",
            r"(^|[^\w./-])((?:\d{1,3}\.){3}\d{1,3})($|[^\w.]|\.(?:\D|$))",
            ipv4,
        ),
        rule(
            "ipv6",
            r"(^|[^\w:.])((?:[0-9A-Fa-f]{0,4}:){2,7}[0-9A-Fa-f]{0,4})",
            ipv6,
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
});

/// How many rules there are; each has to compile.
#[cfg(test)]
const RULE_COUNT: usize = 11;

/// `text` without what the rules know, and `home` (this user's folder)
/// written as `~`.
#[must_use]
pub fn redact(text: &str, home: Option<&str>) -> (String, Counts) {
    let mut counts = Counts::new();
    let mut text = text.to_owned();
    if let Some(home) = home.filter(|h| h.len() > 3) {
        // As it is, and as a quoted log value or JSON writes it.
        for home in [home.to_owned(), home.replace('\\', r"\\")] {
            let found = text.matches(&home).count();
            if found > 0 {
                text = text.replace(&home, "~");
                *counts.entry("home_path").or_default() += found;
            }
        }
    }
    for rule in RULES.iter() {
        let mut found = 0;
        let new = rule.find.replace_all(&text, |c: &Captures<'_>| {
            (rule.replace)(c).map_or_else(
                || part(c, 0).to_owned(),
                |new| {
                    found += 1;
                    new
                },
            )
        });
        if found > 0 {
            text = new.into_owned();
            *counts.entry(rule.name).or_default() += found;
        }
    }
    (text, counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shape_goes_and_what_only_looks_like_one_stays() {
        assert_eq!(RULES.len(), RULE_COUNT);
        let hex = "a1".repeat(32);
        let taken = [
            (
                "GET https://me:pw@chat.example/api/x?token=1.",
                "GET https://chat.example.",
            ),
            ("Authorization: Bearer abc", "Authorization: [redacted]"),
            ("sent bearer abc12345x", "sent bearer [redacted]"),
            ("got eyJhbGciOi.eyJzdWIiOi.sig-x", "got [jwt]"),
            ("resume token=abc-1 ok", "resume token=[redacted] ok"),
            (
                r#"{"access_token":"a \" b","n":1}"#,
                r#"{"access_token":"[redacted]","n":1}"#,
            ),
            ("code ABCDE-FGH23 used", "code [redacted] used"),
            (hex.as_str(), "[hex]"),
            ("from a.b@c.example", "from [email]"),
            ("open /home/someone/x.log", "open ~/x.log"),
            (r"open C:\Users\Some One\x.log", r"open ~\x.log"),
            ("dial 192.168.1.20:8443.", "dial [ip]:8443."),
            ("dial 10.0.0.1.", "dial [ip]."),
            ("dial fe80::1c2:3 now", "dial [ip] now"),
        ];
        for (text, out) in taken {
            let (now, counts) = redact(text, None);
            assert_eq!(now, out, "{text}");
            assert!(!counts.is_empty(), "{text}");
        }
        let kept = [
            "2026-12-23T12:31:25Z the window answers again ms=8200",
            "version 1.2.3.4.5 at 127.0.0.1:9 and ::1",
            "at crates/owncord-core/src/x.rs:12:5",
            "commit 1a3e5ab3f2c4b5a697881122334455667788aabb",
            "token=true, bearer authentication",
            "https://chat.example",
        ];
        for text in kept {
            assert_eq!(redact(text, None), (text.to_owned(), Counts::new()));
        }
    }

    #[test]
    fn the_users_own_folder_goes_wherever_it_is() {
        let (now, counts) = redact(r"D:\Me\x and D:\\Me\\y", Some(r"D:\Me"));
        assert_eq!(now, r"~\x and ~\\y");
        assert_eq!(counts.get("home_path"), Some(&2));
    }
}
