//! The `owncord-next://` deep-link grammar (DL-1; design note
//! `docs/architecture-notes/platform.md` section 3).
//!
//! The routes are the current client's, under this client's own scheme
//! (D-26):
//!
//! ```text
//! owncord-next://invite/<code>[?host=<host>[&fp=<sha256>]]
//! owncord-next://<code>[?host=<host>]                     bare code = invite
//! owncord-next://message/<channel>/<message>[?host=<host>]
//! owncord-next://channel/<channel>[?host=<host>]
//! ```
//!
//! Parsing is strict and linear: the whole link is capped, ids are positive
//! decimal `i64`, a code is plain ASCII, and the host is only checked for
//! shape here (the client checks it again as a server address).

use std::fmt::{self, Write as _};

use owncord_proto::{ChannelId, MessageId};

/// The scheme this client registers. Never the current client's `owncord`.
pub const SCHEME: &str = "owncord-next";

/// The scheme of links people share (the current client's).
pub const SHARED_SCHEME: &str = "owncord";

/// Longest link accepted, in bytes.
pub const MAX_LINK_BYTES: usize = 2048;

/// Longest invite code accepted, in bytes.
pub const MAX_CODE_BYTES: usize = 64;

/// Longest host accepted, in bytes after percent-decoding.
pub const MAX_HOST_BYTES: usize = 300;

const MESSAGE_ROUTE: &str = "message";
const CHANNEL_ROUTE: &str = "channel";
const INVITE_ROUTE: &str = "invite";

/// An invite code: 1 to [`MAX_CODE_BYTES`] of `[A-Za-z0-9_-]`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct InviteCode(String);

impl InviteCode {
    /// Checks and wraps a code.
    pub fn new(code: &str) -> Option<Self> {
        let ok = !code.is_empty()
            && code.len() <= MAX_CODE_BYTES
            && code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        ok.then(|| Self(code.to_owned()))
    }

    /// The code.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for InviteCode {
    // An invite code is a credential for registration: never logged.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("InviteCode(..)")
    }
}

/// The server a link names, by shape only: 1 to [`MAX_HOST_BYTES`] of
/// printable ASCII without spaces. The client parses it as a server address
/// before it matches anything.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LinkHost(String);

impl LinkHost {
    /// Checks and wraps a host.
    pub fn new(host: &str) -> Option<Self> {
        let ok = !host.is_empty()
            && host.len() <= MAX_HOST_BYTES
            && host.bytes().all(|b| b.is_ascii_graphic());
        ok.then(|| Self(host.to_owned()))
    }

    /// The host as written in the link.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The certificate an invite link names for its server: a SHA-256
/// fingerprint, read as 64 hex digits or as pairs with colons.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LinkCert(String);

impl LinkCert {
    /// Checks and wraps a fingerprint.
    pub fn new(fingerprint: &str) -> Option<Self> {
        let pairs: Vec<&[u8]> = match fingerprint.len() {
            64 => fingerprint.as_bytes().chunks(2).collect(),
            95 => fingerprint.as_bytes().split(|b| *b == b':').collect(),
            _ => return None,
        };
        let ok = pairs.len() == 32
            && (pairs.iter()).all(|p| p.len() == 2 && p.iter().all(u8::is_ascii_hexdigit));
        ok.then(|| {
            let pairs: Vec<String> = (pairs.iter())
                .map(|p| String::from_utf8_lossy(p).to_ascii_lowercase())
                .collect();
            Self(pairs.join(":"))
        })
    }

    /// The fingerprint as pins are kept: lower-case pairs with colons.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A parsed deep link. It may only navigate or pre-fill (DL-2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeepLink {
    /// A registration invite: pre-fills the connect screen.
    Invite {
        /// The invite code.
        code: InviteCode,
        /// The server it is for, when the link names one.
        host: Option<LinkHost>,
        /// The certificate the sender's client trusts there. Only with
        /// `host`; a link with a malformed or a second one has none.
        cert: Option<LinkCert>,
    },
    /// A message permalink (also a message notification's target).
    Message {
        /// The channel.
        channel: ChannelId,
        /// The message.
        message: MessageId,
        /// The server, when the link names one.
        host: Option<LinkHost>,
    },
    /// A channel (also a call notification's target).
    Channel {
        /// The channel.
        channel: ChannelId,
        /// The server, when the link names one.
        host: Option<LinkHost>,
    },
}

impl DeepLink {
    /// The server the link names.
    pub fn host(&self) -> Option<&LinkHost> {
        match self {
            Self::Invite { host, .. } | Self::Message { host, .. } | Self::Channel { host, .. } => {
                host.as_ref()
            }
        }
    }

