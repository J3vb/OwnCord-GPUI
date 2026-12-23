//! Puts the app icon and the version in the Windows binary: Explorer, the
//! taskbar and Alt+Tab show the icon, GPUI gives it to every window (G-800),
//! and Windows shows the name and version in Properties and in Task Manager.

use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        let icon = Path::new(&std::env::var("CARGO_MANIFEST_DIR")?).join("assets/icon.ico");
        let file = Path::new(&std::env::var("OUT_DIR")?).join("owncord.rc");
        let text = resources(
            &icon.display().to_string(),
            &std::env::var("CARGO_PKG_VERSION")?,
        );
        #[expect(clippy::disallowed_methods, reason = "D-365: a build script")]
        std::fs::write(&file, text)?;
        embed_resource::compile(&file, embed_resource::NONE).manifest_required()?;
    }
    Ok(())
}

/// GPUI loads the window icon by the id 1 (G-800).
fn resources(icon: &str, version: &str) -> String {
    let icon = icon.replace('\\', r"\\");
    let numbers = version.replace('.', ",");
    let values: String = [
        ("CompanyName", "OwnCord"),
        ("FileDescription", "OwnCord (Native)"),
        ("ProductName", "OwnCord (Native)"),
        ("OriginalFilename", "owncord-native.exe"),
        ("LegalCopyright", "AGPL-3.0"),
        ("FileVersion", version),
        ("ProductVersion", version),
    ]
    .iter()
    .map(|(name, value)| format!("      VALUE \"{name}\", \"{value}\"\n"))
    .collect();
    format!(
        "1 ICON \"{icon}\"\n\
         1 VERSIONINFO\n\
         FILEVERSION {numbers},0\n\
         PRODUCTVERSION {numbers},0\n\
         FILEOS 0x40004\n\
         FILETYPE 1\n\
         BEGIN\n\
         \x20 BLOCK \"StringFileInfo\"\n  BEGIN\n    BLOCK \"040904b0\"\n    BEGIN\n{values}    END\n  END\n\
         \x20 BLOCK \"VarFileInfo\"\n  BEGIN\n    VALUE \"Translation\", 0x409, 1200\n  END\n\
         END\n"
    )
}
