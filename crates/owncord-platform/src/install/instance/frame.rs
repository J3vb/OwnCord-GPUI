//! The single-instance frame, version 1 (design note
//! `docs/architecture-notes/platform.md` section 2).
//!
//! `u32` little-endian length, then the payload (at most [`MAX_FRAME`]):
//! version, kind, `u16` little-endian token length, the activation token
//! (printable ASCII), then for an open-link request the link as UTF-8. The
//! reply is one byte. Decoding is total: anything malformed is an error.

use crate::autostart::MINIMIZED_ARG;

/// Largest payload accepted, in bytes (DL-4).
pub const MAX_FRAME: usize = 4096;

/// Longest activation token carried, in bytes.
pub const MAX_TOKEN: usize = 256;

const VERSION: u8 = 1;
const KIND_ACTIVATE: u8 = 1;
const KIND_OPEN: u8 = 2;

/// What a second launch asks the running instance to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// Bring the window forward.
    Activate,
    /// Open this link (not yet parsed: the primary parses it).
    OpenLink(String),
}

/// One request from a second launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstanceRequest {
    /// What it asks.
    pub launch: Launch,
    /// The second launch's activation token (`XDG_ACTIVATION_TOKEN` or
    /// `DESKTOP_STARTUP_ID`), when it had one.
    pub activation_token: Option<String>,
}

/// The running instance's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    /// Queued for the app.
    Accepted,
    /// The running instance is quitting: wait for its lock, then start.
    ShuttingDown,
    /// The app's queue is full; the request was dropped.
    Busy,
}

impl Reply {
    pub(crate) fn to_byte(self) -> u8 {
        match self {
            Self::Accepted => 1,
            Self::ShuttingDown => 2,
            Self::Busy => 3,
        }
    }

    pub(crate) fn from_byte(b: u8) -> Option<Self> {
        match b {
            1 => Some(Self::Accepted),
            2 => Some(Self::ShuttingDown),
            3 => Some(Self::Busy),
            _ => None,
        }
    }
}

/// Why a frame was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    /// Larger than [`MAX_FRAME`].
    #[error("frame too large")]
    TooLarge,
    /// Shorter than its fields say.
    #[error("frame truncated")]
    Truncated,
    /// Unknown version or kind, a bad token, trailing bytes, or a link that
    /// is not UTF-8.
    #[error("frame malformed")]
    Malformed,
}

impl InstanceRequest {
    /// The payload, without the length prefix.
    ///
    /// # Errors
    ///
    /// [`FrameError::TooLarge`] when the link and token do not fit.
    pub fn encode(&self) -> Result<Vec<u8>, FrameError> {
        let token = self
            .activation_token
            .as_deref()
            .filter(|t| valid_token(t))
            .unwrap_or("");
        let token_len = u16::try_from(token.len()).map_err(|_| FrameError::TooLarge)?;
        let mut out = Vec::with_capacity(8 + token.len());
        out.push(VERSION);
        match &self.launch {
            Launch::Activate => out.push(KIND_ACTIVATE),
            Launch::OpenLink(_) => out.push(KIND_OPEN),
        }
        out.extend_from_slice(&token_len.to_le_bytes());
        out.extend_from_slice(token.as_bytes());
        if let Launch::OpenLink(link) = &self.launch {
            out.extend_from_slice(link.as_bytes());
        }
        if out.len() > MAX_FRAME {
            return Err(FrameError::TooLarge);
        }
        Ok(out)
    }

    /// Reads a payload.
    ///
    /// # Errors
    ///
    /// When the payload is too large, truncated or malformed.
    pub fn decode(payload: &[u8]) -> Result<Self, FrameError> {
        if payload.len() > MAX_FRAME {
            return Err(FrameError::TooLarge);
        }
        let [version, kind, l0, l1, rest @ ..] = payload else {
            return Err(FrameError::Truncated);
        };
        if *version != VERSION {
            return Err(FrameError::Malformed);
        }
        let token_len = usize::from(u16::from_le_bytes([*l0, *l1]));
        if token_len > MAX_TOKEN {
            return Err(FrameError::Malformed);
        }
        let (token, body) = rest
            .split_at_checked(token_len)
            .ok_or(FrameError::Truncated)?;
        let token = std::str::from_utf8(token).map_err(|_| FrameError::Malformed)?;
        if !token.is_empty() && !valid_token(token) {
            return Err(FrameError::Malformed);
        }
        let launch = match *kind {
            KIND_ACTIVATE if body.is_empty() => Launch::Activate,
            KIND_OPEN if !body.is_empty() => Launch::OpenLink(
                std::str::from_utf8(body)
                    .map_err(|_| FrameError::Malformed)?
                    .to_owned(),
            ),
            _ => return Err(FrameError::Malformed),
        };
        Ok(Self {
            launch,
            activation_token: (!token.is_empty()).then(|| token.to_owned()),
        })
    }
}

