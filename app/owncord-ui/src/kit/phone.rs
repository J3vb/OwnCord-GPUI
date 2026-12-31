//! The application on an iPhone (D-715): gpui-kit brings no platform for it.

use gpui_platform_ios::{StatusBarContentStyle, ios};

pub fn application() -> gpui::Application {
    // The clock and the battery over our dark background.
    ios::set_status_bar_style(StatusBarContentStyle::Light);
    gpui::Application::with_platform(ios::current_platform(false))
}
