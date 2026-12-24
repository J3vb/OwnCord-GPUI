//! The viewer's bar: whose picture it is, what it is and the buttons.

use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, RenderImage, Styled as _, WeakEntity, div, prelude::FluentBuilder as _, px,
};
use owncord_client::images::ImageState;
use owncord_services::downloads::{Download, Downloads, failure_text};
use owncord_ui::Avatar;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText};
use owncord_viewmodel::files::size_text;
use owncord_viewmodel::image_view::ZoomPan;

use super::{
    CopyAction, IMAGE_CLIPBOARD, ImageViewer, Item, TOP, Target, copy_action, not_beside, tool,
};
use crate::views::pictures;

impl ImageViewer {
    pub(super) fn top_bar(
        &self,
        item: &Item,
        dims: Option<(u32, u32)>,
        has_picture: bool,
        large: &ImageState<Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let me = cx.entity().downgrade();
        let save_failed = match Downloads::state(self.session, item.id(), cx) {
            Some(Download::Failed(why)) => Some(failure_text(why)),
            _ => None,
        };
        let full_failed = has_picture && matches!(large, ImageState::Failed(_));
        let retry_helps =
            !matches!(*large, ImageState::Failed(f) if pictures::never_shows(f).is_some());
        // What a narrow window has no room for is cut off before Close.
        let tools = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .children(self.whose(item, dims, cx))
            .children(save_failed.map(|why| {
                div()
                    .debug_selector(|| "image-viewer-save-failed".into())
                    .min_w_0()
                    .truncate()
                    .text_size(t.text.xs)
                    .text_color(c.text_danger)
                    .child(why.resolve())
            }))
            .children(full_failed.then(|| self.full_failed(item, retry_helps, cx)))
            .children(self.zoom_tools(&me, cx))
            .child(div().mx(t.space.s1).w(px(1.)).h(px(24.)).bg(c.border))
            .children(self.file_buttons(item, has_picture, &me, cx));
        not_beside(div())
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(TOP))
            .px(t.space.s4)
            .flex()
            .items_center()
            .gap(t.space.s2)
            .bg(c.bg_tertiary)
            .child(tools)
            .child(tool(
                "image-viewer-close",
                IconName::X,
                Text::new(Key::Close),
                true,
                &me,
                |v, window, cx| v.close(window, cx),
            ))
    }

    /// The author's picture, then their name over what the file is.
    fn whose(&self, item: &Item, dims: Option<(u32, u32)>, cx: &App) -> [AnyElement; 2] {
        let t = *Theme::of(cx);
        let c = t.colors;
        let mut meta = vec![item.name()];
        let attachment = item.attachment.clone();
        if let Some(a) = &attachment {
            meta.push(size_text(a.size));
        }
        if let Some((w, h)) = dims {
            meta.push(
                Text::new(Key::ViewerDimensions)
                    .arg("width", w.to_string())
                    .arg("height", h.to_string())
                    .resolve()
                    .to_string(),
            );
        }
        let author = UserText::new(self.author.to_string()).0;
        let avatar = Avatar::new(author.clone(), px(32.)).picture(self.picture.clone());
        let names = div()
            .flex_1()
            .min_w_0()
            .ml(t.space.s1)
            .flex()
            .flex_col()
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .text_color(c.header_primary)
                    .child(author),
            )
            .child(
                div()
                    .debug_selector(|| "image-viewer-meta".into())
                    .truncate()
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(UserText::new(meta.join(" \u{b7} ")).0),
            );
        [avatar.into_any_element(), names.into_any_element()]
    }

    /// Says that the window's decode failed while a smaller one shows.
    fn full_failed(&self, item: &Item, retry_helps: bool, cx: &App) -> Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let (item, session, large) = (item.clone(), self.session, self.large);
        div()
            .debug_selector(|| "image-viewer-full-failed".into())
            .min_w_0()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .text_size(t.text.xs)
            .text_color(c.text_muted)
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(Text::new(Key::ViewerFullFailed).resolve()),
            )
            .when(retry_helps, |d| {
                d.child(
                    div().debug_selector(|| "image-viewer-retry".into()).child(
                        Button::new(
                            "image-viewer-retry",
                            ButtonKind::Secondary,
                            Text::new(Key::RetryImage),
                        )
                        .small()
                        .on_click(move |_, cx| item.retry(session, large, cx)),
                    ),
                )
            })
    }

    /// Zoom out, the percent, zoom in and fit.
    fn zoom_tools(&self, me: &WeakEntity<Self>, cx: &App) -> [Div; 4] {
        let t = *Theme::of(cx);
        let percent = div()
            .debug_selector(|| "image-viewer-zoom".into())
            .min_w(px(48.))
            .flex()
            .justify_center()
            .text_size(t.text.sm)
            .child(
                Text::new(Key::ViewerZoom)
                    .arg("percent", self.view.percent().to_string())
                    .resolve(),
            );
        [
            tool(
                "image-viewer-zoom-out",
                IconName::ZoomOut,
                Text::new(Key::ViewerZoomOut),
                self.view.can_zoom_out(),
                me,
                |v, _, cx| v.zoom(ZoomPan::zoom_out, cx),
            ),
            percent,
            tool(
                "image-viewer-zoom-in",
                IconName::ZoomIn,
                Text::new(Key::ViewerZoomIn),
                self.view.can_zoom_in(),
                me,
                |v, _, cx| v.zoom(ZoomPan::zoom_in, cx),
            ),
            tool(
                "image-viewer-fit",
                IconName::Maximize,
                Text::new(Key::ViewerFit),
                true,
                me,
                |v, _, cx| v.zoom(ZoomPan::fit, cx),
            ),
        ]
    }

    /// Copy, save and, for a link, open the original.
    fn file_buttons(
        &self,
        item: &Item,
        has_picture: bool,
        me: &WeakEntity<Self>,
        cx: &App,
    ) -> impl Iterator<Item = Div> + use<> {
        let session = self.session;
        let download = Downloads::state(session, item.id(), cx);
        let saving = matches!(download, Some(Download::Running { .. }));
        let copy = copy_action(IMAGE_CLIPBOARD, &item.target).map(|action| {
            let label = match action {
                CopyAction::Image => Key::ViewerCopy,
                CopyAction::Link(_) => Key::ViewerCopyLink,
            };
            let enabled = action != CopyAction::Image || has_picture;
            tool(
                "image-viewer-copy",
                IconName::Copy,
                Text::new(label),
                enabled,
                me,
                |v, _, cx| v.copy(cx),
            )
        });
        let on_save = item.clone();
        let save = div().debug_selector(|| "image-viewer-save".into()).child(
            Button::icon(
                "image-viewer-save",
                IconName::Download,
                Text::new(Key::ViewerSave),
            )
            .loading(saving)
            .on_click(move |_, cx| on_save.save(session, cx)),
        );
        let open = match &item.target {
            Target::External(url) => {
                let url = Arc::clone(url);
                Some(
                    div().debug_selector(|| "image-viewer-open".into()).child(
                        Button::icon(
                            "image-viewer-open",
                            IconName::ExternalLink,
                            Text::new(Key::ViewerOpen),
                        )
                        .on_click(move |_, cx| cx.open_url(&url)),
                    ),
                )
            }
            Target::Attachment(_) => None,
        };
        copy.into_iter().chain([save]).chain(open)
    }
}