    /// The canonical link. `parse(&link.format())` gives `link` back.
    pub fn format(&self) -> String {
        self.format_under(SCHEME)
    }

    /// The link to hand to other people: under [`SHARED_SCHEME`], which
    /// every OwnCord client writes.
    pub fn format_shared(&self) -> String {
        self.format_under(SHARED_SCHEME)
    }

    fn format_under(&self, scheme: &str) -> String {
        let mut out = format!("{scheme}://");
        match self {
            Self::Invite { code, .. } => {
                let _ = write!(out, "{INVITE_ROUTE}/{}", code.as_str());
            }
            Self::Message {
                channel, message, ..
            } => {
                let _ = write!(out, "{MESSAGE_ROUTE}/{channel}/{message}");
            }
            Self::Channel { channel, .. } => {
                let _ = write!(out, "{CHANNEL_ROUTE}/{channel}");
            }
        }
        if let Some(host) = self.host() {
            out.push_str("?host=");
            percent_encode_into(host.as_str(), &mut out);
            if let Self::Invite {
                cert: Some(cert), ..
            } = self
            {
                out.push_str("&fp=");
                out.extend(cert.as_str().chars().filter(|c| *c != ':'));
            }
        }
        out
    }
}

/// The query key a notice's own link carries, so that the running app can
/// tell a click on its notice from a link somebody else wrote.
pub const NOTICE_PARAM: &str = "notice";

/// The notice token of `link`, if it carries one. A parsed link ignores it.
pub fn notice_token(link: &str) -> Option<&str> {
    let (_, query) = link.split_once('?')?;
    query.split('&').find_map(|pair| {
        pair.split_once('=')
            .filter(|(key, value)| *key == NOTICE_PARAM && !value.is_empty())
            .map(|(_, value)| value)
    })
}

/// Why a link was refused. Carries no part of the link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DeepLinkError {
    /// Longer than [`MAX_LINK_BYTES`].
    #[error("the link is too long")]
    TooLong,
    /// Not an `owncord-next://` link.
    #[error("not an {SCHEME} link")]
    WrongScheme,
    /// The route or its ids are malformed.
    #[error("the link's route is malformed")]
    BadRoute,
    /// The invite code is malformed.
    #[error("the link's invite code is malformed")]
    BadCode,
    /// The query is malformed (bad escape, bad host, repeated host).
    #[error("the link's query is malformed")]
    BadQuery,
}

/// Parses a deep link (DL-1).
///
/// # Errors
///
/// When the link is longer than [`MAX_LINK_BYTES`], uses another scheme, or
/// any part of it is malformed.
pub fn parse(link: &str) -> Result<DeepLink, DeepLinkError> {
    if link.len() > MAX_LINK_BYTES {
        return Err(DeepLinkError::TooLong);
    }
    let rest = strip_scheme(link).ok_or(DeepLinkError::WrongScheme)?;
    let (path, query) = match rest.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (rest, None),
    };
    let fragment_free = |s: &str| !s.contains('#');
    if !fragment_free(path) || !query.is_none_or(fragment_free) {
        return Err(DeepLinkError::BadRoute);
    }
    let host = match query {
        Some(q) => host_param(q)?,
        None => None,
    };
    let segments: Vec<&str> = path
        .trim_end_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    match segments.as_slice() {
        [MESSAGE_ROUTE, channel, message] => Ok(DeepLink::Message {
            channel: ChannelId::new(parse_id(channel)?).ok_or(DeepLinkError::BadRoute)?,
            message: MessageId::new(parse_id(message)?).ok_or(DeepLinkError::BadRoute)?,
            host,
        }),
        [CHANNEL_ROUTE, channel] => Ok(DeepLink::Channel {
            channel: ChannelId::new(parse_id(channel)?).ok_or(DeepLinkError::BadRoute)?,
            host,
        }),
        [INVITE_ROUTE, code] | [code] if !is_route(code) => Ok(DeepLink::Invite {
            code: InviteCode::new(code).ok_or(DeepLinkError::BadCode)?,
            cert: query.filter(|_| host.is_some()).and_then(cert_param),
            host,
        }),
        _ => Err(DeepLinkError::BadRoute),
    }
}

