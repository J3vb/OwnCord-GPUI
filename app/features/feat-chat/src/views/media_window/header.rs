//! What stands over the files: the title, the two tabs, and the search with
//! who posted them and the order, as the current client's
//! `ChannelMediaGallery.ts`.

use gpui::{
    App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use owncord_client::channel_media::{MediaKind, MediaOrder};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::tabs::TabLook;
use owncord_ui::{Button, ButtonKind, Key, LeftOut, MenuItem, Text, Theme, left_out};

use super::MediaWindow;

impl MediaWindow {
    /// The title with the channel, and the close button.
    pub(super) fn heading(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let tree = self.models.read(cx).shown_tree().read(cx);
        let channel = tree
            .channel(self.channel)
            .filter(|_| tree.session() == Some(self.session))
            .map(|c| Text::new(Key::ThreadIn).arg("channel", c.name.to_string()));
        let me = cx.weak_entity();
        let show = {
            let me = me.clone();
            move |window: &mut Window, cx: &mut App| {
                // Show goes: the keyboard stays in the panel, on Close.
                if window.last_input_was_keyboard() {
                    window.focus_next(cx);
                }
                drop(me.update(cx, Self::show_blocked));
            }
        };
        let left_out = left_out(LeftOut::Files, self.pages.left_out(), show, cx);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.space.s2)
            .px(t.space.s4)
            .py(px(12.))
            .child(icon(IconName::Image).text_color(c.text_muted))
            .child(
                div()
                    .text_size(t.text.lg)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(Text::new(Key::MediaTitle).resolve()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .children(channel.map(|n| n.resolve())),
            )
            .children(left_out)
            .child(
                div().debug_selector(|| "media-panel-close".into()).child(
                    Button::icon("media-close", IconName::X, Text::new(Key::MediaClose))
                        .small()
                        .on_click(move |_, cx| {
                            me.update(cx, |this, cx| this.close(cx)).ok();
                        }),
                ),
            )
    }

    /// The two kinds.
    pub(super) fn tabs(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let tab = |kind: MediaKind, id: &'static str, label: Key| {
            let on = self.pages.query().kind == kind;
            TabLook::Gallery
                .tab(id, Text::new(label), on, cx)
                .on_click(cx.listener(move |this, _, _, cx| this.set_kind(kind, cx)))
        };
        TabLook::Gallery
            .strip(cx)
            .flex_none()
            .child(tab(MediaKind::Media, "media-tab-media", Key::MediaTabMedia))
            .child(tab(MediaKind::Files, "media-tab-files", Key::MediaTabFiles))
    }

    /// The search over the names, who posted the files, and the order.
    pub(super) fn toolbar(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let me = cx.weak_entity();
        let search = div()
            .debug_selector(|| "media-search".into())
            .flex_1()
            .min_w_0()
            .h(px(30.))
            .flex()
            .items_center()
            .px(px(10.))
            .rounded(t.radius.sm)
            .border_1()
            .border_color(c.border)
            .bg(c.bg_input)
            .text_size(t.text.sm)
            .child(
                div()
                    .flex_1()
                    .child(self.search.render_plain("media-search-field".into())),
            );
        let orders = [
            (MediaOrder::Newest, Key::MediaNewest),
            (MediaOrder::Oldest, Key::MediaOldest),
        ];
        let label = match self.pages.query().order {
            MediaOrder::Newest => Key::MediaNewest,
            MediaOrder::Oldest => Key::MediaOldest,
        };
        let order = Button::new("media-order", ButtonKind::Secondary, Text::new(label))
            .small()
            .caret()
            .with_menu(
                orders
                    .map(|(order, label)| {
                        let me = me.clone();
                        MenuItem::new(Text::new(label), move |_, cx| {
                            me.update(cx, |this, cx| this.set_order(order, cx)).ok();
                        })
                    })
                    .into(),
            );
        let order = div().flex_none().child(order);
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(t.space.s4)
            .py(px(12.))
            .child(search)
            .child(div().flex_none().max_w(px(160.)).child(self.from.clone()))
            .child(order.debug_selector(|| "media-order".into()))
    }
}
