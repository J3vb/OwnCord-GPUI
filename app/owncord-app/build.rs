//! Puts the app icon in the Windows binary: Explorer, the taskbar and Alt+Tab
//! show it, and GPUI gives it to every window (G-800).

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rerun-if-changed=assets/owncord.rc");
    println!("cargo::rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        embed_resource::compile("assets/owncord.rc", embed_resource::NONE).manifest_required()?;
    }
    Ok(())
}
