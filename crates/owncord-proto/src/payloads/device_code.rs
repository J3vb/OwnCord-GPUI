//! QR code sign-in REST bodies (OwnCord `docs/api.md`: "QR code sign-in").
//! A device that is signed in and a new one share a short-lived request:
//! one shows its code, the other scans it, and the new one gets a session
//! once the signed-in one approves it.

use super::RestUser;
use super::expose_secret;
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use std::fmt;

/// The body of the two calls about a scanned code: `POST
/// /api/v1/auth/device-code/claim` and `POST
/// /api/v1/users/me/device-codes/scan`.
#[derive(Serialize)]
pub struct DeviceCodeScan {
    /// The code in the QR code.
    #[serde(serialize_with = "expose_secret")]
    pub code: SecretString,
}

impl fmt::Debug for DeviceCodeScan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeviceCodeScan { code: [redacted] }")
    }
}

/// The reply to a claim as sent. Use [`DeviceCodeClaimed::checked`].
#[derive(Deserialize)]
pub struct DeviceCodeClaimed {
    /// Collects the sign-in; stays on this device.
    pub secret: SecretString,
    /// The number the other device asks for.
    pub number: String,
    /// Whose account signs this device in.
    pub username: String,
}

impl fmt::Debug for DeviceCodeClaimed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeviceCodeClaimed { [redacted] }")
    }
}

impl DeviceCodeClaimed {
    /// The reply, when its number is one to type.
    #[must_use]
    pub fn checked(self) -> Option<Self> {
        is_device_number(&self.number).then_some(self)
    }
}

/// How a request stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceCodeStatus {
    /// Nobody scanned the code yet.
    Waiting,
    /// Scanned; the number on the new device is asked for.
    Confirm,
    /// Approved; the new device collects its session.
    Approved,
    /// The new device is signed in. Only the approving side sees this.
    Done,
    /// Turned down, or ended.
    Refused,
}

/// The reply to `POST /api/v1/auth/device-code`: a code for a device
/// without a session, and the secret that collects its sign-in.
#[derive(Deserialize)]
pub struct DeviceCodeOpened {
    /// What the QR code holds.
    pub code: SecretString,
    /// Stays on this device.
    pub secret: SecretString,
    /// Seconds the code can be scanned.
    pub expires_in: u32,
}

impl fmt::Debug for DeviceCodeOpened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceCodeOpened")
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

/// `POST /api/v1/auth/device-code/poll` request body.
#[derive(Serialize)]
pub struct DeviceCodePollRequest {
    /// The secret of [`DeviceCodeOpened`].
    #[serde(serialize_with = "expose_secret")]
    pub secret: SecretString,
}

impl fmt::Debug for DeviceCodePollRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeviceCodePollRequest { secret: [redacted] }")
    }
}

/// The reply to a poll as sent. Use [`DeviceCodePoll::into_outcome`].
#[derive(Deserialize)]
pub struct DeviceCodePoll {
    /// How the request stands.
    pub status: DeviceCodeStatus,
    /// With `confirm`: the number the other device asks for.
    #[serde(default)]
    pub number: Option<String>,
    /// With `confirm`: whose account signs this device in.
    #[serde(default)]
    pub username: Option<String>,
    /// With `approved`: the session token.
    #[serde(default)]
    pub token: Option<SecretString>,
    /// With `approved`: the signed-in user.
    #[serde(default)]
    pub user: Option<RestUser>,
}

/// What a poll said.
pub enum DeviceCodeOutcome {
    /// Nobody scanned the code yet.
    Waiting,
    /// Scanned by a device of `username`, which asks for `number`.
    Confirm {
        /// Two digits.
        number: String,
        /// The handle of the account.
        username: String,
    },
    /// Signed in.
    SignedIn {
        /// The session token.
        token: SecretString,
        /// The user.
        user: RestUser,
    },
    /// Turned down, or ended.
    Refused,
}

impl fmt::Debug for DeviceCodeOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Waiting => "Waiting",
            Self::Confirm { .. } => "Confirm { [redacted] }",
            Self::SignedIn { .. } => "SignedIn { [redacted] }",
            Self::Refused => "Refused",
        })
    }
}

impl DeviceCodePoll {
    /// The outcome; `None` when the reply lacks what its status needs.
    #[must_use]
    pub fn into_outcome(self) -> Option<DeviceCodeOutcome> {
        Some(match self.status {
            DeviceCodeStatus::Waiting => DeviceCodeOutcome::Waiting,
            DeviceCodeStatus::Confirm => DeviceCodeOutcome::Confirm {
                number: self.number.filter(|n| is_device_number(n))?,
                username: self.username?,
            },
            DeviceCodeStatus::Approved | DeviceCodeStatus::Done => DeviceCodeOutcome::SignedIn {
                token: self.token?,
                user: self.user?,
            },
            DeviceCodeStatus::Refused => DeviceCodeOutcome::Refused,
        })
    }
}

/// Whether `text` is a number as the new device shows it: two digits.
#[must_use]
pub fn is_device_number(text: &str) -> bool {
    text.len() == 2 && text.bytes().all(|b| b.is_ascii_digit())
}

/// The reply to `POST /api/v1/users/me/device-codes`: a code that signs a
/// new device in to this account.
#[derive(Deserialize)]
pub struct DeviceCodeAdded {
    /// The request, for the calls about it.
    pub id: String,
    /// What the QR code holds.
    pub code: SecretString,
    /// Seconds the code can be scanned.
    pub expires_in: u32,
}