/// The scheme of the current client's links, read only where a person
/// pastes one (its invites are shared as such links).
const CURRENT_CLIENT_SCHEME: &str = "owncord";

/// What was typed or pasted into an invite field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InviteInput {
    /// The code, in lower case: the server's codes are lower-case hex and
    /// match exactly.
    pub code: InviteCode,
    /// The server, when a pasted link names one.
    pub host: Option<LinkHost>,
    /// The certificate that link names for the server.
    pub cert: Option<LinkCert>,
}

/// Reads an invite field: a code, or a whole invite link of this client or
/// the current one (`normaliseInviteCode` in J3vb/OwnCord
/// `Client/src/lib/nav/deepLink.ts`). `None` when it holds neither.
pub fn invite_input(typed: &str) -> Option<InviteInput> {
    let typed = typed.trim();
    let (code, host, cert) = match typed.split_once("://") {
        None => (InviteCode::new(typed)?, None, None),
        Some((scheme, rest)) => {
            let known = [SCHEME, CURRENT_CLIENT_SCHEME]
                .iter()
                .any(|s| scheme.eq_ignore_ascii_case(s));
            if !known || typed.len() > MAX_LINK_BYTES {
                return None;
            }
            match parse(&format!("{SCHEME}://{rest}")).ok()? {
                DeepLink::Invite { code, host, cert } => (code, host, cert),
                _ => return None,
            }
        }
    };
    Some(InviteInput {
        code: InviteCode::new(&code.as_str().to_ascii_lowercase())?,
        host,
        cert,
    })
}

/// A reserved route name, which is never a bare invite code.
fn is_route(segment: &str) -> bool {
    [MESSAGE_ROUTE, CHANNEL_ROUTE, INVITE_ROUTE].contains(&segment)
}

/// The part after `owncord-next://`, matching the scheme without regard to
/// case.
fn strip_scheme(link: &str) -> Option<&str> {
    let (scheme, rest) = link.split_once("://")?;
    scheme.eq_ignore_ascii_case(SCHEME).then_some(rest)
}

/// A positive decimal id: digits only, no sign, no leading zero.
fn parse_id(segment: &str) -> Result<i64, DeepLinkError> {
    let digits_only = !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_digit());
    if !digits_only || segment.starts_with('0') {
        return Err(DeepLinkError::BadRoute);
    }
    segment.parse::<i64>().map_err(|_| DeepLinkError::BadRoute)
}

/// The `host` query value; other keys are ignored, a repeated `host` is
/// refused.
fn host_param(query: &str) -> Result<Option<LinkHost>, DeepLinkError> {
    let mut host = None;
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if key != "host" {
            continue;
        }
        if host.is_some() {
            return Err(DeepLinkError::BadQuery);
        }
        let decoded = percent_decode(value).ok_or(DeepLinkError::BadQuery)?;
        host = Some(LinkHost::new(&decoded).ok_or(DeepLinkError::BadQuery)?);
    }
    Ok(host)
}

/// The `fp` query value of an invite; `None` when it is malformed or there
/// is more than one. The link itself stays good: the person is asked about
/// the certificate instead.
fn cert_param(query: &str) -> Option<LinkCert> {
    let mut found = (query.split('&')).filter_map(|p| p.strip_prefix("fp="));
    let value = found.next()?;
    if found.next().is_some() {
        return None;
    }
    LinkCert::new(&percent_decode(value)?)
}

/// Decodes `%XX` escapes; `None` on a broken escape or a result that is not
/// UTF-8.
fn percent_decode(value: &str) -> Option<String> {
    let mut out = Vec::with_capacity(value.len());
    let mut bytes = value.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hi = hex_value(bytes.next()?)?;
            let lo = hex_value(bytes.next()?)?;
            out.push((hi << 4) | lo);
        } else {
            out.push(b);
        }
    }
    String::from_utf8(out).ok()
}

