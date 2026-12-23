//! The Streamer mode page: the user's own switch with what is on now, and
//! what turns it on by itself. As the current client's tab (J3vb/OwnCord
//! `Client/src/features/settings/StreamerModeTab.ts`); `owncord-app`'s
//! `streamer` follows the switches.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Window, div, px,
};
use owncord_client::settings::registry;
use owncord_client::streamer::SEES_PROGRAMS;
use owncord_ui::{Key, Text, Theme, streamer};

use crate::pages::{Setting, section};
use crate::window::SettingsWindow;

const MODE: Setting = Setting::noted(
    registry::STREAMER_MODE,
    Key::StreamerMode,
    Key::StreamerModeDesc,
);
const ON_SHARE: Setting = Setting::noted(
    registry::STREAMER_ON_SHARE,
    Key::StreamerOnShare,
    Key::StreamerOnShareDesc,
);
const ON_OBS: Setting = Setting::noted(
    registry::STREAMER_ON_OBS,
    Key::StreamerOnObs,
    Key::StreamerOnObsDesc,
);

/// The page's rows, for the search. Where other programs cannot be seen
/// there is no OBS row.
pub const SETTINGS: &[Setting] = if SEES_PROGRAMS {
    &[MODE, ON_SHARE, ON_OBS]
} else {
    &[MODE, ON_SHARE]
};

pub(crate) fn page(
    view: &SettingsWindow,
    window: &Window,
    cx: &mut Context<SettingsWindow>,
) -> Vec<AnyElement> {
    let mut rows = SETTINGS
        .iter()
        .map(|setting| setting.row(view.switch(setting.key, window, cx), cx))
        .collect::<Vec<_>>()
        .into_iter();
    let mut main: Vec<AnyElement> = rows.by_ref().take(1).collect();
    let (now, name) = if !streamer::on(cx) {
        (Key::StreamerIsOff, "streamer-off")
    } else if view.actions.store().bool(registry::STREAMER_MODE) {
        (Key::StreamerIsOn, "streamer-on")
    } else {
        (Key::StreamerIsAuto, "streamer-auto")
    };
    let t = Theme::of(cx);
    main.push(
        div()
            .debug_selector(move || name.into())
            .py(px(8.))
            .text_size(t.text.xs)
            .text_color(t.colors.text_muted)
            .child(Text::new(now).resolve())
            .into_any_element(),
    );
    vec![
        section(Key::StreamerMode, main, cx),
        section(Key::StreamerAuto, rows, cx),
    ]
}