impl fmt::Debug for DeviceCodeAdded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceCodeAdded")
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

/// `GET /api/v1/users/me/device-codes/{id}`, and the reply to a scan: the
/// request as the approving side sees it. `Debug` gives the status only (LOG-3).
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct DeviceCodeRequest {
    /// The request, for the calls about it.
    #[serde(default)]
    pub id: String,
    /// How the request stands.
    pub status: DeviceCodeStatus,
    /// The new device's user agent; empty until it scanned the code.
    #[serde(default)]
    pub device: String,
    /// The new device's address; empty until it scanned the code.
    #[serde(default)]
    pub ip: String,
    /// The new device comes from the address of this one. A server that does
    /// not say counts as no.
    #[serde(default)]
    pub same_address: bool,
}

impl fmt::Debug for DeviceCodeRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceCodeRequest")
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

/// `POST /api/v1/users/me/device-codes/{id}/approve` request body.
#[derive(Serialize)]
pub struct DeviceCodeApproval {
    /// The number the new device shows.
    pub number: String,
}

impl fmt::Debug for DeviceCodeApproval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DeviceCodeApproval { number: [redacted] }")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome(json: &str) -> Option<DeviceCodeOutcome> {
        serde_json::from_str::<DeviceCodePoll>(json)
            .unwrap()
            .into_outcome()
    }

    #[test]
    fn a_poll_says_how_the_request_stands() {
        assert!(matches!(
            outcome(r#"{"status":"waiting"}"#),
            Some(DeviceCodeOutcome::Waiting)
        ));
        assert!(matches!(
            outcome(r#"{"status":"refused"}"#),
            Some(DeviceCodeOutcome::Refused)
        ));
        let Some(DeviceCodeOutcome::Confirm { number, username }) =
            outcome(r#"{"status":"confirm","number":"07","username":"alex"}"#)
        else {
            panic!("no number");
        };
        assert_eq!((&*number, &*username), ("07", "alex"));
        assert!(matches!(
            outcome(r#"{"status":"approved","token":"t","user":{"id":7,"username":"alex"}}"#),
            Some(DeviceCodeOutcome::SignedIn { user, .. }) if user.id.get() == 7
        ));
    }

    #[test]
    fn a_poll_without_its_parts_is_no_answer() {
        for json in [
            r#"{"status":"confirm","username":"alex"}"#,
            r#"{"status":"confirm","number":"4x","username":"alex"}"#,
            r#"{"status":"confirm","number":"421","username":"alex"}"#,
            r#"{"status":"confirm","number":"42"}"#,
            r#"{"status":"approved","token":"t"}"#,
            r#"{"status":"approved","user":{"id":7,"username":"alex"}}"#,
        ] {
            assert!(outcome(json).is_none(), "{json}");
        }
        assert!(serde_json::from_str::<DeviceCodePoll>(r#"{"status":"later"}"#).is_err());
    }

    #[test]
    fn a_claim_needs_a_number_to_type() {
        let claimed = |number: &str| {
            let json = format!(r#"{{"secret":"s","number":"{number}","username":"alex"}}"#);
            (serde_json::from_str::<DeviceCodeClaimed>(&json).unwrap()).checked()
        };
        assert!(claimed("07").is_some_and(|c| c.number == "07" && c.username == "alex"));
        assert!(claimed("7").is_none() && claimed("4x").is_none() && claimed("").is_none());
    }

    #[test]
    fn a_scan_sends_the_code_and_learns_who_asks() {
        let scan = DeviceCodeScan { code: "abc".into() };
        assert_eq!(serde_json::to_string(&scan).unwrap(), r#"{"code":"abc"}"#);
        let request: DeviceCodeRequest = serde_json::from_str(
            r#"{"id":"r1","status":"confirm","device":"PC","ip":"192.0.2.7","same_address":true}"#,
        )
        .unwrap();
        assert!(request.id == "r1" && request.same_address);
        let older: DeviceCodeRequest = serde_json::from_str(r#"{"status":"waiting"}"#).unwrap();
        assert!(
            !older.same_address,
            "a server that does not say counts as no"
        );
    }

    #[test]
    fn nothing_secret_shows_in_debug() {
        let opened: DeviceCodeOpened =
            serde_json::from_str(r#"{"code":"hidden1","secret":"hidden2","expires_in":120}"#)
                .unwrap();
        let added: DeviceCodeAdded =
            serde_json::from_str(r#"{"id":"hidden3","code":"hidden4","expires_in":120}"#).unwrap();
        let request: DeviceCodeRequest =
            serde_json::from_str(r#"{"status":"confirm","device":"hidden5","ip":"hidden6"}"#)
                .unwrap();
        let confirm = outcome(r#"{"status":"confirm","number":"42","username":"hidden7"}"#);
        let approval = DeviceCodeApproval {
            number: "42".into(),
        };
        let scan = DeviceCodeScan {
            code: "hidden8".into(),
        };
        let claimed: DeviceCodeClaimed =
            serde_json::from_str(r#"{"secret":"hidden9","number":"42","username":"hidden10"}"#)
                .unwrap();
        let all =
            format!("{opened:?}{added:?}{request:?}{confirm:?}{approval:?}{scan:?}{claimed:?}");
        assert!(!all.contains("hidden") && !all.contains("42"), "{all}");
    }
}