fn hex_value(b: u8) -> Option<u8> {
    char::from(b)
        .to_digit(16)
        .and_then(|d| u8::try_from(d).ok())
}

/// Escapes everything except unreserved characters (RFC 3986).
fn percent_encode_into(value: &str, out: &mut String) {
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn a_shared_link_is_the_current_clients() {
        let link = DeepLink::Channel {
            channel: ch(7),
            host: LinkHost::new("chat.example.org:8443"),
        };
        assert_eq!(
            link.format_shared(),
            "owncord://channel/7?host=chat.example.org%3A8443"
        );
    }

    fn ch(n: i64) -> ChannelId {
        ChannelId::new(n).unwrap()
    }
    fn msg(n: i64) -> MessageId {
        MessageId::new(n).unwrap()
    }
    fn host(h: &str) -> Option<LinkHost> {
        Some(LinkHost::new(h).unwrap())
    }

    #[test]
    fn an_invite_field_takes_a_code_or_either_clients_link() {
        let code = |typed: &str| invite_input(typed).map(|i| i.code.as_str().to_owned());
        assert_eq!(code("  3F9A01bc "), Some("3f9a01bc".into()));
        for link in [
            "owncord://invite/3F9A?host=chat.example%3A8443&fp=00",
            "OwnCord-Next://3f9a?host=chat.example%3A8443",
        ] {
            let got = invite_input(link).unwrap();
            assert_eq!(got.code.as_str(), "3f9a", "{link}");
            assert_eq!(got.host, host("chat.example:8443"), "{link}");
        }
        for bad in [
            "",
            "  ",
            "two words",
            "https://example.org/3f9a",
            "owncord://message/1/2",
            "owncord://invite/",
        ] {
            assert_eq!(code(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_invite_names_one_well_formed_certificate_or_none() {
        let hex = "0A".repeat(32);
        let pairs = vec!["0a"; 32].join(":");
        let cert = |query: &str| {
            let read = invite_input(&format!("owncord://invite/3f9a?{query}")).expect(query);
            read.cert.map(|c| c.as_str().to_owned())
        };
        for good in [
            format!("host=h&fp={hex}"),
            format!("fp={pairs}&host=h"),
            format!("host=h&fp={}", pairs.replace(':', "%3A")),
        ] {
            assert_eq!(cert(&good).as_deref(), Some(pairs.as_str()), "{good}");
        }
        for bad in [
            "host=h".to_owned(),
            format!("fp={hex}"),
            format!("host=h&fp={hex}&fp={hex}"),
            format!("host=h&fp={hex}0"),
            format!("host=h&fp={}", "0a".repeat(31)),
            format!("host=h&fp={}", "0g".repeat(32)),
            format!("host=h&fp={}", vec!["0a:"; 32].concat()),
            format!("host=h&fp={}", pairs.replacen(":0a", "0a:", 1)),
            format!("host=h&fp={}", "é".repeat(32)),
            "host=h&fp=".to_owned(),
        ] {
            assert_eq!(cert(&bad), None, "{bad}");
        }
        let link = DeepLink::Invite {
            code: InviteCode::new("3f9a").unwrap(),
            host: host("h:8443"),
            cert: LinkCert::new(&pairs),
        };
        assert_eq!(
            link.format_shared(),
            format!("owncord://invite/3f9a?host=h%3A8443&fp={}", "0a".repeat(32))
        );
    }

    #[test]
    fn routes_of_the_current_client_parse_under_the_new_scheme() {
        assert_eq!(
            parse("owncord-next://message/12/34").unwrap(),
            DeepLink::Message {
                channel: ch(12),
                message: msg(34),
                host: None
            }
        );
        assert_eq!(
            parse("owncord-next://message/12/34?host=chat.example.org%3A8443").unwrap(),
            DeepLink::Message {
                channel: ch(12),
                message: msg(34),
                host: host("chat.example.org:8443")
            }
        );
        assert_eq!(
            parse("owncord-next://channel/7/").unwrap(),
            DeepLink::Channel {
                channel: ch(7),
                host: None
            }
        );
        assert_eq!(
            parse("owncord-next://invite/ab12cd?host=example.org").unwrap(),
            DeepLink::Invite {
                code: InviteCode::new("ab12cd").unwrap(),
                host: host("example.org"),
                cert: None
            }
        );
        assert_eq!(
            parse("OwnCord-Next://ab12cd").unwrap(),
            DeepLink::Invite {
                code: InviteCode::new("ab12cd").unwrap(),
                host: None,
                cert: None
            }
        );
    }

    #[test]
    fn malformed_links_are_refused() {
        use DeepLinkError as E;
        let cases = [
            ("owncord://message/1/2", E::WrongScheme),
            ("https://example.org", E::WrongScheme),
            ("owncord-next:message/1/2", E::WrongScheme),
            ("owncord-next://message/0/2", E::BadRoute),
            ("owncord-next://message/-1/2", E::BadRoute),
            ("owncord-next://message/+1/2", E::BadRoute),
            ("owncord-next://message/01/2", E::BadRoute),
            ("owncord-next://message/1", E::BadRoute),
            ("owncord-next://message/1/2/3", E::BadRoute),
            ("owncord-next://message/9223372036854775808/1", E::BadRoute),
            ("owncord-next://channel/x", E::BadRoute),
            ("owncord-next://channel", E::BadRoute),
            ("owncord-next://", E::BadRoute),
            ("owncord-next://invite/a b", E::BadCode),
            ("owncord-next://invite/%41", E::BadCode),
            ("owncord-next://invite", E::BadRoute),
            ("owncord-next://invite/message", E::BadRoute),
            ("owncord-next://a/b/c", E::BadRoute),
            ("owncord-next://channel/1#x", E::BadRoute),
            ("owncord-next://channel/1?host=a&host=b", E::BadQuery),
            ("owncord-next://channel/1?host=", E::BadQuery),
            ("owncord-next://channel/1?host=a%2", E::BadQuery),
            ("owncord-next://channel/1?host=a%20b", E::BadQuery),
            ("owncord-next://channel/1?host=%FF", E::BadQuery),
        ];
        for (link, want) in cases {
            assert_eq!(parse(link), Err(want), "{link}");
        }
        let long = format!("owncord-next://invite/a?pad={}", "x".repeat(MAX_LINK_BYTES));
        assert_eq!(parse(&long), Err(E::TooLong));
    }

    #[test]
    fn other_query_keys_are_ignored() {
        assert_eq!(
            parse("owncord-next://channel/5?utm=x&host=h&flag").unwrap(),
            DeepLink::Channel {
                channel: ch(5),
                host: host("h")
            }
        );
    }

    #[test]
    fn an_invite_code_never_reaches_debug_output() {
        let link = parse("owncord-next://invite/secretcode").unwrap();
        assert!(!format!("{link:?}").contains("secretcode"));
    }

    fn any_link() -> impl Strategy<Value = DeepLink> {
        let id = 1..=i64::MAX;
        let host = proptest::option::of("[!-~]{1,40}".prop_map(|h| LinkHost::new(&h).unwrap()));
        prop_oneof![
            (
                "[A-Za-z0-9_-]{1,64}",
                host.clone(),
                proptest::option::of("[0-9a-fA-F]{64}")
            )
                .prop_map(|(c, host, fp)| DeepLink::Invite {
                    code: InviteCode::new(&c).unwrap(),
                    cert: host.as_ref().and(fp).and_then(|fp| LinkCert::new(&fp)),
                    host,
                }),
            (id.clone(), id.clone(), host.clone()).prop_map(|(c, m, host)| DeepLink::Message {
                channel: ch(c),
                message: msg(m),
                host
            }),
            (id, host).prop_map(|(c, host)| DeepLink::Channel {
                channel: ch(c),
                host
            }),
        ]
    }

    proptest! {
        #[test]
        fn format_then_parse_gives_the_link_back(link in any_link()) {
            prop_assert_eq!(parse(&link.format()), Ok(link));
        }

        #[test]
        fn parse_never_panics(s in "\\PC{0,300}") {
            let _ = parse(&s);
            let _ = parse(&format!("owncord-next://{s}"));
        }
    }
}
