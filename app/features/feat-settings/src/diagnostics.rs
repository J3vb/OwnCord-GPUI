//! Diagnostics & logs (UI-43): the connection test with its answer first,
//! what to copy or open when asking for help, and the technical details
//! folded away, as the current client's tab (J3vb/OwnCord
//! `Client/src/features/settings/LogsTab.ts` and
//! `ConnectionDiagnosticsPanel.ts`).

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ListAlignment, ListState, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window, div, list,
    prelude::FluentBuilder as _, px,
};
use owncord_bridge::Wake;
use owncord_client::connection_test::{StageDetail, StageResult, StageStatus, TestStage};
use owncord_client::logs::{LogLevel, LogLine};
use owncord_client::settings::registry;
use owncord_client::types::SessionId;
use owncord_services::SupportDesk;
use owncord_ui::fonts::MONO_FONT;
use owncord_ui::kit::{CheckBox, IconName, icon};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};
use owncord_viewmodel::{TimeZone, ViewModels, log_time};

use crate::pages::{Setting, row, section, section_with};
use crate::search::marked;
use crate::{SettingsActions, bad_ending};

/// How often the log and the voice state are looked at while they show.
pub const LOOK: Duration = Duration::from_millis(500);

/// How long a copy button says that it copied.
const COPIED: Duration = Duration::from_secs(2);

/// The height of the log view, px.
const LOG_HEIGHT: f32 = 240.;

/// What the settings search finds on the page.
pub const SEARCH_LABELS: &[Setting] = &[
    Setting::new("", Key::DiagTitle),
    Setting::new("", Key::HelpCopy),
    Setting::new("", Key::HelpFolder),
    Setting::new("", Key::HelpSave),
    Setting::new(registry::EVENT_LOG, Key::EventLogLabel),
    Setting::new(registry::LOG_SHOW, Key::LogsClient),
    Setting::new(registry::LOG_MIN_LEVEL, Key::LogsLevel),
    Setting::new("", Key::LogsVoice),
];

/// Which lines the view lists.
pub const SHOW: &[(&str, Key)] = &[
    ("all", Key::LogsAll),
    ("info", Key::LogsInfo),
    ("warn", Key::LogsWarn),
    ("error", Key::LogsError),
];

/// The least serious lines the log takes.
pub const LEVELS: &[(&str, Key)] = &[
    ("debug", Key::LogsDebug),
    ("info", Key::LogsInfo),
    ("warn", Key::LogsWarn),
    ("error", Key::LogsError),
];

/// The page's settings, drawn by the window that keeps their focus.
pub(crate) struct Controls {
    pub(crate) show: AnyElement,
    pub(crate) level: AnyElement,
    pub(crate) events: AnyElement,
}

/// A part that unfolds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fold {
    Limits,
    Logs,
    Voice,
}

impl Fold {
    const fn name(self) -> &'static str {
        match self {
            Self::Limits => "diag-limits",
            Self::Logs => "logs-client",
            Self::Voice => "logs-voice",
        }
    }
}

/// What was copied last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Copied {
    Report,
    Lines,
}

/// Why no test runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    /// None ran yet.
    Never,
    /// It went through every step.
    Done,
    Cancelled,
    ServerChanged,
    /// It stopped by itself before the last step.
    Unfinished,
}

/// The steps a test reports, from its thread to the page.
#[derive(Default)]
struct Steps {
    queue: Mutex<Vec<StageResult>>,
    over: AtomicBool,
    wake: Wake,
}

/// The test's end of [`Steps`]; it goes when the test ends in any way.
struct Reports(Arc<Steps>);

impl Reports {
    fn step(&self, step: StageResult) {
        let queue = &self.0.queue;
        queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(step);
        self.0.wake.wake();
    }
}

impl Drop for Reports {
    fn drop(&mut self) {
        self.0.over.store(true, Ordering::Release);
        self.0.wake.wake();
    }
}

/// How many lines the log has, whatever is listed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Counts {
    all: usize,
    warnings: usize,
    errors: usize,
}

