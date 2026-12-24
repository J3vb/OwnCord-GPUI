//! The Windows binary carries every size of the app icon (G-800).
#![cfg(windows)]

const ICON: &[u8] = include_bytes!("../assets/icon.ico");

/// The images of an `.ico` file: a 6-byte header with the count at 4, then
/// 16 bytes per image with its size at 8 and its offset at 12.
fn images(ico: &[u8]) -> Vec<&[u8]> {
    let count = usize::from(u16::from_le_bytes([ico[4], ico[5]]));
    let word =
        |at: usize| u32::from_le_bytes([ico[at], ico[at + 1], ico[at + 2], ico[at + 3]]) as usize;
    (0..count)
        .map(|i| 6 + 16 * i)
        .map(|entry| &ico[word(entry + 12)..][..word(entry + 8)])
        .collect()
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "G-800: the test reads the built binary"
)]
fn the_binary_carries_every_size_of_the_app_icon() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_owncord-native")).unwrap();
    let images = images(ICON);
    assert_eq!(images.len(), 7);
    for image in images {
        // The resource section keeps each image as it is in the file; the
        // first bytes past the PNG signature find it.
        let found = exe
            .windows(image.len())
            .step_by(4)
            .any(|part| part[..32] == image[..32] && part == image);
        assert!(found, "an image of {} bytes is missing", image.len());
    }
}

/// Its version, as Windows shows it, and GPUI's manifest: sharp on every
/// screen, and the current look of Windows' own dialogs.
#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "G-800: the test reads the built binary"
)]
fn the_binary_carries_its_version_and_a_manifest() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_owncord-native")).unwrap();
    // The resources are near the end of the file.
    let end = &exe[exe.len().saturating_sub(16 << 20)..];
    let find = |text: &[u8]| end.windows(text.len()).position(|part| part == text);
    let wide = |text: &str| -> Vec<u8> {
        let units = text.encode_utf16().chain([0]);
        units.flat_map(u16::to_le_bytes).collect()
    };
    let (name, version) = (wide("ProductVersion"), wide(env!("CARGO_PKG_VERSION")));
    let value = &end[find(&name).expect("no version") + name.len()..];
    assert!(value.starts_with(&version) || value[2..].starts_with(&version));
    assert!(find(b">PerMonitorV2</dpiAwareness>").is_some());
    assert!(find(b"Microsoft.Windows.Common-Controls").is_some());
}
