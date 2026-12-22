//! The keyboard on Windows: `GetAsyncKeyState`, which also reads the mouse
//! side buttons. Copied in part from J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/ptt.rs`.

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MAPVK_VSC_TO_VK, MapVirtualKeyW,
};

use super::{BACKTICK, KeyCode, SUPER};

/// The right Windows key.
const RIGHT_SUPER: u8 = 0x5C;
/// The scan code of the key left of 1.
const SCAN_BACKTICK: u32 = 0x29;

pub(super) struct Keyboard;

impl Keyboard {
    #[expect(clippy::unnecessary_wraps, reason = "the X11 keyboard can be missing")]
    pub(super) fn open() -> Option<Self> {
        Some(Self)
    }
}

fn is_down(vk: u8) -> bool {
    // SAFETY: GetAsyncKeyState takes any virtual-key code and only reads.
    let state = unsafe { GetAsyncKeyState(i32::from(vk)) };
    // The top bit says that the key is down now.
    state < 0
}

/// The code the current layout gives the key left of 1; anything but a
/// punctuation key falls back, so it never becomes a letter or a digit.
fn backtick() -> u8 {
    // SAFETY: MapVirtualKeyW only reads the thread's keyboard layout.
    let vk = unsafe { MapVirtualKeyW(SCAN_BACKTICK, MAPVK_VSC_TO_VK) };
    u8::try_from(vk)
        .ok()
        .filter(|vk| (0xBA..=0xE2).contains(vk))
        .unwrap_or(BACKTICK)
}

impl super::poll::Keyboard for Keyboard {
    fn down(&mut self, keys: &[KeyCode]) -> Option<Vec<KeyCode>> {
        Some(
            keys.iter()
                .copied()
                .filter(|k| match k.0 {
                    SUPER => is_down(SUPER) || is_down(RIGHT_SUPER),
                    BACKTICK => is_down(backtick()),
                    vk => is_down(vk),
                })
                .collect(),
        )
    }
}
