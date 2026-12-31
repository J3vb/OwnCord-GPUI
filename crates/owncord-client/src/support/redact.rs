//! Takes what looks like a secret or an address out of a text before it goes
//! into a report.
//!
//! After J3vb/OwnCord (AGPL-3.0) `Client/src/lib/diagnostics/redact.ts`. The
//! rules know shapes, not values: words that somebody typed have none, and
//! the log's own rules (LOG-1) keep those out.

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, Ipv6Addr};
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

/// Whether `ip` is one, and not this computer's own.
fn is_ipv4(ip: &str) -> bool {
    ip.parse::<Ipv4Addr>().is_ok() && !ip.starts_with("127.") && ip != "0.0.0.0"
}

fn is_ipv6(ip: &str) -> bool {
    ip.len() > 2 && ip.parse::<Ipv6Addr>().is_ok_and(|ip| !ip.is_loopback())
}

/// `host` of an address with its number taken out, when it starts with one.
fn numbered_host(host: &str) -> Option<String> {
    if let Some((ip, rest)) = host.strip_prefix('[').and_then(|h| h.split_once(']')) {
        let ip = ip.split('%').next().unwrap_or_default();
        return is_ipv6(ip).then(|| format!("[ip]{rest}"));
    }
    let end = host.find(|c: char| !c.is_ascii_digit() && c != '.');
    let ip = host[..end.unwrap_or(host.len())].trim_end_matches('.');
    is_ipv4(ip).then(|| format!("[ip]{}", &host[ip.len()..]))
}

/// The scheme and the host of an address stay, without a port's neighbours:
/// the user, the path and the query go, and a host that is a number.
fn url(c: &Captures<'_>) -> Option<String> {
    let host = part(c, 2).rsplit('@').next().unwrap_or_default();
    let host = numbered_host(host).unwrap_or_else(|| host.to_owned());
    // The end of the sentence is not the address's.
    let rest = part(c, 3);
    let path = rest.trim_end_matches(['.', ',', ';', ')', ']']);
    let tail = rest.strip_prefix(path).unwrap_or_default();
    let out = format!("{}://{host}{tail}", part(c, 1));
    (out != part(c, 0)).then_some(out)
}

fn ipv4(c: &Captures<'_>) -> Option<String> {
    // A longer row of numbers, such as a version, is none.
    is_ipv4(part(c, 2)).then(|| format!("{}[ip]", part(c, 1)))
}

fn ipv6(c: &Captures<'_>) -> Option<String> {
    let all = part(c, 2);
    // A colon after the address is the sentence's.
    let short = all.strip_suffix(':').filter(|ip| !ip.ends_with(':'));
    let ip = short.unwrap_or(all);
    // A time of day has the shape without being one.
    is_ipv6(ip).then(|| format!("{}[ip]{}", part(c, 1), &all[ip.len()..]))
}

fn pair(c: &Captures<'_>) -> Option<String> {
    let (value, quote) = [(3, r#"\""#), (4, "\""), (5, "'"), (6, "")]
        .into_iter()
        .find_map(|(i, quote)| Some((c.get(i)?.as_str(), quote)))?;
    let plain = ["", "true", "false", "null", "none", MASK, "[jwt]", "[hex]"];
    if plain.contains(&value.to_lowercase().as_str()) {
        return None;
    }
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
            // Also as Rust's Debug writes it, `Some("...")`, and in JSON
            // that is itself a string, with `\"` around it. A value cut off
            // runs to the end of its line.
            &format!(
                r#"(?i)([a-z0-9_.-]*(?:{NAMES}))(\\?["']?\s*[:=]\s*(?:(?:some|secret\w*)\()*)(?:\\"((?:[^"\\\r\n]|\\\\(?:\\\\|\\"|[^"\\\r\n])|\\[^"\\\r\n])*)(?:\\")?|b?"((?:[^"\\\r\n]|\\.)*)"?|'([^'\r\n]*)'|([^\s"'&,;{{}}\[\]<>]+))"#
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
        rule(
            "ipv4",
            r"(^|[^\w./-])(\d+(?:\.\d+)+)\b{end-half}",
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
            (
                r#"body="{\"token\":\"ab \\\"c\",\"n\":1}""#,
                r#"body="{\"token\":\"[redacted]\",\"n\":1}""#,
            ),
            (
                r#"body="{\"token\":\"ab\u{200b}cd\",\"n\":1}""#,
                r#"body="{\"token\":\"[redacted]\",\"n\":1}""#,
            ),
            (
                r#"body="{\"token\":\"abcdef"#,
                r#"body="{\"token\":\"[redacted]\""#,
            ),
            (
                "{\"token\":\"abcdef\nnext line",
                "{\"token\":\"[redacted]\"\nnext line",
            ),
            ("code ABCDE-FGH23 used", "code [redacted] used"),
            (hex.as_str(), "[hex]"),
            ("from a.b@c.example", "from [email]"),
            ("open /home/someone/x.log", "open ~/x.log"),
            (r"open C:\Users\Some One\x.log", r"open ~\x.log"),
            ("dial 192.168.1.20:8443.", "dial [ip]:8443."),
            ("dial 10.0.0.1.", "dial [ip]."),
            ("dial fe80::1c2:3 now", "dial [ip] now"),
            (
                "GET https://203.0.113.7:8443/x?t=1",
                "GET https://[ip]:8443",
            ),
            ("wss://me@203.0.113.7, gone", "wss://[ip], gone"),
            ("http://203.0.113.7.nip.example/", "http://[ip].nip.example"),
            ("http://[2001:db8::1]:80/x", "http://[ip]:80"),
            ("203.0.113.7,198.51.100.2 192.0.2.1", "[ip],[ip] [ip]"),
            ("connect 2001:db8::1: refused", "connect [ip]: refused"),
            ("to 2001:db8::,2001:db8::2", "to [ip],[ip]"),
            (
                r#"password: Some("hunter2"), a: 1"#,
                r#"password: Some("[redacted]"), a: 1"#,
            ),
            ("token: Some(hunter2) x", "token: Some([redacted] x"),
            (
                r#"token: Some(SecretString(b"hunter2"))"#,
                r#"token: Some(SecretString("[redacted]"))"#,
            ),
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
            "http://127.0.0.1:8080 and http://[::1]:80",
            "password: None, token: Some(true",
            "at 12:31:25: 1.2.3 and 1.2.3.4x",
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
