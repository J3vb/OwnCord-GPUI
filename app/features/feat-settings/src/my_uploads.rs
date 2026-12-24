//! My uploads (UI-42): what the user's files take on the active server and
//! a list of them, each with a way to remove it. The server decides what
//! can go; a removed file never comes back into the list, even from a page
//! that was asked for before.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, SharedString, Styled as _, StyledImage as _, Subscription, Task, Window,
    div, img, prelude::FluentBuilder as _, px, relative,
};
use owncord_client::downloads::shown_file_name;
use owncord_client::my_uploads::{
    StorageUsage, UploadQuery, UploadSort, UploadState, UploadedFile, UploadsApi, UploadsError,
};
use owncord_client::types::SessionId;
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{
    Button, ButtonKind, ConfirmDialog, FieldEvent, Key, OverlayHost, Text, TextField, Theme,
    UserText, file_icon,
};
use owncord_viewmodel::{ViewModels, files, media_layout, server_date};

use crate::SettingsActions;
use crate::pages::{Setting, section};
use crate::search::marked;

/// Quiet time after the last typed letter before the names are searched.
pub const SEARCH_DELAY: Duration = Duration::from_millis(300);

/// The bar warns from this part of the limit, in percent.
const WARN_PERCENT: u64 = 90;

/// The side of a row's picture, px.
const THUMB: f32 = 40.;

/// What the settings search finds on the page.
pub const SEARCH_LABELS: &[Setting] = &[
    Setting::new("", Key::UploadsHeading),
    Setting::new("", Key::UploadsIntro),
];

/// The page's state, for one session at a time.
pub struct UploadsPage {
    models: Entity<ViewModels>,
    actions: Rc<dyn SettingsActions>,
    overlay: Entity<OverlayHost>,
    session: Option<SessionId>,
    api: Option<Arc<dyn UploadsApi>>,
    usage: Option<StorageUsage>,
    /// Counts usage calls, so an older answer never replaces a newer one.
    usage_asked: u64,
    query: UploadQuery,
    /// The next page is asked with this; `None` after the last one.
    next: Option<String>,
    files: Vec<UploadedFile>,
    /// The page on its way; dropping it drops its answer.
    loading: Option<Task<()>>,
    failed: bool,
    removed: HashSet<String>,
    removing: HashSet<String>,
    refused: HashMap<String, Key>,
    search: TextField,
    typing: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl UploadsPage {
    /// The page over `models`; it asks on `overlay` before it removes.
    pub fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn SettingsActions>,
        overlay: Entity<OverlayHost>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = TextField::new(Text::new(Key::UploadsSearch), false, window, cx);
        let mut _subscriptions =
            vec![
                search.subscribe(window, cx, |this: &mut Self, event, _, cx| match event {
                    FieldEvent::Changed => this.search_later(cx),
                    FieldEvent::Submit => this.search_now(cx),
                }),
            ];
        let me = cx.weak_entity();
        _subscriptions.extend(actions.watch_pictures(
            Rc::new(move |cx| {
                me.update(cx, |_, cx| cx.notify()).ok();
            }),
            cx,
        ));
        Self {
            models,
            actions,
            overlay,
            session: None,
            api: None,
            usage: None,
            usage_asked: 0,
            query: UploadQuery::default(),
            next: None,
            files: Vec::new(),
            loading: None,
            failed: false,
            removed: HashSet::new(),
            removing: HashSet::new(),
            refused: HashMap::new(),
            search,
            typing: None,
            _subscriptions,
        }
    }

    /// The page shows for `session` now, or not at all.
    pub fn show(
        &mut self,
        session: Option<SessionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session == session {
            return;
        }
        self.session = session;
        self.api = session.and_then(|s| self.actions.my_uploads(s, cx));
        self.usage = None;
        self.usage_asked += 1;
        self.removed.clear();
        self.removing.clear();
        self.search.set_value("", window, cx);
        self.typing = None;
        self.query = UploadQuery::default();
        self.reload(cx);
        self.ask_usage(cx);
    }

    /// The order of the list.
    #[must_use]
    pub fn sort(&self) -> UploadSort {
        self.query.sort
    }

    /// Lists the files in the order `sort`.
    pub fn set_sort(&mut self, sort: UploadSort, cx: &mut Context<Self>) {
        if self.query.sort != sort {
            self.query.sort = sort;
            self.reload(cx);
        }
    }

