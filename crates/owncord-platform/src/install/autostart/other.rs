//! Other systems start no app at sign-in.

use std::io;
use std::path::Path;

use super::LoginEntry;

pub(super) fn is_on(_entry: LoginEntry<'_>) -> io::Result<bool> {
    Ok(false)
}

pub(super) fn add(_entry: LoginEntry<'_>, _exe: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[expect(clippy::unnecessary_wraps, reason = "the others can fail")]
pub(super) fn remove(_entry: LoginEntry<'_>) -> io::Result<()> {
    Ok(())
}

#[expect(clippy::unnecessary_wraps, reason = "the others can fail")]
pub(super) fn repair(_entry: LoginEntry<'_>, _exe: &Path) -> io::Result<bool> {
    Ok(false)
}