/// The page's state.
pub struct DiagnosticsPage {
    models: Entity<ViewModels>,
    actions: Rc<dyn SettingsActions>,
    /// The server the test is about.
    session: Option<SessionId>,
    /// Looks at the log while the page shows.
    look: Option<Task<()>>,
    /// The test that runs; dropping it ends it.
    test: Option<Task<()>>,
    ended: Ended,
    results: Vec<StageResult>,
    /// The step the user asked about.
    picked: Option<TestStage>,
    microphone: bool,
    open: [bool; 3],
    lines: Vec<LogLine>,
    counts: Counts,
    /// The change of the log the lines are from.
    seen: Option<u64>,
    /// The choice of [`SHOW`] they are for.
    shown: String,
    list: ListState,
    voice: SharedString,
    copied: Option<(Copied, Task<()>)>,
    folder_failed: bool,
    step_focus: [FocusHandle; 6],
    fold_focus: [FocusHandle; 3],
}

impl DiagnosticsPage {
    /// The page over `models`.
    pub fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn SettingsActions>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            models,
            actions,
            session: None,
            look: None,
            test: None,
            ended: Ended::Never,
            results: Vec::new(),
            picked: None,
            microphone: true,
            open: [false; 3],
            lines: Vec::new(),
            counts: Counts::default(),
            seen: None,
            shown: String::new(),
            list: ListState::new(0, ListAlignment::Bottom, px(200.)),
            voice: SharedString::default(),
            copied: None,
            folder_failed: false,
            step_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            fold_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
        }
    }

    /// The page shows, for the server of the session given, or not at all.
    /// A test ends with it, and one for another server says nothing here.
    pub fn show(&mut self, shows: Option<Option<SessionId>>, cx: &mut Context<Self>) {
        let Some(session) = shows else {
            self.look = None;
            if self.test.is_some() {
                self.stop(Ended::Never);
            }
            return;
        };
        if self.session != session {
            self.session = session;
            if self.test.is_some() || self.ended == Ended::Done {
                self.stop(Ended::ServerChanged);
            }
            cx.notify();
        }
        if self.look.is_none() {
            self.folder_failed = false;
            self.refresh(cx);
            self.look = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(LOOK).await;
                    if this.update(cx, Self::refresh).is_err() {
                        return;
                    }
                }
            }));
        }
    }

    fn stop(&mut self, ended: Ended) {
        self.test = None;
        self.results.clear();
        self.picked = None;
        self.ended = ended;
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.stop(Ended::Never);
        let steps = Arc::<Steps>::default();
        let reports = Reports(Arc::clone(&steps));
        let test = self.actions.connection_test(
            self.session,
            self.microphone,
            Box::new(move |step| reports.step(step)),
        );
        let work = self.actions.run(test, cx);
        self.test = Some(cx.spawn(async move |this, cx| {
            // Dropped with this task, which ends the test.
            let _work = work;
            loop {
                steps.wake.wait().await;
                let over = steps.over.load(Ordering::Acquire);
                let news = std::mem::take(
                    &mut *steps.queue.lock().unwrap_or_else(PoisonError::into_inner),
                );
                let more = this.update(cx, |this, cx| {
                    let more = this.note(news, cx);
                    if more && over {
                        this.stop(Ended::Unfinished);
                    }
                    more && !over
                });
                if !matches!(more, Ok(true)) {
                    return;
                }
            }
        }));
        cx.notify();
    }

    /// Takes steps of the running test; `false` after the last one.
    fn note(&mut self, news: Vec<StageResult>, cx: &mut Context<Self>) -> bool {
        for step in news {
            match self.results.iter_mut().find(|r| r.stage == step.stage) {
                Some(r) => *r = step,
                None => self.results.push(step),
            }
        }
        cx.notify();
        let more = self.results.len() < TestStage::ALL.len()
            || (self.results.iter()).any(|r| r.status == StageStatus::Running);
        if !more {
            self.ended = Ended::Done;
            self.test = None;
        }
        more
    }

    /// The step whose finding shows: the one picked, else the first that
    /// failed, else the first that was not tested.
    fn told(&self) -> Option<StageResult> {
        let with = |status| self.results.iter().find(move |r| r.status == status);
        self.picked
            .and_then(|p| self.results.iter().find(|r| r.stage == p))
            .or_else(|| with(StageStatus::Failed))
            .or_else(|| with(StageStatus::NotTested))
            .copied()
    }

    fn is_open(&self, fold: Fold) -> bool {
        self.open[fold as usize]
    }

    fn toggle(&mut self, fold: Fold, cx: &mut Context<Self>) {
        self.open[fold as usize] ^= true;
        self.refresh(cx);
        cx.notify();
    }

    /// Reads what is new in the log and the voice engine.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.is_open(Fold::Voice) {
            let now = self.actions.voice_state();
            if *self.voice != *now {
                self.voice = now.into();
                cx.notify();
            }
        }
        let show = self.actions.store().text(registry::LOG_SHOW);
        let log = self.actions.log();
        let changes = Some(log.changes());
        if self.seen == changes && self.shown == show {
            return;
        }
        let all = log.lines();
        let of = |level| all.iter().filter(|l| l.level == level).count();
        self.counts = Counts {
            all: all.len(),
            warnings: of(LogLevel::Warn),
            errors: of(LogLevel::Error),
        };
        let only = LogLevel::from_setting(&show);
        let next: Vec<LogLine> = all
            .into_iter()
            .filter(|l| only.is_none_or(|o| o == l.level))
            .collect();
        if self.shown == show {
            // The place of a reader who scrolled up stays: only what went at
            // the front and came at the end changes.
            let gone = next.first().map_or(self.lines.len(), |first| {
                let same = |l: &LogLine| Arc::ptr_eq(&l.text, &first.text);
                self.lines.iter().position(same).unwrap_or(self.lines.len())
            });
            let kept = (self.lines.len() - gone).min(next.len());
            self.list.splice(0..gone, 0);
            self.list.splice(kept..kept, next.len() - kept);
        } else {
            self.list.reset(next.len());
        }
        self.lines = next;
        self.seen = changes;
        self.shown = show;
        cx.notify();
    }

    fn copy(&mut self, what: Copied, cx: &mut Context<Self>) {
        match what {
            Copied::Report => {
                let text = self.actions.diagnostics_report(&self.results);
                self.copy_text(what, text, cx);
            }
            Copied::Lines => {
                let tz = self.models.read(cx).tz();
                let lines: Vec<String> = self.lines.iter().map(|l| line_text(l, tz)).collect();
                // The lines are for somebody else to read, as a saved report.
                let text = cx.background_executor().spawn(async move {
                    owncord_client::support::without_secrets(&lines.join("\n"))
                });
                cx.spawn(async move |this, cx| {
                    let text = text.await;
                    this.update(cx, |this, cx| this.copy_text(what, text, cx))
                        .ok();
                })
                .detach();
            }
        }
    }

    fn copy_text(&mut self, what: Copied, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let timer = cx.background_executor().timer(COPIED);
        let back = cx.spawn(async move |this, cx| {
            timer.await;
            this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            })
            .ok();
        });
        self.copied = Some((what, back));
        cx.notify();
    }

    fn open_folder(&mut self, cx: &mut Context<Self>) {
        self.folder_failed = !self.actions.open_log_folder(cx);
        cx.notify();
    }

    fn save_report(&mut self, cx: &mut Context<Self>) {
        if let Some(desk) = SupportDesk::get(cx) {
            desk.update(cx, |d, cx| d.save(&self.results, cx));
        }
    }

    /// The page.
    pub(crate) fn page(
        &mut self,
        controls: Controls,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        // A filter picked since the last look.
        self.refresh(cx);
        vec![
            self.test_section(window, cx),
            self.help_section(controls.events, cx),
            self.details_section(controls.show, controls.level, window, cx),
        ]
    }

    fn button(
        &self,
        id: &'static str,
        kind: ButtonKind,
        label: Key,
        does: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> Div {
        let me = cx.weak_entity();
        div()
            .flex_none()
            // Not the heading's bold.
            .font_weight(FontWeight::MEDIUM)
            .debug_selector(move || id.into())
            .child(
                Button::new(id, kind, Text::new(label))
                    .small()
                    .on_click(move |_, cx| {
                        me.update(cx, |this, cx| does(this, cx)).ok();
                    }),
            )
    }

    fn copy_button(&self, id: &'static str, what: Copied, label: Key, cx: &Context<Self>) -> Div {
        let copied = self.copied.as_ref().is_some_and(|(c, _)| *c == what);
        let label = if copied { Key::HelpCopied } else { label };
        let copy = move |this: &mut Self, cx: &mut Context<Self>| this.copy(what, cx);
        self.button(id, ButtonKind::Secondary, label, copy, cx)
    }

    /// The line that unfolds `fold`, with `aside` after its label.
    fn fold_line(
        &self,
        fold: Fold,
        label: Key,
        aside: Option<SharedString>,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let focus = &self.fold_focus[fold as usize];
        let arrow = if self.is_open(fold) {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        div()
            .id(fold.name())
            .debug_selector(move || fold.name().into())
            .track_focus(focus)
            .min_h(px(34.))
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .rounded(t.radius.sm)
            .border_1()
            .border_color(gpui::transparent_black())
            .when(focus.is_focused(window), |d| d.border_color(c.focus_ring))
            .text_size(t.text.sm)
            .text_color(c.text_normal)
            .child(icon(arrow).size(px(14.)).text_color(c.text_muted))
            .child(marked(Text::new(label).resolve(), cx))
            .children(aside.map(|a| div().text_color(c.text_muted).child(a)))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle(fold, cx)))
            .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
                if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                    this.toggle(fold, cx);
                    cx.stop_propagation();
                }
            }))
            .into_any_element()
    }

    fn test_section(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let running = self.test.is_some();
        let button = if running {
            let cancel = |this: &mut Self, cx: &mut Context<Self>| {
                this.stop(Ended::Cancelled);
                cx.notify();
            };
            self.button(
                "diag-cancel",
                ButtonKind::Secondary,
                Key::DiagCancel,
                cancel,
                cx,
            )
        } else {
            let label = if self.ended == Ended::Done {
                Key::DiagAgain
            } else {
                Key::DiagStart
            };
            self.button("diag-start", ButtonKind::Primary, label, Self::start, cx)
        };
        let muted = |key, cx: &App| {
            div()
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .child(marked(Text::new(key).resolve(), cx))
        };
        let mut body = div().py(px(10.)).flex().flex_col().gap(px(10.));
        if self.ended == Ended::Never && !running {
            body = body.child(muted(Key::DiagIntro, cx));
        } else {
            body = body.child(self.answer(cx));
        }
        if !self.results.is_empty() {
            body = body.child(self.steps(window, cx));
        }
        if let Some(step) = self.told() {
            let line = Text::new(Key::DiagStepLine)
                .arg("step", Text::new(step_name(step.stage)).resolve())
                .arg("status", Text::new(status_name(step.status)).resolve())
                .arg("detail", Text::new(finding(step.detail)).resolve());
            body = body.child(
                div()
                    .debug_selector(|| "diag-detail".into())
                    .text_size(t.text.sm)
                    .text_color(c.text_muted)
                    .child(line.resolve()),
            );
        }
        if !running {
            let me = cx.weak_entity();
            body = body.child(
                div().debug_selector(|| "diag-microphone".into()).child(
                    CheckBox::new("diag-microphone", Text::new(Key::DiagMicrophone))
                        .checked(self.microphone)
                        .on_change(move |on, _, cx| {
                            me.update(cx, |this, cx| {
                                this.microphone = on;
                                cx.notify();
                            })
                            .ok();
                        }),
                ),
            );
        }
        let limits = div()
            .child(self.fold_line(Fold::Limits, Key::DiagLimits, None, window, cx))
            .when(self.is_open(Fold::Limits), |d| {
                d.child(div().pb(px(10.)).child(muted(Key::DiagLimitsText, cx)))
            });
        let button = Some(button.into_any_element());
        let rows = [body.into_any_element(), limits.into_any_element()];
        section_with(Key::DiagTitle, button, rows, cx)
    }

    /// One line: how the whole test went, or that it runs.
    fn answer(&self, cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let count = |status| self.results.iter().filter(|r| r.status == status).count();
        let (passed, failed) = (count(StageStatus::Passed), count(StageStatus::Failed));
        let quiet = (IconName::CircleDashed, c.text_muted);
        let (mark, text) = if self.test.is_some() {
            (Some(quiet), Text::new(Key::DiagTesting))
        } else {
            match self.ended {
                Ended::Never | Ended::Cancelled => (None, Text::new(Key::DiagCancelled)),
                Ended::Unfinished => (None, Text::new(Key::DiagUnfinished)),
                Ended::ServerChanged => (None, Text::new(Key::DiagServerChanged)),
                Ended::Done if failed > 0 => (
                    Some((IconName::CircleX, c.text_danger)),
                    counted(failed, Key::DiagProblemOne, Key::DiagProblems),
                ),
                Ended::Done if passed > 0 => (
                    Some((IconName::CircleCheck, c.text_positive)),
                    Text::new(Key::DiagAllWell),
                ),
                Ended::Done => (Some(quiet), Text::new(Key::DiagNothing)),
            }
        };
        let counts = (self.ended == Ended::Done && self.test.is_none()).then(|| {
            [
                (passed, Key::DiagCountPassed),
                (failed, Key::DiagCountFailed),
                (count(StageStatus::NotTested), Key::DiagCountNotTested),
            ]
            .into_iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, key)| Text::new(key).arg("count", n.to_string()).resolve().into())
            .collect::<Vec<String>>()
            .join(" · ")
        });
        div()
            .debug_selector(|| "diag-answer".into())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .text_size(t.text.sm)
            .text_color(c.text_normal)
            .children(mark.map(|(name, color)| icon(name).size(px(16.)).text_color(color)))
            .child(text.resolve())
            .children(counts.map(|n| div().text_color(c.text_muted).child(n)))
            .into_any_element()
    }

    /// The six steps, left to right; a click tells what one found.
    fn steps(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = *Theme::of(cx);
        let c = t.colors;
        let told = self.told().map(|r| r.stage);
        let tiles = TestStage::ALL
            .into_iter()
            .zip(&self.step_focus)
            .map(|(stage, focus)| {
                let status = (self.results.iter())
                    .find(|r| r.stage == stage)
                    .map(|r| r.status);
                let (mark, color) = status_mark(status, cx);
                let pick = move |this: &mut Self, cx: &mut Context<Self>| {
                    this.picked = Some(stage);
                    cx.notify();
                };
                let name = format!("diag-step-{stage:?}").to_lowercase();
                let border = if focus.is_focused(window) {
                    c.focus_ring
                } else if told == Some(stage) {
                    c.accent
                } else {
                    c.border
                };
                div()
                    .id(SharedString::from(name.clone()))
                    .debug_selector(move || name.clone())
                    .track_focus(focus)
                    .flex_1()
                    .min_w(px(104.))
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .rounded(t.radius.sm)
                    .border_1()
                    .border_color(border)
                    .bg(c.bg_tertiary)
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.bg_hover))
                    .text_size(t.text.sm)
                    .text_color(if status.is_some() {
                        c.text_normal
                    } else {
                        c.text_muted
                    })
                    .child(icon(mark).size(px(14.)).text_color(color))
                    .child(Text::new(step_name(stage)).resolve())
                    .on_click(cx.listener(move |this, _, _, cx| pick(this, cx)))
                    .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
                        if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                            pick(this, cx);
                            cx.stop_propagation();
                        }
                    }))
            })
            .collect::<Vec<_>>();
        div().flex().flex_wrap().gap(px(6.)).children(tiles)
    }

    fn help_section(&self, events: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let desk = SupportDesk::get(cx);
        let saving = desk.is_some_and(|d| d.read(cx).saving());
        let models = self.models.read(cx);
        let ended = bad_ending::line(models.times.read(cx), models.tz(), cx);
        let buttons = div()
            .flex()
            .gap(px(8.))
            .child(self.copy_button("help-copy", Copied::Report, Key::HelpCopy, cx))
            .child(self.button(
                "help-folder",
                ButtonKind::Secondary,
                Key::HelpFolder,
                Self::open_folder,
                cx,
            ))
            .child(self.button(
                "help-save",
                ButtonKind::Primary,
                if saving {
                    Key::HelpSaving
                } else {
                    Key::HelpSave
                },
                Self::save_report,
                cx,
            ));
        let note = div()
            .py(px(10.))
            .text_size(t.text.sm)
            .text_color(c.text_muted)
            .children(ended.map(|line| {
                div()
                    .debug_selector(|| "help-last-run".into())
                    .pb(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(c.text_normal)
                    .child(
                        icon(IconName::TriangleAlert)
                            .size(px(16.))
                            .text_color(c.text_warning),
                    )
                    .child(line)
            }))
            .child(marked(Text::new(Key::HelpNote).resolve(), cx))
            .when(self.folder_failed, |d| {
                d.child(
                    div()
                        .debug_selector(|| "help-folder-failed".into())
                        .text_color(c.text_danger)
                        .child(Text::new(Key::HelpFolderFailed).resolve()),
                )
            });
        let desc = Some(Text::new(Key::EventLogDesc).resolve());
        let rows = [
            note.into_any_element(),
            row(Key::EventLogLabel, desc, events, cx),
        ];
        section_with(Key::HelpTitle, Some(buttons.into_any_element()), rows, cx)
    }

    fn details_section(
        &self,
        show: AnyElement,
        level: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let n = self.counts;
        let counts = [
            counted(n.all, Key::LogsEntriesOne, Key::LogsEntries),
            counted(n.warnings, Key::LogsWarningsOne, Key::LogsWarnings),
            counted(n.errors, Key::LogsErrorsOne, Key::LogsErrors),
        ]
        .map(|t| t.resolve().to_string())
        .join(" · ");
        let logs = div()
            .child(self.fold_line(Fold::Logs, Key::LogsClient, Some(counts.into()), window, cx))
            .when(self.is_open(Fold::Logs), |d| {
                d.child(self.log_controls(show, level, cx))
                    .child(self.log_view(cx))
            });
        let voice = div()
            .child(self.fold_line(Fold::Voice, Key::LogsVoice, None, window, cx))
            .when(self.is_open(Fold::Voice), |d| {
                d.child(
                    code(cx)
                        .debug_selector(|| "logs-voice-state".into())
                        .mb(px(10.))
                        .child(self.voice.clone()),
                )
            });
        let rows = [logs.into_any_element(), voice.into_any_element()];
        section(Key::LogsTechnical, rows, cx)
    }

    fn log_controls(&self, show: AnyElement, level: AnyElement, cx: &Context<Self>) -> Div {
        let t = *Theme::of(cx);
        let labelled = |key, control| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(t.text.sm)
                .text_color(t.colors.text_muted)
                .child(Text::new(key).resolve())
                .child(control)
        };
        let clear = |this: &mut Self, cx: &mut Context<Self>| {
            this.actions.log().clear();
            this.refresh(cx);
        };
        div()
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(labelled(Key::LogsShow, show))
                    .child(div().flex_1())
                    .child(self.copy_button("logs-copy", Copied::Lines, Key::LogsCopyAll, cx))
                    .child(self.button(
                        "logs-clear",
                        ButtonKind::Secondary,
                        Key::LogsClear,
                        clear,
                        cx,
                    )),
            )
            .child(labelled(Key::LogsLevel, level))
    }

    fn log_view(&self, cx: &mut Context<Self>) -> Div {
        let view = code(cx)
            .debug_selector(|| "logs-view".into())
            .mb(px(10.))
            .h(px(LOG_HEIGHT));
        if self.lines.is_empty() {
            return view.child(Text::new(Key::LogsEmpty).resolve());
        }
        let me = cx.weak_entity();
        view.child(
            list(self.list.clone(), move |i, _, cx| {
                me.upgrade()
                    .and_then(|page| {
                        let page = page.read(cx);
                        let tz = page.models.read(cx).tz();
                        page.lines.get(i).map(|l| log_row(l, tz, cx))
                    })
                    .unwrap_or_else(|| div().into_any_element())
            })
            .size_full(),
        )
    }
}

