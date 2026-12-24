//! The keyboard on X11: `QueryKeymap` for the keys, XInput2 for the mouse
//! side buttons (the core protocol stops at button 5), over x11rb, which
//! GPUI already brings. Copied in part from J3vb/OwnCord (AGPL-3.0)
//! `Client/src-tauri/src/ptt.rs` and `mouse_buttons.rs`.
//!
//! The server reports keys by keycode. Letters and the keys with a name
//! are found by what the layout puts on them; digits, function keys and
//! the key left of 1 by their place, as a layout can hide a digit behind
//! Shift (AZERTY) or give F13 and up another meaning.

use std::collections::HashMap;

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xinput::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, Window};
use x11rb::rust_connection::RustConnection;

use super::{ALT, BACKTICK, CTRL, F1, KeyCode, MOUSE_4, MOUSE_5, SHIFT, SUPER};

/// X button numbers of the side buttons.
const BUTTON_BACK: usize = 8;
const BUTTON_FORWARD: usize = 9;

/// Keysyms per key found by meaning. AltGr counts as Alt, as on Windows.
const KEYSYMS: &[(u8, &[u32])] = &[
    (SHIFT, &[0xffe1, 0xffe2]),
    (CTRL, &[0xffe3, 0xffe4]),
    (ALT, &[0xffe9, 0xffea, 0xfe03]),
    (SUPER, &[0xffeb, 0xffec]),
    (0x14, &[0xffe5]),
    (0x20, &[0x20]),
    (0x21, &[0xff55]),
    (0x22, &[0xff56]),
    (0x23, &[0xff57]),
    (0x24, &[0xff50]),
    (0x25, &[0xff51]),
    (0x26, &[0xff52]),
    (0x27, &[0xff53]),
    (0x28, &[0xff54]),
    (0x2D, &[0xff63]),
    (0x2E, &[0xffff]),
];

/// The keycodes of `A` to `Z` by their place on a US keyboard, for a
/// layout that has no Latin letters.
const LETTERS_BY_PLACE: [u8; 26] = [
    38, 56, 54, 40, 26, 41, 42, 43, 31, 44, 45, 46, 58, 57, 32, 33, 24, 27, 39, 28, 30, 55, 25, 53,
    29, 52,
];

/// The keycode of a key found by its place: digits, F1 to F24 and the key
/// left of 1 (evdev codes plus 8).
fn by_place(vk: u8) -> Option<u8> {
    match vk {
        BACKTICK => Some(49),
        b'0' => Some(19),
        b'1'..=b'9' => vk.checked_sub(b'1')?.checked_add(10),
        F1..=0x79 => vk.checked_sub(F1)?.checked_add(67),
        0x7A => Some(95),
        0x7B => Some(96),
        0x7C..=0x87 => vk.checked_sub(0x7C)?.checked_add(191),
        _ => None,
    }
}

/// The keycodes per key under one layout. `symbols` are the keysyms of
/// every keycode from `first` on, `per_code` each.
fn keycodes(first: u8, per_code: u8, symbols: &[u32]) -> HashMap<u8, Vec<u8>> {
    let mut by_symbol: HashMap<u32, Vec<u8>> = HashMap::new();
    for (code, syms) in (first..=u8::MAX).zip(symbols.chunks(usize::from(per_code.max(1)))) {
        // The plain and the shifted meaning of the first group.
        for s in syms.iter().take(2) {
            let codes = by_symbol.entry(*s).or_default();
            if !codes.contains(&code) {
                codes.push(code);
            }
        }
    }
    let mut out: HashMap<u8, Vec<u8>> = HashMap::new();
    for (vk, wanted) in KEYSYMS {
        let codes = wanted.iter().filter_map(|s| by_symbol.get(s)).flatten();
        out.insert(*vk, codes.copied().collect());
    }
    for (vk, place) in (b'A'..=b'Z').zip(LETTERS_BY_PLACE) {
        let codes = by_symbol
            .get(&u32::from(vk.to_ascii_lowercase()))
            .cloned()
            .unwrap_or_else(|| vec![place]);
        out.insert(vk, codes);
    }
    for vk in 0..=u8::MAX {
        if let Some(code) = by_place(vk) {
            out.insert(vk, vec![code]);
        }
    }
    out
}

fn bit(bytes: &[u8], n: u8) -> bool {
    bytes
        .get(usize::from(n / 8))
        .is_some_and(|b| b & (1 << (n % 8)) != 0)
}

fn button(mask: &[u32], n: usize) -> bool {
    mask.get(n / 32).is_some_and(|w| w & (1 << (n % 32)) != 0)
}

pub(super) struct Keyboard {
    conn: RustConnection,
    root: Window,
    codes: HashMap<u8, Vec<u8>>,
    /// The server speaks XInput2.
    side_buttons: bool,
}

