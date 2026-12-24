//! The border of a box with a badge or a button over its corner.

use gpui::{Div, Hsla, Pixels, Styled as _, div};

/// A thin border as the first child of a box. GPUI draws a box's own border
/// over what the box holds, so it would cut through a badge on its corner.
pub fn edge(color: Hsla, radius: Pixels) -> Div {
    div()
        .absolute()
        .inset_0()
        .border_1()
        .border_color(color)
        .rounded(radius)
}
