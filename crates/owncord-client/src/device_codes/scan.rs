//! Reading the text of a scanned QR code (`parseSignInCode` in J3vb/OwnCord
//! `Client/src/features/device-sign-in/signInCode.ts`).

use owncord_transport::{AddrPolicy, ServerAddr};
use secrecy::SecretString;
use url::form_urlencoded;

use super::HEX_DIGITS_OF_CERT;

const PREFIX: &str = "owncord-signin:";
const MAX_KIND_LETTERS: usize = 16;
const MAX_QUERY_CHARS: usize = 600;

/// What a scanned text is. It comes from outside, so every part is checked.
#[derive(Debug, Clone)]
pub enum Scanned {
    /// A PC that is signed in shows it: it signs this device in.
    SignsIn(ScannedCode),
    /// A PC that is not signed in shows it: this device lets it in.
    LetsIn(ScannedCode),
    /// A sign-in code of a version this app does not know yet.
    Newer,
    /// Anything else.
    Other,
}

/// A sign-in code. Whoever has it has half of a sign-in, so `Debug` hides it.
#[derive(Clone)]
pub struct ScannedCode {
    /// The server it is for, with its port when that is not the usual one.
    pub host: String,
    pub(crate) code: SecretString,
    /// The server's certificate as the PC trusts it, 64 hex digits; only in a
    /// code that signs this device in.
    pub(crate) cert: Option<String>,
}

impl std::fmt::Debug for ScannedCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ScannedCode([redacted])")
    }
}

impl ScannedCode {
    /// A code for tests, for a `host` a real one could not name.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn for_test(host: &str, code: &str, cert: Option<&str>) -> Self {
        Self {
            host: host.to_owned(),
            code: code.into(),
            cert: cert.map(str::to_owned),
        }
    }

    /// Whether it is for the server at `addr`.
    pub(crate) fn is_for(&self, addr: &ServerAddr) -> bool {
        ServerAddr::parse(&self.host, AddrPolicy::default())
            .is_ok_and(|mine| mine.key() == addr.key())
    }
}

/// Reads a scanned text.
#[must_use]
pub fn read(text: &str) -> Scanned {
    parse(text).unwrap_or(Scanned::Other)
}

fn parse(text: &str) -> Option<Scanned> {
    let (kind, query) = text.strip_prefix(PREFIX)?.split_once('?')?;
    let word = (1..=MAX_KIND_LETTERS).contains(&kind.len())
        && kind.bytes().all(|b| b.is_ascii_lowercase());
    let fits =
        !query.is_empty() && query.len() <= MAX_QUERY_CHARS && !query.chars().any(char::is_control);
    if !word || !fits {
        return None;
    }
    let part = |name: &str| {
        form_urlencoded::parse(query.as_bytes())
            .find_map(|(key, value)| (key == name).then(|| value.into_owned()))
    };
    if part("v").as_deref() != Some("1") {
        return Some(Scanned::Newer);
    }
    let host = part("h").filter(|h| is_host(h))?;
    let code = part("c").filter(|c| is_code(c))?.into();
    match kind {
        "ok" => Some(Scanned::LetsIn(ScannedCode {
            host,
            code,
            cert: None,
        })),
        "add" => {
            let cert = part("fp");
            (cert.as_deref().is_none_or(is_cert)).then_some(Scanned::SignsIn(ScannedCode {
                host,
                code,
                cert,
            }))
        }
        _ => None,
    }
}

/// A server's name with maybe a port, and nothing else of an address.
fn is_host(text: &str) -> bool {
    !text.contains(['/', '\\', '@', '?', '#'])
        && !text.contains(char::is_whitespace)
        && ServerAddr::parse(text, AddrPolicy::default()).is_ok()
}

fn is_code(text: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
    (16..=128).contains(&text.len()) && text.bytes().all(plain)
}

