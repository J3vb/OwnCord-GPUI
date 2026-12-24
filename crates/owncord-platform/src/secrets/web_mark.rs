//! The "came from the internet" mark Windows keeps with a downloaded file
//! (the `Zone.Identifier` stream), which SmartScreen and Protected View read.

use std::io;
use std::path::Path;

/// Marks `file` as downloaded from the internet. Other systems have no such
/// mark and nothing happens there.
///
/// # Errors
///
/// Windows: the stream could not be written, as on a file system without
/// named streams.
pub fn mark_downloaded(file: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        let mut stream = file.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n")
    }
    #[cfg(not(windows))]
    {
        let _ = file;
        Ok(())
    }
}