/// `one` for a single thing, else `many` with its `{count}`.
fn counted(n: usize, one: Key, many: Key) -> Text {
    if n == 1 {
        Text::new(one)
    } else {
        Text::new(many).arg("count", n.to_string())
    }
}

/// A box for text of the machine's.
fn code(cx: &App) -> Div {
    let t = *Theme::of(cx);
    div()
        .px(px(10.))
        .py(px(8.))
        .rounded(t.radius.sm)
        .border_1()
        .border_color(t.colors.border)
        .bg(t.colors.bg_tertiary)
        .font_family(MONO_FONT)
        .text_size(t.text.xs)
        .text_color(t.colors.text_normal)
}

/// A line as Copy all writes it.
fn line_text(line: &LogLine, tz: &TimeZone) -> String {
    let (at, level) = (log_time(line.at_ms, tz), line.level.word());
    format!("{at} {level:<5} [{}] {}", line.part, line.text)
}

fn log_row(line: &LogLine, tz: &TimeZone, cx: &App) -> AnyElement {
    let c = Theme::of(cx).colors;
    let color = match line.level {
        LogLevel::Warn => c.text_warning,
        LogLevel::Error => c.text_danger,
        LogLevel::Debug | LogLevel::Info => c.text_muted,
    };
    let fixed = |text: SharedString, color: Hsla| div().flex_none().text_color(color).child(text);
    div()
        .w_full()
        .py(px(1.))
        .flex()
        .items_start()
        .gap(px(8.))
        .child(fixed(log_time(line.at_ms, tz).into(), c.text_muted))
        .child(fixed(line.level.word().into(), color).w(px(40.)))
        .child(fixed(format!("[{}]", line.part).into(), c.text_link))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(SharedString::from(Arc::clone(&line.text))),
        )
        .into_any_element()
}

