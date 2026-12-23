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
#[allow(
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