    fn search_later(&mut self, cx: &mut Context<Self>) {
        let wait = cx.background_executor().timer(SEARCH_DELAY);
        self.typing = Some(cx.spawn(async move |this, cx| {
            wait.await;
            this.update(cx, Self::search_now).ok();
        }));
    }

    fn search_now(&mut self, cx: &mut Context<Self>) {
        self.typing = None;
        let name = self.search.value(cx).trim().to_owned();
        if self.query.name != name {
            self.query.name = name;
            self.reload(cx);
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.files.clear();
        self.refused.clear();
        self.next = None;
        self.loading = None;
        self.load(cx);
    }

    /// Asks for the first page, or the one after what is listed.
    fn load(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        self.failed = false;
        let Some(api) = self.api.clone() else {
            self.failed = self.session.is_some();
            return;
        };
        let query = UploadQuery {
            cursor: self.next.clone(),
            ..self.query.clone()
        };
        let task = crate::ask_or(
            &*self.actions,
            UploadsError::Failed,
            async move { api.list(query).await },
            cx,
        );
        self.loading = Some(cx.spawn(async move |this, cx| {
            let answer = task.await;
            this.update(cx, |this, cx| {
                this.loading = None;
                match answer {
                    Ok(page) => {
                        // A cursor that stands still would ask for ever.
                        let more = page.next_cursor.filter(|c| Some(c) != this.next.as_ref());
                        this.next = more;
                        for file in page.items {
                            let id = &file.attachment.id;
                            if !this.removed.contains(id) && !this.lists(id) {
                                this.files.push(file);
                            }
                        }
                        this.fill(cx);
                    }
                    Err(_) => this.failed = true,
                }
                cx.notify();
            })
            .ok();
        }));
    }

    fn lists(&self, id: &str) -> bool {
        self.files.iter().any(|f| f.attachment.id == id)
    }

    /// An empty list with more to come asks for it.
    fn fill(&mut self, cx: &mut Context<Self>) {
        if self.files.is_empty() && self.next.is_some() && self.loading.is_none() {
            self.load(cx);
        }
    }

    /// Asks how much is used; a failure keeps the figure shown.
    fn ask_usage(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.usage_asked += 1;
        let asked = self.usage_asked;
        let task = crate::ask_or(
            &*self.actions,
            UploadsError::Failed,
            async move { api.usage().await },
            cx,
        );
        cx.spawn(async move |this, cx| {
            let answer = task.await;
            this.update(cx, |this, cx| {
                if let (Ok(usage), true) = (answer, this.usage_asked == asked) {
                    this.usage = Some(usage);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Asks before `id` goes.
    fn confirm_remove(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = self.files.iter().find(|f| f.attachment.id == id) else {
            return;
        };
        let name = shown_name(&file.attachment.filename);
        let size = files::size_text(file.attachment.size);
        let (me, session) = (cx.weak_entity(), self.session);
        ConfirmDialog::ask(
            &self.overlay,
            "uploads-remove",
            Text::new(Key::UploadsRemoveTitle),
            vec![
                Text::new(Key::UploadsRemoveBody)
                    .arg("name", name)
                    .arg("size", size),
            ],
            Text::new(Key::UploadsRemove),
            ButtonKind::Danger,
            move |_, cx| {
                me.update(cx, |this, cx| {
                    // Another server may show by now.
                    if this.session == session {
                        this.remove(id.clone(), cx);
                    }
                })
                .ok();
            },
            window,
            cx,
        );
    }

    fn remove(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        if !self.removing.insert(id.clone()) {
            return;
        }
        self.refused.remove(&id);
        let (session, file) = (self.session, id.clone());
        let task = crate::ask_or(
            &*self.actions,
            UploadsError::Failed,
            async move { api.remove(file).await },
            cx,
        );
        cx.spawn(async move |this, cx| {
            let answer = task.await;
            this.update(cx, |this, cx| {
                if this.session != session {
                    return;
                }
                this.removing.remove(&id);
                match answer {
                    // Gone already, by another device: just as good.
                    Ok(()) | Err(UploadsError::Gone) => {
                        this.files.retain(|f| f.attachment.id != id);
                        this.removed.insert(id);
                        this.ask_usage(cx);
                        this.fill(cx);
                    }
                    Err(e) => {
                        let line = if e == UploadsError::InUse {
                            Key::UploadsInUse
                        } else {
                            Key::UploadsRemoveFailed
                        };
                        this.refused.insert(id, line);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Where a file is, by the names this client knows; a channel it cannot
    /// see is not named.
    fn place(&self, file: &UploadedFile, cx: &App) -> SharedString {
        let fixed = |key| Text::new(key).resolve();
        match file.state {
            UploadState::Pending => fixed(Key::UploadsPending),
            UploadState::Avatar => fixed(Key::UploadsAvatar),
            UploadState::Banner => fixed(Key::UploadsBanner),
            UploadState::GroupIcon => fixed(Key::UploadsGroupIcon),
            UploadState::Deleted => fixed(Key::UploadsDeleted),
            UploadState::Unknown => SharedString::default(),
            UploadState::Message => {
                let m = self.models.read(cx);
                let named = self.session.zip(file.channel_id).and_then(|(s, id)| {
                    if let Some(dm) = m.direct.read(cx).entry(s, id) {
                        let name = UserText::new(&*dm.title).0;
                        return Some(Text::new(Key::UploadsInDm).arg("name", name).resolve());
                    }
                    let tree = m.shown_tree().read(cx);
                    let channel = tree
                        .channel(id)
                        .filter(|_| tree.session() == self.session)?;
                    Some(format!("#{}", UserText::new(&*channel.name).0).into())
                });
                named.unwrap_or_else(|| fixed(Key::UploadsNoChannel))
            }
        }
    }

    /// The page: `sort` is the Newest | Largest control.
    pub(crate) fn page(
        &mut self,
        sort: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = *Theme::of(cx);
        let c = t.colors;
        let intro =
            div()
                .py(px(10.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(t.text.xs)
                        .text_color(c.text_muted)
                        .child(marked(Text::new(Key::UploadsIntro).resolve(), cx)),
                )
                .children(self.usage.map(|u| usage_bar(u, cx)))
                .child(
                    div()
                        .mt(px(4.))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(10.))
                        .child(sort)
                        .child(
                            div()
                                .debug_selector(|| "uploads-search".into())
                                .flex_1()
                                .min_w(px(120.))
                                .h(px(30.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .px(px(8.))
                                .rounded(t.radius.sm)
                                .border_1()
                                .border_color(c.border)
                                .bg(c.bg_tertiary)
                                .child(icon(IconName::Search).size(px(14.)))
                                .child(div().flex_1().child(
                                    self.search.render_plain("uploads-search-field".into()),
                                )),
                        ),
                )
                .into_any_element();
        let scale = window.scale_factor();
        let mut rows = vec![intro];
        rows.extend(self.files.iter().map(|f| self.file_row(f, scale, cx)));
        rows.extend(self.foot(cx));
        vec![section(Key::UploadsHeading, rows, cx)]
    }

    fn file_row(&self, file: &UploadedFile, scale: f32, cx: &Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let a = &file.attachment;
        let models = self.models.read(cx);
        let mut meta = files::size_text(a.size);
        if let Some(date) = server_date(&file.uploaded_at, models.times.read(cx), models.tz()) {
            meta = format!("{meta} · {date}");
        }
        let side = (THUMB * scale).ceil().max(1.) as u32;
        let picture = (self.session.filter(|_| media_layout::is_picture(a))).and_then(|s| {
            let small = media_layout::takes_preview(a, models.picture_previews(s), (side, side));
            self.actions.picture(s, &a.id, small, (side, side), cx)
        });
        let thumb = div()
            .flex_none()
            .size(px(THUMB))
            .rounded(t.radius.sm)
            .overflow_hidden()
            .bg(c.bg_tertiary)
            .flex()
            .items_center()
            .justify_center();
        let thumb = match picture {
            Some(picture) => thumb.child(img(picture).size_full().object_fit(ObjectFit::Cover)),
            None => thumb.child(
                icon(file_icon(files::kind(a)))
                    .size(px(18.))
                    .text_color(c.text_muted),
            ),
        };
        let removing = self.removing.contains(&a.id);
        let button = file.removable.then(|| {
            let (me, id) = (cx.weak_entity(), a.id.clone());
            let label = if removing {
                Key::UploadsRemoving
            } else {
                Key::UploadsRemove
            };
            let id_of = SharedString::from(format!("uploads-remove-{id}"));
            let sel = id_of.to_string();
            div().debug_selector(move || sel.clone()).child(
                Button::new(id_of, ButtonKind::Secondary, Text::new(label))
                    .disabled(removing)
                    .on_click(move |window, cx| {
                        me.update(cx, |this, cx| {
                            this.confirm_remove(id.clone(), window, cx);
                        })
                        .ok();
                    }),
            )
        });
        let sel = format!("uploads-file-{}", a.id);
        div()
            .debug_selector(move || sel.clone())
            .py(px(8.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .child(thumb)
            .child(
                div()
                    .flex_1()
                    .min_w(px(140.))
                    .child(
                        div()
                            .truncate()
                            .text_ellipsis_middle()
                            .text_size(t.text.sm)
                            .text_color(c.text_normal)
                            .child(shown_name(&a.filename)),
                    )
                    .child(
                        div()
                            .text_size(t.text.xs)
                            .text_color(c.text_muted)
                            .child(meta),
                    )
                    .children(self.refused.get(&a.id).map(|line| {
                        div()
                            .text_size(t.text.xs)
                            .text_color(c.text_danger)
                            .child(Text::new(*line).resolve())
                    })),
            )
            .child(
                div()
                    .w(px(150.))
                    .flex_none()
                    .truncate()
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(self.place(file, cx)),
            )
            .child(
                div()
                    .w(px(90.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .children(button),
            )
            .into_any_element()
    }

    /// What stands under the files: still loading, failed, empty, or Load
    /// more.
    fn foot(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = *Theme::of(cx);
        let line = |key| {
            div()
                .text_size(t.text.sm)
                .text_color(t.colors.text_muted)
                .child(Text::new(key).resolve())
        };
        let ask = |id: &'static str, label| {
            let me = cx.weak_entity();
            div().debug_selector(move || id.into()).child(
                Button::new(id, ButtonKind::Secondary, Text::new(label)).on_click(move |_, cx| {
                    me.update(cx, |this, cx| {
                        if this.loading.is_none() {
                            this.load(cx);
                        }
                    })
                    .ok();
                }),
            )
        };
        let foot = div().py(px(12.)).flex().items_center().gap(px(10.));
        let foot = if self.loading.is_some() {
            foot.child(line(Key::UploadsLoading))
        } else if self.failed {
            foot.child(line(Key::UploadsLoadFailed))
                .child(ask("uploads-retry", Key::UploadsRetry))
        } else if self.next.is_some() {
            foot.child(ask("uploads-more", Key::UploadsLoadMore))
        } else if self.files.is_empty() {
            foot.child(line(if self.query.name.is_empty() {
                Key::UploadsEmpty
            } else {
                Key::UploadsNoMatch
            }))
        } else {
            return None;
        };
        Some(foot.into_any_element())
    }
}

/// "312 MB used of 1 GB" over a bar; no bar without a limit.
fn usage_bar(u: StorageUsage, cx: &App) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let used = files::size_text(u.used_bytes);
    let text = if u.quota_bytes > 0 {
        Text::new(Key::UploadsUsed)
            .arg("used", used)
            .arg("quota", files::size_text(u.quota_bytes))
    } else {
        Text::new(Key::UploadsUsedNoLimit).arg("used", used)
    };
    let share = u.used_bytes as f32 / u.quota_bytes.max(1) as f32;
    div()
        .debug_selector(|| "uploads-usage".into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .text_size(t.text.sm)
                .text_color(c.text_normal)
                .child(text.resolve()),
        )
        .when(u.quota_bytes > 0, |d| {
            d.child(
                div()
                    .h(px(6.))
                    .w_full()
                    .rounded(px(3.))
                    .overflow_hidden()
                    .bg(c.bg_tertiary)
                    .child(
                        div()
                            .h_full()
                            .w(relative(share.min(1.)))
                            .rounded(px(3.))
                            .bg(if nearly_full(u) {
                                c.text_warning
                            } else {
                                c.accent
                            }),
                    ),
            )
        })
        .into_any_element()
}

/// The name of a file as its card in the chat shows it.
fn shown_name(name: &str) -> SharedString {
    UserText::new(shown_file_name(name)).0
}

/// Whether the files take [`WARN_PERCENT`] of the limit or more.
fn nearly_full(u: StorageUsage) -> bool {
    u.quota_bytes > 0
        && u.used_bytes.saturating_mul(100) >= u.quota_bytes.saturating_mul(WARN_PERCENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_reads_as_on_the_card() {
        assert_eq!(shown_name("notes.txt"), "notes.txt");
        assert_eq!(shown_name("SPOILER_no\n\u{202e}tes.txt"), "notes.txt");
    }

    #[test]
    fn the_bar_warns_from_ninety_percent() {
        let full = |used_bytes, quota_bytes| {
            nearly_full(StorageUsage {
                used_bytes,
                quota_bytes,
            })
        };
        assert!(!full(899, 1000));
        assert!(full(900, 1000));
        assert!(full(2000, 1000));
        assert!(!full(u64::MAX, 0), "no limit");
    }
}
