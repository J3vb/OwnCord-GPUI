//! The link policy (REN-3, OPN-1): which link targets are links at all, and
//! what opening one involves.
//!
//! Only `http` and `https` URLs are links; the parser keeps anything else as
//! its source text, as the current client shows it. Opening goes through
//! [`check_link`]: the URL re-serialised by `url`, the host as it should be
//! shown (Unicode only when each label passes UTS #39 "highly restrictive"
//! and is not a look-alike of an ASCII label, else punycode), and whether the
//! user is asked first (a masked link, one to a look-alike host, or one
//! whose address is not what is drawn for it ([`drawn_as_another`]), unless
//! the host is trusted; and any link carrying a user name, whose text shows
//! another host first). [`names_other_site`] tells when a masked link's text
//! reads as an address of its own.

use crate::LinkForm;
use crate::sanitize::is_direction_control;
use unicode_normalization::UnicodeNormalization as _;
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
    /// The address has letters that read as another one, or that do not show.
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
    /// Ask before opening: the shown text is not the target or reads as
    /// another, and the host is not trusted; or the URL carries user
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
    let look_alike = shown.is_none();
    let display_host = shown.unwrap_or_else(|| ascii.clone());
    let doubt = if !url.username().is_empty() || url.password().is_some() {
        Some(LinkDoubt::UserName)
    } else if look_alike {
        Some(LinkDoubt::LookAlike)
    } else if form == LinkForm::Masked {
        // Its text is not the address.
        None
    } else {
        drawn_as_another(target, &url, &display_host)
    };
    let host = ascii.strip_suffix('.').unwrap_or(&ascii).to_owned();
    let asks = form == LinkForm::Masked || doubt.is_some();
    let confirm = doubt == Some(LinkDoubt::UserName) || (asks && !trusted(&host));
    Some(LinkCheck {
        url,
        host,
        display_host,
        confirm,
        doubt,
    })
}

/// Why `target`, drawn as it is written, can read as another address than
/// `url`, the one it opens; `display_host` is that one's host.
fn drawn_as_another(target: &str, url: &Url, display_host: &str) -> Option<LinkDoubt> {
    // Not drawn (`crate::parse`), but a part of the address.
    if target.contains(is_direction_control) {
        return Some(LinkDoubt::LookAlike);
    }
    let (_, rest) = target.split_once("://")?;
    // The host as written: characters that do not show, `%62` for `b`, a
    // number for an IP address or a `\` all open another one than they read.
    // An IPv6 address reads as nothing else.
    let written = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let written = match written.rsplit_once(':') {
        Some((host, port)) if port.bytes().all(|b| b.is_ascii_digit()) => host,
        _ => written,
    };
    let host = url.host_str().unwrap_or_default();
    let same = matches!(url.host(), Some(Host::Ipv6(_)))
        || written.eq_ignore_ascii_case(host)
        || written.to_lowercase().nfc().eq(display_host.chars());
    if !same {
        return Some(LinkDoubt::LookAlike);
    }
    // In a right-to-left line, what follows a letter of such a script stands
    // before it, so an address anywhere in it can be read first.
    target
        .split(is_right_to_left)
        .skip(1)
        .any(|part| {
            part.contains("://") || part.split('/').any(|piece| names_other_site(piece, host))
        })
        .then_some(LinkDoubt::OtherSite)
}

/// Whether `c` belongs to a script written from right to left, or is one of
/// the two marks that stand for such a letter (RLM, ALM).
fn is_right_to_left(c: char) -> bool {
    matches!(
        c,
        '\u{590}'..='\u{8FF}'
            | '\u{200F}'
            | '\u{FB1D}'..='\u{FDFF}'
            | '\u{FE70}'..='\u{FEFC}'
            | '\u{10800}'..='\u{10FFF}'
            | '\u{1E800}'..='\u{1EFFF}'
    )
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

    /// An address asks when it does not read as the one it opens.
    #[test]
    fn a_link_drawn_as_another_address_asks() {
        let doubt = |link: &str, form| {
            let check = check_link(link, form, |_| false).expect(link);
            assert!(check.confirm == (form == LinkForm::Masked || check.doubt.is_some()));
            let trusted = check_link(link, form, |h| h == check.host).expect(link);
            assert!(!trusted.confirm, "{link}");
            check.doubt
        };
        let look_alike = [
            // A mark that turns the text after it around.
            "https://a.example/\u{202e}moc.knab",
            "https://a.example/x\u{2067}y",
            // Characters of the host that do not show.
            "https://bank\u{200b}.a.example/",
            "https://bank\u{ad}.a.example/",
            // A host written in another way.
            "https://b%61nk.example/",
            "http://2130706433/",
            "http://0x7f.1:80/",
            "https://a.example\\@bank.com/",
        ];
        for link in look_alike {
            for form in [LinkForm::Bare, LinkForm::Angle] {
                assert_eq!(doubt(link, form), Some(LinkDoubt::LookAlike), "{link}");
            }
            assert_eq!(doubt(link, LinkForm::Masked), None, "{link}");
        }
        for link in [
            "https://a.example/\u{5d0}/bank.com",
            "https://a.example/\u{200f}/https://bank.com/x",
            "https://a.example/?q=\u{627}//www.bank.example",
            "https://a.example/\u{5d0}x/bank.com/y",
            "https://a.example/\u{5d0}xhttps://bank.example",
            "https://a.example/\u{5d0}1.https://bank",
        ] {
            let other = Some(LinkDoubt::OtherSite);
            assert_eq!(doubt(link, LinkForm::Bare), other, "{link}");
        }
        for link in [
            "https://A.Example:8443/x?y#z",
            "https://a.example.",
            "https://a.example?x",
            "https://B\u{dc}CHER.example/",
            "https://bu\u{308}cher.example/",
            "https://\u{440}\u{444}.example/",
            "http://127.0.0.1:80/",
            "http://[2001:DB8::0001]:80/",
            "https://a.example/@b.example/http://c.example",
            "https://a.example/a\u{200d}b",
            "https://he.a.example/wiki/\u{5d9}\u{5e9}\u{5e8}\u{5d0}\u{5dc}#cite_note-1",
            "https://a.example/\u{5d9}\u{5e9}.tar.gz?from=he.a.example",
            "https://\u{5d9}\u{5e9}.example/x",
        ] {
            assert_eq!(doubt(link, LinkForm::Bare), None, "{link}");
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
