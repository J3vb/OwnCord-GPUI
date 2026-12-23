//! How the last run ended and the report the user saves (UI-129, D-354):
//! asks the system about a run that did not come to its end, holds the notice
//! about it, and writes the report where the user wants it. Nothing is sent.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use owncord_client::connection_test::StageResult;
use owncord_client::downloads::downloads_dir;
use owncord_client::last_run::{Ending, LastRun, LeftRun};
use owncord_client::support::{ReportParts, build, report_name};
use owncord_ui::{Key, Text, Toast, ToastKind};

use crate::downloads::write;

/// Collects a report's parts on the UI thread, with the results of the last
/// connection test. The last run is the desk's to add.
pub type Collect = Rc<dyn Fn(&[StageResult]) -> ReportParts>;

/// The report and the notice, for every window.
pub struct SupportDesk {
    collect: Collect,
    last: Option<LastRun>,
    /// The user closed the notice, or saved a report.
    told: bool,
    saving: bool,
    _look: Task<()>,
}

struct GlobalDesk(Entity<SupportDesk>);

impl Global for GlobalDesk {}

/// Starts the desk; `left` is the last run when it did not come to its end.
pub fn init_support(collect: Collect, left: Option<LeftRun>, cx: &mut App) {
    let desk = cx.new(|cx: &mut Context<SupportDesk>| {
        let look = left.map_or_else(
            || Task::ready(()),
            |left| {
                let found = cx
                    .background_executor()
                    .spawn(async move { left.look_up() });
                cx.spawn(async move |this, cx| {
                    let last = found.await;
                    this.update(cx, |this: &mut SupportDesk, cx| this.found(last, cx))
                        .ok();
                })
            },
        );
        SupportDesk {
            collect,
            last: None,
            told: false,
            saving: false,
            _look: look,
        }
    });
    cx.set_global(GlobalDesk(desk));
}

impl SupportDesk {
    /// The desk, once the app started it.
    pub fn get(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalDesk>().map(|d| d.0.clone())
    }

    /// Takes in how the last run ended.
    pub fn found(&mut self, last: LastRun, cx: &mut Context<Self>) {
        self.last = Some(last);
        cx.notify();
    }

    /// The last run, when it is known that it ended badly. One that was only
    /// cut off (a power cut, the task manager) is no news to the user.
    #[must_use]
    pub fn bad_ending(&self) -> Option<&LastRun> {
        let known = |l: &&LastRun| l.ending != Ending::Unknown;
        self.last.as_ref().filter(known)
    }

    /// [`Self::bad_ending`] until the user closed the notice.
    #[must_use]
    pub fn notice(&self) -> Option<&LastRun> {
        self.bad_ending().filter(|_| !self.told)
    }

    /// A report is being made.
    #[must_use]
    pub fn saving(&self) -> bool {
        self.saving
    }

    /// The user closed the notice.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.told = true;
        cx.notify();
    }

    /// Asks where to save a report and writes it there.
    pub fn save(&mut self, tests: &[StageResult], cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        cx.notify();
        let mut parts = (self.collect)(tests);
        parts.last_run.clone_from(&self.last);
        let chosen = cx.prompt_for_new_path(&downloads_dir(), Some(&report_name()));
        cx.spawn(async move |this, cx| {
            let saved = match chosen.await {
                Ok(Ok(Some(dest))) => {
                    let made = cx.background_executor().spawn(async move { build(&parts) });
                    let saved = match made.await {
                        Ok(bytes) => save_to(bytes, dest, cx).await,
                        Err(_) => false,
                    };
                    let (kind, says) = if saved {
                        (ToastKind::Success, Key::HelpSaved)
                    } else {
                        (ToastKind::Error, Key::HelpSaveFailed)
                    };
                    cx.update(|cx| Toast::new(kind, Text::new(says)).show(cx));
                    saved
                }
                Ok(Err(_)) => {
                    let says = Text::new(Key::SaveUnavailable);
                    cx.update(|cx| Toast::new(ToastKind::Error, says).show(cx));
                    false
                }
                Ok(Ok(None)) | Err(_) => false,
            };
            this.update(cx, |this, cx| {
                this.saving = false;
                this.told |= saved;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

async fn save_to(bytes: Vec<u8>, dest: PathBuf, cx: &mut gpui::AsyncApp) -> bool {
    cx.update(|cx| write(Arc::new(bytes), dest, cx)).await
}
