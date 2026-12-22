//! The OS's regional format, for the order of a date and the default clock.
//! Ported from J3vb/OwnCord `Client/src-tauri/src/region.rs` (AGPL-3.0).
//!
//! - Windows: `GetUserDefaultLocaleName`, the region the user picked, which
//!   can differ from the display language.
//! - Linux: `LC_ALL`, then `LC_TIME`, then `LANG` (POSIX `nl_BE.UTF-8`
//!   becomes `nl-BE`); `C` and `POSIX` say nothing.

/// The regional format as a BCP 47 tag ("nl-BE"), or `None` when the OS
/// cannot say. Cheap; read once at start.
#[must_use]
pub fn region() -> Option<String> {
    os_region()
}

#[cfg(windows)]
fn os_region() -> Option<String> {
    use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;

    /// `LOCALE_NAME_MAX_LENGTH`.
    const MAX: i32 = 85;
    let mut buf = [0_u16; MAX as usize];
    // SAFETY: `buf` is a live, writable buffer of the length passed.
    let written = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), MAX) };
    // The count includes the terminating NUL; 0 is failure.
    let len = usize::try_from(written).ok()?.checked_sub(1)?;
    tag_of(&String::from_utf16_lossy(buf.get(..len)?))
}

#[cfg(target_os = "linux")]
fn os_region() -> Option<String> {
    ["LC_ALL", "LC_TIME", "LANG"]
        .iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty())
        .and_then(|value| tag_of(&value))
}

#[cfg(not(any(windows, target_os = "linux")))]
fn os_region() -> Option<String> {
    None
}

/// A POSIX or Windows locale name as a BCP 47 tag: the encoding and modifier
/// dropped (`nl_BE.UTF-8@euro` is `nl-BE`), underscores as hyphens. `C`,
/// `POSIX` and anything that is not letters, digits and hyphens is `None`.
#[cfg_attr(not(any(windows, target_os = "linux", test)), expect(dead_code))]
fn tag_of(raw: &str) -> Option<String> {
    let base = raw.split(['.', '@']).next()?.trim();
    if base.is_empty() || base == "C" || base == "POSIX" {
        return None;
    }
    let tag = base.replace('_', "-");
    let valid = tag.split('-').all(|part| {
        !part.is_empty() && part.len() <= 8 && part.chars().all(|c| c.is_ascii_alphanumeric())
    });
    valid.then_some(tag)
}

#[cfg(test)]
mod tests {
    use super::tag_of;

    #[test]
    fn posix_and_windows_names_become_tags() {
        assert_eq!(tag_of("nl_BE.UTF-8").as_deref(), Some("nl-BE"));
        assert_eq!(tag_of("de_DE.UTF-8@euro").as_deref(), Some("de-DE"));
        assert_eq!(tag_of("sr-Latn-RS").as_deref(), Some("sr-Latn-RS"));
        for nothing in ["C", "C.UTF-8", "POSIX", "", "en__US", "en US"] {
            assert_eq!(tag_of(nothing), None, "{nothing:?}");
        }
    }
}
