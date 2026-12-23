//! The link policy (REN-3, OPN-1): which link targets are links at all, and
//! what opening one involves.
//!
//! Only `http` and `https` URLs are links; the parser keeps anything else as
//! its source text, as the current client shows it. Opening goes through
//! [`check_link`]: the URL re-serialised by `url`, the host as it should be
//! shown (Unicode only when each label passes UTS #39 "highly restrictive"
//! and is not a look-alike of an ASCII label, else punycode), and whether the
//! user is asked first (a masked link, or one to a look-alike host, unless
//! the host is trusted; and any link carrying a user name, whose text shows
//! another host first). [`names_other_site`] tells when a masked link's text
//! reads as an address of its own.

use crate::LinkForm;
use unicode_security::{RestrictionLevel, RestrictionLevelDetection as _, skeleton};
use url::{Host, Url};

/// Whether `target` is a link the policy allows: an absolute `http` or
/// `https` URL that parses (the current client's `isSafeUrl` for these).
pub fn is_openable(target: &str) -> bool {
    Url::parse(target).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
}

/// Why an address deserves a second look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkDoubt {
    /// The link's text names another site.
    OtherSite,
    /// The host has letters that read as another address.
    LookAlike,
    /// A user name stands where the host is expected
    /// (`https://a.example@b.example/`).
    UserName,
}

/// What opening a link involves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkCheck {
    /// The URL to hand to the opener, re-serialised.
    pub url: Url,
    /// The host as a trusted site is saved: ASCII, lower case, without the
    /// dot that may end it.
    pub host: String,
    /// The host to show the user before opening.
    pub display_host: String,
    /// Ask before opening: the shown text is not the target or the host is a
    /// look-alike, and the host is not trusted; or the URL carries user
    /// information.
    pub confirm: bool,
    /// What the address itself has against it.
    pub doubt: Option<LinkDoubt>,
}

/// Checks a link target before it is opened; `None` when the policy refuses
/// it. `trusted` answers for a host (ASCII, lower case) the user trusts.
pub fn check_link(
    target: &str,
    form: LinkForm,
    trusted: impl Fn(&str) -> bool,
) -> Option<LinkCheck> {
    let url = Url::parse(target).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host()?;
    let ascii = match &host {
        Host::Domain(d) => (*d).to_owned(),
        Host::Ipv4(a) => a.to_string(),
        Host::Ipv6(a) => format!("[{a}]"),
    };
    let shown = match host {
        Host::Domain(d) => readable_domain(d),
        _ => Some(ascii.clone()),
    };
    let doubt = if !url.username().is_empty() || url.password().is_some() {
        Some(LinkDoubt::UserName)
    } else {
        shown.is_none().then_some(LinkDoubt::LookAlike)
    };
    let display_host = shown.unwrap_or_else(|| ascii.clone());
    let host = ascii.strip_suffix('.').unwrap_or(&ascii).to_owned();
    let asks = form == LinkForm::Masked || doubt == Some(LinkDoubt::LookAlike);
    let confirm = doubt == Some(LinkDoubt::UserName) || (asks && !trusted(&host));
    Some(LinkCheck {
        url,
        host,
        display_host,
        confirm,
        doubt,
    })
}

/// Endings of two letters that a file has more often than a site.
const FILE_ENDINGS: [&str; 14] = [
    "cc", "cs", "db", "gz", "hs", "js", "kt", "md", "pl", "ps", "py", "rs", "sh", "ts",
];
/// The other endings that make a word an address.
const SITE_ENDINGS: [&str; 20] = [
    "app", "biz", "blog", "cloud", "club", "com", "dev", "edu", "gov", "info", "int", "link",
    "mil", "net", "online", "org", "shop", "site", "store", "xyz",
];

/// The host a word of a link's text names, when it reads as an address:
/// `https://a.example/x`, `www.a.example` or `a.com`, not `README.md`.
fn named_host(word: &str) -> Option<String> {
    let word = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '/');
    let schemed = word.contains("://");
    let url = if schemed {
        Url::parse(word).ok()?
    } else {
        Url::parse(&format!("https://{word}")).ok()?
    };
    let Host::Domain(host) = url.host()? else {
        return schemed.then(|| url.host_str().unwrap_or_default().to_owned());
    };
    let (_, ending) = host.rsplit_once('.')?;
    let known =
        SITE_ENDINGS.contains(&ending) || (ending.len() == 2 && !FILE_ENDINGS.contains(&ending));
    (schemed || host.starts_with("www.") || known).then(|| host.to_owned())
}

/// Whether the text of a link to `host` names another site: neither that
/// host, nor one above or below it.
pub fn names_other_site(text: &str, host: &str) -> bool {
    fn plain(h: &str) -> &str {
        let h = h.strip_suffix('.').unwrap_or(h);
        h.strip_prefix("www.").unwrap_or(h)
    }
    let within = |a: &str, b: &str| {
        a.strip_suffix(b)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    };
    let host = plain(host);
    text.split_whitespace()
        .filter_map(named_host)
        .any(|named| !within(host, plain(&named)) && !within(plain(&named), host))
}

