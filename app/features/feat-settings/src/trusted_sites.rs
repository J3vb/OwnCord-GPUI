//! Text & images, "Trusted sites" (UI-141, D-493): the sites whose links
//! open without asking, each with a way back. A site gets here from the
//! question a link asks before it opens.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    SharedString, Styled as _, Window, div, px,
};
use owncord_client::link::display_domain;
use owncord_ui::kit::{Button, ButtonKind};
use owncord_ui::text::UserText;
use owncord_ui::{Key, Text, Theme};

use crate::keyed_rows::KeyedRows;
use crate::pages::{Setting, section};
use crate::search::marked;
use crate::window::SettingsWindow;

/// The section, for the search.
pub(crate) const SITES: Setting = Setting::noted("", Key::TrustedSites, Key::TrustedSitesDesc);

/// The section.
pub(crate) struct TrustedSitesList(KeyedRows);

impl TrustedSitesList {
    pub(crate) fn new(cx: &Context<Self>) -> Self {
        Self(KeyedRows::new(cx))
    }
}

impl SettingsWindow {
    /// The trusted site whose Remove has the focus.
    #[must_use]
    pub fn focused_site(&self, window: &Window, cx: &App) -> Option<Arc<str>> {
        self.trusted_sites.read(cx).0.focused(window)
    }
}

impl Render for TrustedSitesList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sites = owncord_services::trusted_sites(cx).list();
        self.0.sync(sites, window, cx);
        let t = *Theme::of(cx);
        let c = t.colors;
        let line = || div().flex_1().min_w_0().text_size(t.text.sm);
        let row = || div().min_h(px(42.)).py(px(6.)).flex().items_center();
        let me = cx.entity().downgrade();
        let sites = self.0.rows().iter().map(|(site, focus)| {
            let id = format!("trusted-site-{site}");
            let (me, host) = (me.clone(), Arc::clone(site));
            let button = Button::new(
                SharedString::from(id.clone()),
                ButtonKind::Secondary,
                Text::new(Key::TrustedSitesRemove),
            )
            .small()
            .track_focus(focus)
            .on_click(move |_, cx| {
                owncord_services::trusted_sites(cx).forget(&host);
                me.update(cx, |_, cx| cx.notify()).ok();
            });
            row()
                .gap(t.space.s3)
                .child(
                    line()
                        .truncate()
                        .text_color(c.text_normal)
                        .child(UserText::new(display_domain(site)).0),
                )
                .child(div().debug_selector(move || id.clone()).child(button))
                .into_any_element()
        });
        let note = |text: AnyElement| {
            row()
                .child(line().text_color(c.text_muted).child(text))
                .into_any_element()
        };
        let what = Text::new(Key::TrustedSitesDesc).resolve();
        let what = note(marked(what, cx).into_any_element());
        let none = self.0.rows().is_empty().then(|| {
            let none = Text::new(Key::TrustedSitesEmpty).resolve();
            note(none.into_any_element())
        });
        div().track_focus(self.0.list()).child(section(
            Key::TrustedSites,
            std::iter::once(what).chain(none).chain(sites),
            cx,
        ))
    }
}
