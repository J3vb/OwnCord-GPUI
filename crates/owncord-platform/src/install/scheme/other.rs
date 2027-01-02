//! Elsewhere the app's package names the schemes it opens (`Info.plist` on
//! iOS), so there is nothing to register.

use std::io;
use std::path::Path;

use super::{Registration, SchemeSpec};

#[expect(clippy::unnecessary_wraps, reason = "the others can fail")]
pub(super) fn register(_spec: SchemeSpec<'_>, _exe: &Path) -> io::Result<Registration> {
    Ok(Registration::Unchanged)
}