/// A domain as shown: its Unicode form when every label is at most "highly
/// restrictive" (UTS #39: one script, or Latin with Han and Japanese kana,
/// Korean or Bopomofo) and none is a whole-script look-alike of ASCII
/// (`раураӏ` in Cyrillic); else the ASCII (punycode) form.
pub fn display_domain(ascii: &str) -> String {
    readable_domain(ascii).unwrap_or_else(|| ascii.to_owned())
}

/// [`display_domain`], or `None` where that is the punycode form.
fn readable_domain(ascii: &str) -> Option<String> {
    let (unicode, result) = idna::domain_to_unicode(ascii);
    if unicode == ascii && result.is_ok() {
        return Some(unicode);
    }
    if result.is_err() {
        // Without punycode it reads as it is.
        return (!ascii.contains("xn--")).then(|| ascii.to_owned());
    }
    let readable = unicode.split('.').all(|label| {
        label.is_ascii()
            || (label.check_restriction_level(RestrictionLevel::HighlyRestrictive)
                && !skeleton(label).all(|c| c.is_ascii()))
    });
    readable.then_some(unicode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_http_and_https_open() {
        assert!(is_openable("https://example.com/a"));
        assert!(is_openable("HTTP://Example.com"));
        assert!(!is_openable("javascript:alert(1)"));
        assert!(!is_openable("ftp://example.com"));
        assert!(!is_openable("https://[::1"));
        assert!(!is_openable("/relative"));
    }

    #[test]
    fn masked_links_ask_unless_trusted() {
        let trusted = |h: &str| h == "example.com";
        let masked = check_link("https://example.com/x", LinkForm::Masked, trusted).expect("ok");
        assert!(!masked.confirm);
        let other = check_link("https://other.example/x", LinkForm::Masked, trusted).expect("ok");
        assert!(other.confirm);
        let bare = check_link("https://other.example/x", LinkForm::Bare, trusted).expect("ok");
        assert!(!bare.confirm);
        assert!(check_link("mailto:a@b.example", LinkForm::Bare, trusted).is_none());
        let userinfo =
            check_link("https://example.com@evil.example/", LinkForm::Bare, trusted).expect("ok");
        assert!(userinfo.confirm);
        assert_eq!(userinfo.display_host, "evil.example");
        assert_eq!(userinfo.doubt, Some(LinkDoubt::UserName));
        let own = check_link("https://me@example.com/", LinkForm::Bare, trusted).expect("ok");
        assert!(own.confirm, "a trusted host too");
        let dotted = check_link("https://Example.com./x", LinkForm::Masked, trusted).expect("ok");
        assert!(!dotted.confirm && dotted.host == "example.com");
    }

    /// A bare link to a look-alike host asks as well, until it is trusted.
    #[test]
    fn a_look_alike_host_asks() {
        let link = "https://p\u{430}ypal.example/";
        let check = check_link(link, LinkForm::Bare, |_| false).expect("ok");
        assert!(check.confirm);
        assert_eq!(check.doubt, Some(LinkDoubt::LookAlike));
        assert!(
            !check_link(link, LinkForm::Bare, |h| h == check.host)
                .expect("ok")
                .confirm
        );
        for fine in [
            "https://b\u{fc}cher.example/",
            "http://127.0.0.1/",
            "https://a_b.example/",
        ] {
            let check = check_link(fine, LinkForm::Bare, |_| false).expect("ok");
            assert!(!check.confirm && check.doubt.is_none(), "{fine}");
        }
    }

    #[test]
    fn a_text_can_name_another_site() {
        for text in [
            "google.com",
            "https://google.com/login",
            "see www.google.example now",
            "(bank.be)",
            "http://10.0.0.1/",
        ] {
            assert!(names_other_site(text, "evil.example"), "{text}");
        }
        for text in [
            "the docs",
            "README.md",
            "Node.js 22.1",
            "e.g. this",
            "evil.example",
            "https://www.evil.example/a",
            "docs.evil.example",
            "3.5",
            "",
        ] {
            assert!(!names_other_site(text, "evil.example"), "{text}");
        }
        assert!(!names_other_site("google.com", "accounts.google.com"));
        assert!(names_other_site("google.com", "notgoogle.com"));
    }

    #[test]
    fn mixed_script_hosts_show_as_punycode() {
        // Cyrillic "а" inside a Latin label.
        let mixed =
            check_link("https://p\u{430}ypal.example/", LinkForm::Bare, |_| false).expect("ok");
        assert!(mixed.display_host.starts_with("xn--"));
        let german = check_link("https://bücher.example/", LinkForm::Bare, |_| false).expect("ok");
        assert_eq!(german.display_host, "bücher.example");
        let cyrillic = check_link(
            "https://\u{440}\u{430}\u{443}\u{440}\u{430}\u{4cf}.example/",
            LinkForm::Bare,
            |_| false,
        )
        .expect("ok");
        assert!(
            cyrillic.display_host.starts_with("xn--"),
            "{}",
            cyrillic.display_host
        );
        let japanese = check_link(
            "https://\u{65e5}\u{672c}\u{3054}-test.example/",
            LinkForm::Bare,
            |_| false,
        )
        .expect("ok");
        assert!(
            !japanese.display_host.starts_with("xn--"),
            "{}",
            japanese.display_host
        );
        let ip = check_link("http://127.0.0.1:8080/", LinkForm::Bare, |_| false).expect("ok");
        assert_eq!(ip.display_host, "127.0.0.1");
    }
}