fn is_cert(text: &str) -> bool {
    text.len() == HEX_DIGITS_OF_CERT && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret as _;

    use super::*;
    use crate::device_codes::QrText;

    const CODE: &str = "AbCdEf0123456789_-AbCdEf01234567";

    fn add(rest: &str) -> String {
        format!("owncord-signin:add?v=1&h=chat.example.com&c={CODE}{rest}")
    }

    /// What one side shows, the other side reads.
    #[test]
    fn a_code_of_this_client_is_read() {
        let (code, cert) = (SecretString::from(CODE), "0a".repeat(32));
        let shown = QrText::to_add("chat.example.com:8443", &code, Some(&cert));
        let Scanned::SignsIn(read_back) = read(shown.as_str()) else {
            panic!("not read");
        };
        assert_eq!(read_back.host, "chat.example.com:8443");
        assert_eq!(read_back.code.expose_secret(), CODE);
        assert_eq!(read_back.cert, Some(cert));
        assert_eq!(format!("{read_back:?}"), "ScannedCode([redacted])");

        let shown = QrText::to_sign_in("[2001:db8::7]:8443", &code);
        assert!(
            matches!(read(shown.as_str()), Scanned::LetsIn(c) if c.host == "[2001:db8::7]:8443")
        );
        assert!(matches!(read(&add("")), Scanned::SignsIn(c) if c.cert.is_none()));
    }

    /// The side that is signed in trusts its own certificate, so a code for
    /// it names none.
    #[test]
    fn only_a_code_that_signs_in_names_a_certificate() {
        let text = add("&fp=zz").replace(":add", ":ok");
        assert!(matches!(read(&text), Scanned::LetsIn(c) if c.cert.is_none()));
    }

    #[test]
    fn a_newer_code_is_told_apart() {
        for text in [
            "owncord-signin:add?v=2&x=1",
            "owncord-signin:later?v=9",
            "owncord-signin:ok?h=chat.example.com",
        ] {
            assert!(matches!(read(text), Scanned::Newer), "{text}");
        }
    }

    #[test]
    fn anything_else_is_no_sign_in_code() {
        let long = add(&format!("&x={}", "y".repeat(600)));
        let upper = add(&format!("&fp={}", "AB".repeat(32)));
        for text in [
            "",
            "https://chat.example.com",
            "owncord-signin:",
            "owncord-signin:add",
            "owncord-signin:add?",
            "owncord-signin:ADD?v=1",
            "owncord-signin:?v=1",
            "OWNCORD-SIGNIN:add?v=1",
            &format!("owncord-signin:later?v=1&h=chat.example.com&c={CODE}"),
            &format!("owncord-signin:add?v=1&c={CODE}"),
            "owncord-signin:add?v=1&h=chat.example.com&c=short",
            "owncord-signin:add?v=1&h=chat.example.com&c=AbCdEf0123456789%20AbCd",
            &add("&fp=ab"),
            &add("&fp="),
            &format!(" {}", add("")),
            &format!("{}\n", add("")),
            &long,
            &upper,
        ] {
            assert!(matches!(read(text), Scanned::Other), "{text}");
        }
    }

    #[test]
    fn the_server_is_a_name_and_no_more() {
        for host in [
            "https%3A%2F%2Fchat.example.com",
            "chat.example.com%2Fadmin",
            "alex%40chat.example.com",
            "chat.example.com%3Fa",
            "chat.example.com%3A99999",
            "chat%20example.com",
            "",
        ] {
            let text = format!("owncord-signin:add?v=1&h={host}&c={CODE}");
            assert!(matches!(read(&text), Scanned::Other), "{host}");
        }
    }

    #[test]
    fn a_code_knows_its_server() {
        let addr = ServerAddr::parse("chat.example.com", AddrPolicy::default()).unwrap();
        for (host, same) in [
            ("Chat.Example.com:443", true),
            ("chat.example.com:8443", false),
            ("other.example.com", false),
        ] {
            assert_eq!(ScannedCode::for_test(host, CODE, None).is_for(&addr), same);
        }
    }
}