fn status_mark(status: Option<StageStatus>, cx: &App) -> (IconName, Hsla) {
    let c = Theme::of(cx).colors;
    match status {
        Some(StageStatus::Passed) => (IconName::CircleCheck, c.text_positive),
        Some(StageStatus::Failed) => (IconName::CircleX, c.text_danger),
        Some(StageStatus::Running) => (IconName::CircleDashed, c.accent),
        Some(StageStatus::NotTested) | None => (IconName::CircleDashed, c.text_muted),
    }
}

const fn status_name(status: StageStatus) -> Key {
    match status {
        StageStatus::Running => Key::DiagRunning,
        StageStatus::Passed => Key::DiagPassed,
        StageStatus::Failed => Key::DiagFailed,
        StageStatus::NotTested => Key::DiagNotTested,
    }
}

const fn step_name(stage: TestStage) -> Key {
    match stage {
        TestStage::Server => Key::DiagStepServer,
        TestStage::SignIn => Key::DiagStepSignIn,
        TestStage::Messages => Key::DiagStepMessages,
        TestStage::Microphone => Key::DiagStepMicrophone,
        TestStage::Voice => Key::DiagStepVoice,
        TestStage::Media => Key::DiagStepMedia,
    }
}

/// What a step found, in words.
const fn finding(detail: StageDetail) -> Key {
    match detail {
        StageDetail::Checking => Key::DiagChecking,
        StageDetail::Listening => Key::DiagListening,
        StageDetail::ServerReached => Key::DiagServerReached,
        StageDetail::NoServer => Key::DiagNoServer,
        StageDetail::ServerTimeout => Key::DiagServerTimeout,
        StageDetail::ServerRefused => Key::DiagServerRefused,
        StageDetail::SignInAccepted => Key::DiagSignInAccepted,
        StageDetail::SignInRefused => Key::DiagSignInRefused,
        StageDetail::SignInFirst => Key::DiagSignInFirst,
        StageDetail::MessagesAnswered => Key::DiagMessagesAnswered,
        StageDetail::MessagesSilent => Key::DiagMessagesSilent,
        StageDetail::MicrophoneHeard => Key::DiagMicrophoneHeard,
        StageDetail::MicrophoneDefaultHeard => Key::DiagMicrophoneDefaultHeard,
        StageDetail::MicrophoneSilent => Key::DiagMicrophoneSilent,
        StageDetail::MicrophoneMissing => Key::DiagMicrophoneMissing,
        StageDetail::MicrophoneFailed => Key::DiagMicrophoneFailed,
        StageDetail::MicrophoneTimeout => Key::DiagMicrophoneTimeout,
        StageDetail::MicrophoneInCall => Key::DiagMicrophoneInCall,
        StageDetail::MicrophoneSkipped => Key::DiagMicrophoneSkipped,
        StageDetail::VoiceConnected => Key::DiagVoiceConnected,
        StageDetail::VoiceDisconnected => Key::DiagVoiceDisconnected,
        StageDetail::VoiceNoCall => Key::DiagVoiceNoCall,
        StageDetail::MediaHeard => Key::DiagMediaHeard,
        StageDetail::MediaQuiet => Key::DiagMediaQuiet,
        StageDetail::MediaCallChanged => Key::DiagMediaCallChanged,
        StageDetail::MediaNoCall => Key::DiagMediaNoCall,
        StageDetail::MediaNoVoice => Key::DiagMediaNoVoice,
    }
}
