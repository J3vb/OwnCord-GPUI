//! Recorded sounds, from `fixtures/`.

/// The samples of `fixtures/<name>.wav`, from -1 to 1 at 48 kHz.
///
/// # Panics
/// When there is no such recording.
#[must_use]
pub fn recording(name: &str) -> Vec<f32> {
    let path = format!("{}/fixtures/{name}.wav", env!("CARGO_MANIFEST_DIR"));
    #[expect(clippy::expect_used, reason = "only tests call it")]
    let file = std::fs::read(path).expect("a recording of the fixtures");
    let samples = file.get(44..).unwrap_or_default();
    let (samples, _) = samples.as_chunks();
    let samples = samples.iter().map(|s| i16::from_le_bytes(*s));
    samples.map(|s| f32::from(s) / 32768.0).collect()
}
