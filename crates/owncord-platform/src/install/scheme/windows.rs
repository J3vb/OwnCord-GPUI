//! The handler on Windows: the scheme's key under the user's `Classes`.

use std::io;
use std::path::Path;

use windows_registry::CURRENT_USER;

use super::{Registration, SchemeSpec};

pub(super) fn register(spec: SchemeSpec<'_>, exe: &Path) -> io::Result<Registration> {
    let command = format!("\"{}\" -- \"%1\"", exe.display());
    let base = format!(r"Software\Classes\{}", spec.scheme);
    let current = CURRENT_USER
        .open(format!(r"{base}\shell\open\command"))
        .and_then(|k| k.get_string(""));
    if current.is_ok_and(|c| c == command) {
        return Ok(Registration::Unchanged);
    }
    let to_io = io::Error::from;
    let root = CURRENT_USER.create(&base).map_err(to_io)?;
    root.set_string("", format!("URL:{}", spec.display_name))
        .map_err(to_io)?;
    root.set_string("URL Protocol", "").map_err(to_io)?;
    CURRENT_USER
        .create(format!(r"{base}\shell\open\command"))
        .and_then(|k| k.set_string("", &command))
        .map_err(to_io)?;
    Ok(Registration::Written)
}
