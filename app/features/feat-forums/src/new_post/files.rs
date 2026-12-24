//! The files of the post: the button that picks them, pasting, and the chip
//! of each.

use std::path::PathBuf;

use gpui::{
    AnyElement, App, ClipboardItem, Context, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, SharedString, Styled as _, Window, div, px,
};
use owncord_client::types::UploadPolicy;
use owncord_client::uploads::{UploadFile, UploadItem, UploadState, are_files, plain_name};
use owncord_services::attach::{Pasted, add_files, failure_text, pasted, picture_file};
use owncord_services::uploads::{UploadDesk, files_at};
use owncord_ui::dialog::error_line;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText};

use super::{NewPostDialog, Part};

impl NewPostDialog {
    fn policy(&self, cx: &App) -> UploadPolicy {
        self.models.read(cx).policies(self.session).upload.clone()
    }

    /// Why no file may go with the post now, in the words of the message box.
    pub(super) fn attach_refused(&self, cx: &App) -> Option<Key> {
        if self.policy(cx).max_upload_bytes == 0 {
            Some(Key::AttachServerDisabled)
        } else if self.channel(cx).and_then(|c| c.can_attach) == Some(false) {
            Some(Key::AttachNotAllowed)
        } else {
            None
        }
    }

    fn can_attach(&self, cx: &App) -> bool {
        UploadDesk::get(cx).is_some() && self.attach_refused(cx).is_none()
    }

    pub(super) fn files(&self, cx: &App) -> Vec<UploadItem> {
        UploadDesk::get(cx).map_or_else(Vec::new, |desk| desk.actions.draft(self.at()))
    }

    fn take(&self, files: Vec<UploadFile>, cx: &mut Context<Self>) {
        let can_attach = self.channel(cx).and_then(|c| c.can_attach);
        let policy = self.policy(cx);
        add_files(self.at(), files, &policy, can_attach, cx);
    }

    fn pick_files(&self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let paths = match chosen.await {
                Ok(Ok(Some(paths))) => paths,
                // No picker on this system (a desktop without a file portal).
                Ok(Err(_)) => {
                    let text = Text::new(Key::AttachUnavailable);
                    return this.update(cx, |d, cx| {
                        d.error = Some((Part::Files, text));
                        cx.notify();
                    });
                }
                Ok(Ok(None)) | Err(_) => return Ok(()),
            };
            this.update(cx, |d, cx| d.take(files_at(paths), cx))
        })
        .detach();
    }

    /// Takes pasted files and pictures; `false` leaves the paste to the
    /// message.
    pub(super) fn paste(
        &self,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.sending || !self.can_attach(cx) {
            return false;
        }
        match pasted(item) {
            None => return false,
            Some(Pasted::Files(paths)) => self.take(files_at(paths), cx),
            Some(Pasted::Addresses(paths, text)) => self.paste_addresses(paths, text, window, cx),
            Some(Pasted::Picture(image)) => self.take(vec![picture_file(image)], cx),
        }
        true
    }

    fn paste_addresses(
        &self,
        paths: Vec<PathBuf>,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here =
            (cx.background_executor()).spawn(async move { are_files(&paths).then_some(paths) });
        cx.spawn_in(window, async move |this, cx| {
            let here = here.await;
            this.update_in(cx, |d, window, cx| match here {
                Some(paths) => d.take(files_at(paths), cx),
                None => d.message.insert(&text, window, cx),
            })
        })
        .detach();
    }

    fn file_chip(&self, file: &UploadItem, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let failed = match &file.state {
            UploadState::Failed(why) => Some(why),
            _ => None,
        };
        let state = match &file.state {
            UploadState::Done => None,
            UploadState::Failed(_) => Some(Key::ForumPostUploadFailed),
            UploadState::Waiting | UploadState::Uploading { .. } => Some(Key::ForumPostUploading),
        };
        let name = UserText::new(plain_name(&file.name).to_owned()).0;
        let (session, id) = (self.session, file.id);
        let selector = format!("new-post-file-{}", file.name);
        let retry = failed.filter(|why| why.can_retry()).map(|_| {
            Button::new(
                SharedString::from(format!("{selector}-retry")),
                ButtonKind::Ghost,
                Text::new(Key::UploadRetry),
            )
            .tiny()
            .on_click(move |_, cx| {
                if let Some(desk) = UploadDesk::get(cx) {
                    desk.actions.retry(session, id);
                }
            })
        });
        let remove = Button::icon(
            SharedString::from(format!("{selector}-remove")),
            IconName::X,
            Text::new(Key::ForumPostRemoveFile).arg("name", name.clone()),
        )
        .tiny()
        .disabled(self.sending)
        .on_click(move |_, cx| {
            if let Some(desk) = UploadDesk::get(cx) {
                desk.actions.remove(session, id);
            }
        });
        let remove_name = format!("{selector}-remove");
        div()
            .debug_selector(move || selector)
            .max_w_full()
            .min_w_0()
            .h(px(28.))
            .px(t.space.s2)
            .flex()
            .items_center()
            .gap(t.space.s1)
            .rounded(t.radius.sm)
            .border_1()
            .border_color(if failed.is_some() {
                c.text_danger
            } else {
                c.border
            })
            .text_size(t.text.sm)
            .child(
                icon(IconName::Paperclip)
                    .size(px(13.))
                    .text_color(c.text_muted),
            )
            .child(div().min_w_0().truncate().child(name))
            .children(state.map(|key| {
                div()
                    .flex_none()
                    .text_color(c.text_muted)
                    .child(Text::new(key).resolve())
            }))
            .children(retry)
            .child(div().debug_selector(move || remove_name).child(remove))
            .into_any_element()
    }

    /// The attach button, the files and why one did not go.
    pub(super) fn file_part(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let files = self.files(cx);
        let can_attach = self.can_attach(cx);
        if files.is_empty() && !can_attach {
            return None;
        }
        let t = *Theme::of(cx);
        let me = cx.entity().downgrade();
        let attach = can_attach.then(|| {
            div().debug_selector(|| "new-post-attach".into()).child(
                Button::new(
                    "new-post-attach",
                    ButtonKind::Secondary,
                    Text::new(Key::ForumPostAttach),
                )
                .leading_icon(IconName::Paperclip)
                .small()
                .disabled(self.sending)
                .on_click(move |_, cx| drop(me.update(cx, |d, cx| d.pick_files(cx)))),
            )
        });
        let notice = UploadDesk::get(cx).and_then(|d| d.board.read(cx).notice(self.at()).cloned());
        let policy = self.policy(cx);
        let failed = || {
            files.iter().find_map(|f| match &f.state {
                UploadState::Failed(why) => Some(failure_text(&f.name, why, &policy)),
                _ => None,
            })
        };
        let line = notice.or_else(failed);
        let chips: Vec<AnyElement> = files.iter().map(|f| self.file_chip(f, cx)).collect();
        Some(
            div()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.s2)
                        .children(attach)
                        .children(chips),
                )
                .children(line.map(|text| error_line(&t, "new-post-file-error", text)))
                .into_any_element(),
        )
    }
}