impl Keyboard {
    /// `None` when no X display is reachable.
    pub(super) fn open() -> Option<Self> {
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots.get(screen)?.root;
        let side_buttons = conn
            .xinput_xi_query_version(2, 0)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|v| v.major_version >= 2);
        // The server picks a client's pointer on its first pointer request.
        let _ = conn.query_pointer(root).ok()?.reply().ok()?;
        let mut this = Self {
            conn,
            root,
            codes: HashMap::new(),
            side_buttons,
        };
        this.load_layout()?;
        Some(this)
    }

    fn load_layout(&mut self) -> Option<()> {
        let (min, max) = {
            let setup = self.conn.setup();
            (setup.min_keycode, setup.max_keycode)
        };
        let count = max.checked_sub(min)?.checked_add(1)?;
        let map = self
            .conn
            .get_keyboard_mapping(min, count)
            .ok()?
            .reply()
            .ok()?;
        self.codes = keycodes(min, map.keysyms_per_keycode, &map.keysyms);
        Some(())
    }

    /// Mouse 4 and Mouse 5.
    fn side_buttons(&self) -> Option<(bool, bool)> {
        let pointer = self
            .conn
            .xinput_xi_get_client_pointer(x11rb::NONE)
            .ok()?
            .reply()
            .ok()?;
        if pointer.deviceid == 0 {
            return None;
        }
        let state = self
            .conn
            .xinput_xi_query_pointer(self.root, pointer.deviceid)
            .ok()?
            .reply()
            .ok()?;
        Some((
            button(&state.buttons, BUTTON_BACK),
            button(&state.buttons, BUTTON_FORWARD),
        ))
    }
}

impl super::poll::Keyboard for Keyboard {
    fn down(&mut self, keys: &[KeyCode]) -> Option<Vec<KeyCode>> {
        // Every client hears of a changed layout.
        let mut changed = false;
        while let Some(event) = self.conn.poll_for_event().ok()? {
            changed |= matches!(event, Event::MappingNotify(_));
        }
        if changed {
            self.load_layout()?;
        }
        let map = self.conn.query_keymap().ok()?.reply().ok()?.keys;
        let mouse = |k: &KeyCode| matches!(k.0, MOUSE_4 | MOUSE_5);
        let (back, forward) = if self.side_buttons && keys.iter().any(mouse) {
            // A pointer unplugged this moment reads as not pressed.
            self.side_buttons().unwrap_or_default()
        } else {
            (false, false)
        };
        Some(
            keys.iter()
                .copied()
                .filter(|k| match k.0 {
                    MOUSE_4 => back,
                    MOUSE_5 => forward,
                    vk => self
                        .codes
                        .get(&vk)
                        .is_some_and(|codes| codes.iter().any(|c| bit(&map, *c))),
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two keysyms per keycode, from keycode 8 on.
    fn layout(keys: &[(u8, u32, u32)]) -> HashMap<u8, Vec<u8>> {
        let mut symbols = vec![0_u32; 496];
        for (code, plain, shifted) in keys {
            let at = usize::from(*code - 8) * 2;
            symbols[at] = *plain;
            symbols[at + 1] = *shifted;
        }
        keycodes(8, 2, &symbols)
    }

    #[test]
    fn letters_follow_the_layout_and_digits_their_place() {
        // AZERTY: `q` where US has `a`, and `&` on the 1 key.
        let codes = layout(&[
            (24, u32::from(b'a'), u32::from(b'A')),
            (38, u32::from(b'q'), u32::from(b'Q')),
            (10, u32::from(b'&'), u32::from(b'1')),
        ]);
        assert_eq!(codes[&b'A'], [24]);
        assert_eq!(codes[&b'Q'], [38]);
        assert_eq!(codes[&b'1'], [10]);
        assert_eq!(codes[&b'0'], [19]);
    }

    #[test]
    fn a_layout_without_latin_letters_uses_their_place() {
        // Cyrillic `ef` on the A key.
        let codes = layout(&[(38, 0x06c6, 0x06e6)]);
        assert_eq!(codes[&b'A'], [38]);
        assert_eq!(codes[&b'M'], [58]);
    }

    #[test]
    fn both_sides_of_a_modifier_count() {
        let codes = layout(&[(50, 0xffe1, 0), (62, 0xffe2, 0), (108, 0xfe03, 0)]);
        assert_eq!(codes[&SHIFT], [50, 62]);
        assert_eq!(codes[&ALT], [108]);
    }

    #[test]
    fn function_keys_are_found_by_place() {
        let at = |vk| by_place(vk);
        assert_eq!(
            [at(0x70), at(0x79), at(0x7A), at(0x7B), at(0x7C), at(0x87)],
            [Some(67), Some(76), Some(95), Some(96), Some(191), Some(202)]
        );
        assert_eq!(at(0x20), None);
    }

    #[test]
    fn button_masks_are_read_by_number() {
        assert!(button(&[1 << 8], BUTTON_BACK));
        assert!(!button(&[1 << 8], BUTTON_FORWARD));
        assert!(!button(&[], BUTTON_BACK));
    }
}
