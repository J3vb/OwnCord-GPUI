//! The colour palettes of the built-in themes.
//!
//! Values ported from J3vb/OwnCord (AGPL-3.0):
//! `Client/src/lib/prefs/themes.ts` (`THEMES`, the per-theme inline
//! overrides), `Client/src/styles/tokens.css` (the `:root` defaults every
//! theme inherits, and `body.theme-light`), `theme-gunmetal.css` and
//! `theme-neon-glow.css`. Each palette starts from the dark defaults and
//! overrides what its theme sets, as the browser cascade does. Accent tokens
//! are hard-coded with the inputs that `deriveAccentTokens` in
//! `Client/src/lib/text/colorContrast.ts` turns into them.

use super::{Colors, c, ca};

/// The `tokens.css` `:root` defaults, which are also `THEMES.dark`.
pub(super) fn dark() -> Colors {
    Colors {
        bg_primary: c(0x313338),
        bg_secondary: c(0x2b2d31),
        bg_tertiary: c(0x1e1f22),
        bg_input: c(0x383a40),
        bg_hover: c(0x35373c),
        bg_active: c(0x404249),
        // rgba(0, 0, 0, 0.7)
        bg_overlay: ca(0x0000_00b3),
        // rgba(79, 84, 92, 0.16 / 0.24 / 0.32)
        modifier_hover: ca(0x4f54_5c29),
        modifier_active: ca(0x4f54_5c3d),
        modifier_selected: ca(0x4f54_5c52),
        border: c(0x3f4147),
        border_strong: c(0x4e5058),
        border_control: c(0x7a7f89),
        text_normal: c(0xdbdee1),
        text_muted: c(0xa9aeb6),
        // `tokens.css` has #80848e, which does not read as text.
        text_faint: c(0x989ca4),
        text_micro: c(0x6d6f78),
        header_primary: c(0xf2f3f5),
        header_secondary: c(0xb5bac1),
        channel_icon: c(0x80848e),
        text_link: c(0x4cc0ff),
        interactive_normal: c(0xb5bac1),
        interactive_hover: c(0xdbdee1),
        interactive_active: c(0xffffff),
        interactive_muted: c(0x4e5058),
        // Accent #5865f2; hover and active are the fixed `tokens.css` values.
        accent: c(0x5865f2),
        accent_hover: c(0x4752c4),
        accent_active: c(0x3c45a5),
        on_accent: c(0xffffff),
        accent_text: c(0xa3aaf8),
        focus_ring: c(0xa3aaf8),
        on_fill: c(0xffffff),
        green: c(0x23a55a),
        yellow: c(0xf0b232),
        red: c(0xf23f43),
        success_fill: c(0x1a7f45),
        danger_fill: c(0xd0302f),
        danger_fill_hover: c(0xb3272a),
        text_positive: c(0x62c28c),
        text_warning: c(0xf2b84b),
        text_danger: c(0xff9a9c),
        scrollbar_thumb: c(0x7a7f89),
    }
}

/// `THEMES["neon-glow"]` plus `body.theme-neon-glow`.
pub(super) fn neon_glow() -> Colors {
    Colors {
        bg_primary: c(0x17181b),
        bg_secondary: c(0x111214),
        bg_tertiary: c(0x0b0c0e),
        bg_input: c(0x222328),
        bg_hover: c(0x1d1e22),
        bg_active: c(0x27282d),
        // rgba(0, 200, 255, 0.08 / 0.15)
        border: ca(0x00c8_ff14),
        border_strong: ca(0x00c8_ff26),
        border_control: c(0x5f6773),
        scrollbar_thumb: c(0x5f6773),
        text_normal: c(0xdfe2e6),
        text_muted: c(0xa3a9b2),
        text_faint: c(0x80848e),
        header_primary: c(0xf4f5f7),
        // `--text-link` is `var(--accent-text)`.
        text_link: c(0x2fd0ff),
        // Accent #00c8ff: black text (it contrasts more than white);
        // hover = mix(accent, white, 0.15) = #26d0ff, active =
        // mix(accent, white, 0.3) = #4dd9ff. Text and focus ring #2fd0ff are
        // pinned by `theme-neon-glow.css`.
        accent: c(0x00c8ff),
        accent_hover: c(0x26d0ff),
        accent_active: c(0x4dd9ff),
        on_accent: c(0x000000),
        accent_text: c(0x2fd0ff),
        focus_ring: c(0x2fd0ff),
        text_positive: c(0x5cc389),
        text_warning: c(0xf2b84b),
        text_danger: c(0xff8f92),
        ..dark()
    }
}

