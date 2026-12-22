//! The icons servers give themselves, kept on disk so the saved servers and
//! the tabs have a picture before any connection (section 4.9). The hash is
//! the one `server-info` reports; another hash means the owner changed the
//! icon. As the current client's (J3vb/OwnCord
//! `Client/src/features/server-rail/serverIcons.ts`).

use owncord_persist::{AppPaths, BlobCache, server_key_hash};

use crate::images::{DecodedImage, Fit, ImageFormat, decode, sniff};

/// The server caps an icon at 64 KiB.
pub const MAX_SERVER_ICON_BYTES: usize = 64 * 1024;
/// Room for the icons of a full server list.
const CACHE_BYTES: u64 = 8 * 1024 * 1024;
/// The largest box an icon is drawn in: 40 px at a scale of 2.
const BOX: Fit = Fit {
    width: 80,
    height: 80,
};

/// The icons on disk. Methods do blocking file I/O and decode: call them off
/// the async threads.
#[derive(Debug, Default)]
pub struct ServerIcons {
    blobs: Option<BlobCache>,
}

fn blob_key(server_key: &str, hash: &str) -> String {
    // The server's own key is part of it: a hash is the server's word, and
    // two servers may say the same one.
    format!("{}-{hash}", server_key_hash(server_key))
}

fn read(bytes: &[u8]) -> Option<DecodedImage> {
    if bytes.len() > MAX_SERVER_ICON_BYTES || sniff(bytes) != Some(ImageFormat::Png) {
        return None;
    }
    decode(bytes, Some(BOX)).ok()
}

impl ServerIcons {
    /// The icons kept under `paths`; `None` keeps nothing.
    #[must_use]
    pub fn open(paths: Option<&AppPaths>) -> Self {
        let dir = paths.map(|p| p.cache_dir().join("server-icons"));
        let blobs = dir.and_then(|d| {
            BlobCache::open(d, CACHE_BYTES)
                .inspect_err(|e| tracing::warn!(error = %e, "server icons are not kept"))
                .ok()
        });
        Self { blobs }
    }

    /// The kept icon `hash` of the server `server_key`.
    #[must_use]
    pub fn load(&self, server_key: &str, hash: &str) -> Option<DecodedImage> {
        read(&self.blobs.as_ref()?.get(&blob_key(server_key, hash))?)
    }

    /// Reads a fetched icon and keeps it; `None` when it is no PNG within the
    /// limits.
    #[must_use]
    pub fn take(&self, server_key: &str, hash: &str, bytes: &[u8]) -> Option<DecodedImage> {
        let icon = read(bytes)?;
        if let Some(blobs) = &self.blobs
            && let Err(e) = blobs.put(&blob_key(server_key, hash), bytes)
        {
            tracing::debug!(error = %e, "a server icon was not kept");
        }
        Some(icon)
    }

    /// Forgets the icon `hash` of `server_key`.
    pub fn remove(&self, server_key: &str, hash: &str) {
        if let Some(blobs) = &self.blobs {
            blobs.remove(&blob_key(server_key, hash));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "0123456789abcdef";

    fn png(side: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(side, side, image::Rgba([200, 10, 10, 255]))
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    /// An icon outlives the run, belongs to its own server, and goes when it
    /// is removed.
    #[test]
    fn an_icon_is_kept_per_server() {
        let dir = std::env::temp_dir().join(format!("owncord-server-icons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let paths = AppPaths::from_root(&dir);
        let icons = ServerIcons::open(Some(&paths));
        let shown = icons.take("a.example:443", HASH, &png(256)).unwrap();
        assert_eq!((shown.width(), shown.height()), (80, 80));
        drop(icons);
        let icons = ServerIcons::open(Some(&paths));
        assert!(icons.load("a.example:443", HASH).is_some());
        assert!(icons.load("b.example:443", HASH).is_none());
        icons.remove("a.example:443", HASH);
        assert!(icons.load("a.example:443", HASH).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Bytes that are no PNG, or too many, are neither shown nor kept.
    #[test]
    fn what_is_no_icon_is_refused() {
        let icons = ServerIcons::default();
        assert!(icons.take("a", HASH, b"GIF89a").is_none());
        let mut big = png(8);
        big.resize(MAX_SERVER_ICON_BYTES + 1, 0);
        assert!(icons.take("a", HASH, &big).is_none());
        assert!(icons.take("a", HASH, &png(8)).is_some(), "kept nowhere");
    }
}
