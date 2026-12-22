// Modified for OwnCord-GPUI (see patches/README.md): an activation token
// another process handed over can be offered to the windows.

#![cfg(any(target_os = "linux", target_os = "freebsd"))]
mod linux;

pub use linux::{current_platform, linux_platform, offer_activation_token};
