//! The link policy (REN-3, OPN-1): which link targets are links at all, and
//! what opening one involves.
//!
//! Only `http` and `https` URLs are links; the parser keeps anything else as
//! its source text, as the current client shows it. Opening goes through
//! [`check_link`]: the URL re-serialised by `url`, the host as it should be
//! shown (Unicode only when each label passes UTS #39 "highly restrictive"
//! and is not a look-alike of an ASCII label, else punycode), and whether the
//! user is asked first (a masked link to a host that is not trusted, or any
//! link carrying a user name, whose text shows another host first).

use crate::LinkForm;
use unicode_security::{RestrictionLevel, RestrictionLevelDetection as _, skeleton};
use url::{Host, Url};

/// Whether `target` is a link the policy allows: an absolute `http` or
/// `https` URL that parses (the current client's `isSafeUrl` for these).
pub fn is_openable(target: &str) -> bool {
    Url::parse(target).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
}

/// What opening a link involves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkCheck {
    /// The URL to hand to the opener, re-serialised.
    pub url: Url,
    /// The host to show the user before opening.
    pub display_host: String,
    /// Ask before opening: the shown text is not the target and the host is
    /// not trusted, or the URL carries user information
    /// (`https://a.example@b.example/`).
    pub confirm: bool,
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
    let display_host = match host {
        Host::Domain(d) => display_domain(d),
        _ => ascii.clone(),
    };
    let userinfo = !url.username().is_empty() || url.password().is_some();
    let confirm = userinfo || (form == LinkForm::Masked && !trusted(&ascii));
    Some(LinkCheck {
        url,
        display_host,
        confirm,
    })
}

/// A domain as shown: its Unicode form when every label is at most "highly
/// restrictive" (UTS #39: one script, or Latin with Han and Japanese kana,
/// Korean or Bopomofo) and none is a whole-script look-alike of ASCII
/// (`раураӏ` in Cyrillic); else the ASCII (punycode) form.
pub fn display_domain(ascii: &str) -> String {
    let (unicode, result) = idna::domain_to_unicode(ascii);
    if result.is_err() || unicode == ascii {
        return ascii.to_owned();
    }
    let readable = unicode.split('.').all(|label| {
        label.is_ascii()
            || (label.check_restriction_level(RestrictionLevel::HighlyRestrictive)
                && !skeleton(label).all(|c| c.is_ascii()))
    });
    if readable { unicode } else { ascii.to_owned() }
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
