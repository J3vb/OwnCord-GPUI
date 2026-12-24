//! The error body of every REST refusal (OwnCord `docs/api.md`: "Standard
//! Error Response").

use crate::RestErrorCode;
use serde::Deserialize;

/// A REST error body: `{"error": CODE, "message": text}`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RestError {
    /// The error code (`error_codes.rest`).
    pub error: String,
    /// Server text; shown only after sanitising.
    #[serde(default)]
    pub message: String,
    /// With a banned-account 403: the owner's appeal contact.
    #[serde(default)]
    pub appeal_contact: Option<String>,
}

impl RestError {
    /// The typed code; `None` for one this build does not know.
    pub fn code(&self) -> Option<RestErrorCode> {
        RestErrorCode::from_wire(&self.error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rest_error_code() {
        let e: RestError =
            serde_json::from_str(r#"{"error":"UNAUTHORIZED","message":"x"}"#).unwrap();
        assert_eq!(e.code(), Some(RestErrorCode::Unauthorized));
    }
}