/// An activation token: 1 to [`MAX_TOKEN`] bytes of printable ASCII.
pub(crate) fn valid_token(t: &str) -> bool {
    !t.is_empty() && t.len() <= MAX_TOKEN && t.bytes().all(|b| b.is_ascii_graphic())
}

/// Reads the launch from the command line, without the program name:
/// nothing is activate, `-- <url>` opens the link, anything else is
/// treated as activate (DL-3); [`started_at_login`] reads the login entry's
/// own argument.
pub fn launch_from_args<I, S>(args: I) -> Launch
where
    I: IntoIterator<Item = S>,
    S: Into<std::ffi::OsString>,
{
    let args: Vec<std::ffi::OsString> = args.into_iter().map(Into::into).collect();
    match args.as_slice() {
        [sep, url] if sep == "--" => match url.to_str() {
            Some(u) if !u.is_empty() => Launch::OpenLink(u.to_owned()),
            _ => Launch::Activate,
        },
        _ => Launch::Activate,
    }
}

/// Whether the command line is the login entry's (`crate::autostart`): the
/// system started the app, not the user.
pub fn started_at_login<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: Into<std::ffi::OsString>,
{
    let mut args = args.into_iter().map(Into::into);
    args.next().is_some_and(|a| a == MINIMIZED_ARG) && args.next().is_none()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn requests_round_trip() {
        for r in [
            InstanceRequest {
                launch: Launch::Activate,
                activation_token: None,
            },
            InstanceRequest {
                launch: Launch::OpenLink("owncord-next://channel/1".into()),
                activation_token: Some("tok_123".into()),
            },
        ] {
            assert_eq!(InstanceRequest::decode(&r.encode().unwrap()), Ok(r));
        }
    }

    #[test]
    fn malformed_frames_are_refused() {
        use FrameError as E;
        let cases: [(&[u8], E); 9] = [
            (&[], E::Truncated),
            (&[1, 1, 0], E::Truncated),
            (&[2, 1, 0, 0], E::Malformed),
            (&[1, 9, 0, 0], E::Malformed),
            (&[1, 1, 0, 0, b'x'], E::Malformed),
            (&[1, 2, 0, 0], E::Malformed),
            (&[1, 2, 5, 0, b'a'], E::Truncated),
            (&[1, 2, 1, 0, b' ', b'x'], E::Malformed),
            (&[1, 2, 0, 0, 0xff], E::Malformed),
        ];
        for (bytes, want) in cases {
            assert_eq!(InstanceRequest::decode(bytes), Err(want), "{bytes:?}");
        }
        let big = vec![b'a'; MAX_FRAME + 1];
        assert_eq!(InstanceRequest::decode(&big), Err(E::TooLarge));
        let too_long = InstanceRequest {
            launch: Launch::OpenLink("x".repeat(MAX_FRAME)),
            activation_token: None,
        };
        assert_eq!(too_long.encode(), Err(E::TooLarge));
    }

    #[test]
    fn a_bad_token_is_left_out_rather_than_sent() {
        let r = InstanceRequest {
            launch: Launch::Activate,
            activation_token: Some("has space".into()),
        };
        assert_eq!(
            InstanceRequest::decode(&r.encode().unwrap())
                .unwrap()
                .activation_token,
            None
        );
    }

    #[test]
    fn the_command_line_takes_only_the_argument_after_the_separator() {
        assert_eq!(launch_from_args(Vec::<String>::new()), Launch::Activate);
        assert_eq!(
            launch_from_args(["--", "owncord-next://channel/1"]),
            Launch::OpenLink("owncord-next://channel/1".into())
        );
        assert_eq!(
            launch_from_args(["owncord-next://channel/1"]),
            Launch::Activate
        );
        assert_eq!(launch_from_args(["--", "a", "b"]), Launch::Activate);
        assert_eq!(launch_from_args(["--flag"]), Launch::Activate);
        assert_eq!(launch_from_args(["--minimized"]), Launch::Activate);
        assert!(started_at_login(["--minimized"]));
        assert!(!started_at_login(Vec::<String>::new()));
        assert!(!started_at_login(["--", "--minimized"]), "a link");
        assert!(!started_at_login(["--minimized", "--", "x"]));
    }

    proptest! {
        #[test]
        fn decode_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..600)) {
            let _ = InstanceRequest::decode(&bytes);
        }
    }
}