/// `THEMES.midnight`: navy surfaces; the accent is the dark theme's.
pub(super) fn midnight() -> Colors {
    Colors {
        bg_primary: c(0x1a1a2e),
        bg_secondary: c(0x16213e),
        bg_tertiary: c(0x0f1a38),
        bg_input: c(0x232845),
        text_normal: c(0xe2e4ef),
        text_muted: c(0xa9b0c8),
        text_faint: c(0x858993),
        header_primary: c(0xf4f5fa),
        text_link: c(0x5cc8ff),
        border_control: c(0x6a7194),
        scrollbar_thumb: c(0x6a7194),
        ..dark()
    }
}

/// `THEMES.gunmetal` plus `body.theme-gunmetal`.
pub(super) fn gunmetal() -> Colors {
    Colors {
        bg_primary: c(0x181d24),
        bg_secondary: c(0x12161b),
        bg_tertiary: c(0x0c0f13),
        bg_input: c(0x202731),
        bg_hover: c(0x202731),
        bg_active: c(0x29313c),
        // rgba(0, 0, 0, 0.7)
        bg_overlay: ca(0x0000_00b3),
        // rgba(76, 89, 107, 0.16 / 0.24 / 0.32)
        modifier_hover: ca(0x4c59_6b29),
        modifier_active: ca(0x4c59_6b3d),
        modifier_selected: ca(0x4c59_6b52),
        border: c(0x29313c),
        border_strong: c(0x343e4b),
        border_control: c(0x6b7787),
        text_normal: c(0xdbe1e8),
        text_muted: c(0x96a2b1),
        text_faint: c(0x7d8898),
        text_micro: c(0x6f7a8a),
        header_primary: c(0xf1f4f7),
        header_secondary: c(0xb4bec9),
        channel_icon: c(0x8b97a7),
        text_link: c(0x6cc4ff),
        interactive_normal: c(0xb4bec9),
        interactive_hover: c(0xdbe1e8),
        interactive_active: c(0xffffff),
        interactive_muted: c(0x3e4a58),
        accent: c(0xff7a45),
        accent_hover: c(0xff8e61),
        accent_active: c(0xffa27d),
        on_accent: c(0x000000),
        accent_text: c(0xff7a45),
        focus_ring: c(0xff7a45),
        on_fill: c(0xffffff),
        green: c(0x23a55a),
        yellow: c(0xf0b232),
        red: c(0xf23f43),
        success_fill: c(0x1a7f45),
        danger_fill: c(0xd0302f),
        danger_fill_hover: c(0xb3272a),
        text_positive: c(0x62c28c),
        text_warning: c(0xf2b84b),
        text_danger: c(0xff9a9c),
        scrollbar_thumb: c(0x6b7787),
    }
}

/// `THEMES.light` plus `body.theme-light`.
pub(super) fn light() -> Colors {
    Colors {
        bg_primary: c(0xffffff),
        bg_secondary: c(0xf2f3f5),
        bg_tertiary: c(0xe3e5e8),
        bg_input: c(0xebedef),
        bg_hover: c(0xe8e9ed),
        bg_active: c(0xdcdfe4),
        // rgba(0, 0, 0, 0.06 / 0.08 / 0.1)
        modifier_hover: ca(0x0000_000f),
        modifier_active: ca(0x0000_0014),
        modifier_selected: ca(0x0000_001a),
        border: c(0xe3e5e8),
        border_strong: c(0xcbccd1),
        border_control: c(0x7d838d),
        text_normal: c(0x2a2c31),
        text_muted: c(0x51545c),
        // `tokens.css` has #747f8d, which does not read as text.
        text_faint: c(0x5e6773),
        text_micro: c(0x949ba4),
        header_primary: c(0x060607),
        header_secondary: c(0x4e5058),
        channel_icon: c(0x6d6f78),
        text_link: c(0x00658f),
        interactive_normal: c(0x4e5058),
        interactive_hover: c(0x23272a),
        interactive_active: c(0x000000),
        interactive_muted: c(0xc7ccd1),
        // Accent #4f5bd5 from `body.theme-light`; white text on it is
        // 5.54:1, so `--on-accent` keeps the `tokens.css` white.
        accent: c(0x4f5bd5),
        accent_hover: c(0x4150c4),
        accent_active: c(0x3740a8),
        accent_text: c(0x4150c4),
        focus_ring: c(0x4752c4),
        success_fill: c(0x1a7f45),
        danger_fill: c(0xc62828),
        danger_fill_hover: c(0xa61f1f),
        text_positive: c(0x17703f),
        text_warning: c(0x7a5500),
        text_danger: c(0xb3261e),
        scrollbar_thumb: c(0x7d838d),
        ..dark()
    }
}
