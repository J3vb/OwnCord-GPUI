//! The menu of pages: who is signed in, the pages in their groups and what
//! stands under them.

use gpui::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use owncord_services::{Spot, member_picture};
use owncord_ui::kit::icon;
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Avatar, Key, Text, Theme, UserText};
use owncord_viewmodel::{SettingsGroup, SettingsTab};

use super::{SettingsWindow, tab_row};
use crate::narrow::narrow;
use crate::pages::{tab_icon, tab_label};

impl SettingsWindow {
    /// The user signed in, with the way to their profile.
    pub(crate) fn who(&self, cx: &mut Context<Self>) -> Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let m = self.models.read(cx);
        let name = m
            .servers
            .read(cx)
            .active()
            .and_then(|e| m.own_name(e, cx))
            .map(|n| SharedString::from(n.to_string()))
            .unwrap_or_default();
        let picture = m
            .servers
            .read(cx)
            .active()
            .and_then(|e| e.session.zip(e.user))
            .and_then(|(s, user)| member_picture(m, s, user, Spot("settings-user", 0), cx));
        let signed_in = self.active_session_id(cx).is_some();
        div()
            .flex()
            .items_center()
            .gap(px(9.))
            .px(px(8.))
            .pt(px(6.))
            .pb(px(10.))
            .child(Avatar::new(name.clone(), px(32.)).picture(picture))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(c.header_primary)
                            .child(UserText::new(name).0),
                    )
                    .when(signed_in, |d| {
                        d.child(
                            owncord_ui::pressable(div().id("settings-edit-profile"), cx)
                                .debug_selector(|| "settings-edit-profile".into())
                                .cursor_pointer()
                                .text_size(t.text.xs)
                                .text_color(c.accent_text)
                                .hover(|s| s.underline())
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.pick(SettingsTab::Account, window, cx);
                                    // Not when a question kept the old page.
                                    if this.shown_tab(cx) == Some(SettingsTab::Account) {
                                        this.profile.update(cx, |p, cx| p.open_editor(window, cx));
                                    }
                                }))
                                .child(Text::new(Key::SettingsEditProfile).resolve()),
                        )
                    }),
            )
    }

    /// The heading of `group` and a row for each of its pages in `tabs`; none
    /// of it without one. Drawn between the `begin` and `end` of `tab_rows`.
    pub(crate) fn group_rows(
        &self,
        group: SettingsGroup,
        tabs: &[SettingsTab],
        active: SettingsTab,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let heading = match group {
            SettingsGroup::User => Key::SettingsUserHeading,
            SettingsGroup::App => Key::SettingsAppHeading,
        };
        let height = px(if narrow(cx) { 32. } else { 28. });
        let mut items: Vec<AnyElement> = Vec::new();
        for tab in tabs.iter().copied().filter(|x| x.group() == group) {
            if items.is_empty() {
                items.push(
                    div()
                        .px(px(8.))
                        .pt(px(10.))
                        .pb(px(5.))
                        .text_size(t.text.xxs)
                        .font_weight(FontWeight::BOLD)
                        .text_color(c.text_muted)
                        .child(Text::new(heading).resolve().to_uppercase())
                        .into_any_element(),
                );
            }
            let on = tab == active;
            let id = tab_row(tab);
            let row = self.tab_rows.row(id.clone(), cx);
            items.push(
                row.on(div().id(id), cx)
                    .debug_selector(move || format!("settings-tab-{}", tab.id()))
                    .min_h(height)
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(t.radius.sm)
                    .cursor_pointer()
                    .text_size(t.text.sm)
                    .text_color(if on { c.header_primary } else { c.text_muted })
                    .when(on, |d| {
                        d.bg(c.bg_active)
                            .font_weight(FontWeight::SEMIBOLD)
                            .border_l(px(3.))
                            .border_color(c.accent_text)
                    })
                    .when(!on, |d| {
                        d.hover(move |s| s.bg(c.bg_hover).text_color(c.text_normal))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.pick(tab, window, cx)))
                    .child(icon(tab_icon(tab)).size(px(18.)).text_color(if on {
                        c.accent_text
                    } else {
                        c.text_muted
                    }))
                    .child(Text::new(tab_label(tab)).resolve())
                    .into_any_element(),
            );
        }
        items
    }

    /// What the nav says when the search leaves no page.
    pub(crate) fn no_match(cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        div()
            .debug_selector(|| "settings-no-match".into())
            .p(px(8.))
            .text_size(t.text.sm)
            .text_color(t.colors.text_muted)
            .child(Text::new(Key::SettingsNoMatch).resolve())
            .into_any_element()
    }

    /// What stands under the pages: Log out and the version.
    pub(crate) fn menu_foot(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let line = div().my(px(8.)).h(px(1.)).bg(c.border).into_any_element();
        let log_out = self.active_session_id(cx).map(|_| {
            owncord_ui::pressable(div().id("settings-log-out"), cx)
                .debug_selector(|| "settings-log-out".into())
                .min_h(px(28.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(t.radius.sm)
                .cursor_pointer()
                .text_size(t.text.sm)
                .text_color(c.text_danger)
                .hover(move |s| s.bg(c.bg_hover))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.fold_menu(window, cx);
                    this.confirm_log_out(window, cx);
                }))
                .child(Text::new(Key::LogOut).resolve())
                .into_any_element()
        });
        let version = div()
            .px(px(8.))
            .pt(px(6.))
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .child(
                Text::new(Key::SettingsVersion)
                    .arg("version", self.actions.version())
                    .resolve(),
            )
            .into_any_element();
        std::iter::once(line)
            .chain(log_out)
            .chain([version])
            .collect()
    }

    pub(super) fn nav(
        &self,
        active: SettingsTab,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let c = Theme::of(cx).colors;
        let tabs = self.visible_tabs(cx);
        self.tab_rows.begin();
        let mut items = self.group_rows(SettingsGroup::User, &tabs, active, cx);
        items.extend(self.group_rows(SettingsGroup::App, &tabs, active, cx));
        self.tab_rows.end(Some(&tab_row(active)));
        if tabs.is_empty() {
            items.push(Self::no_match(cx));
        }
        div()
            .w(px(224.))
            .flex_none()
            .flex()
            .flex_col()
            .px(px(8.))
            .py(px(10.))
            .border_r_1()
            .border_color(c.border)
            .child(self.who(cx).mb(px(8.)).border_b_1().border_color(c.border))
            .child(
                div()
                    .id("settings-nav-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .on_key_down(cx.listener(Self::nav_key))
                    .children(items)
                    .with_bar_of(self.tab_rows.scroll(), Bar::List),
            )
            .children(self.menu_foot(cx))
    }
}
