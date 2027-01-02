//! The switches of the app itself.

use super::*;

pub(super) fn app() -> [SettingDef; 8] {
    let switch = |key, on, keywords| {
        let on = SettingValue::Bool(on);
        def(key, SettingGroup::App, SettingKind::Bool, on, keywords)
    };
    [
        switch(
            SERVER_DISCOVERY,
            true,
            &["discover", "public", "browse", "find"],
        ),
        switch(CLOSE_TO_TRAY, true, &["minimize", "quit", "background"]),
        switch(
            START_MINIMIZED,
            false,
            &["hidden", "startup", "login", "background"],
        ),
        switch(
            UPDATE_CHECKS,
            true,
            &["update", "upgrade", "version", "github"],
        ),
        switch(DEVELOPER_MODE, false, &["copy id", "debug"]),
        switch(
            STREAMER_MODE,
            false,
            &["stream", "hide", "privacy", "address"],
        ),
        switch(
            STREAMER_ON_SHARE,
            true,
            &["stream", "screen share", "automatic"],
        ),
        switch(
            STREAMER_ON_OBS,
            true,
            &["stream", "streamlabs", "xsplit", "record", "automatic"],
        ),
    ]
}
