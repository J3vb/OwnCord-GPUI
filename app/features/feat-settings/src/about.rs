//! Settings > About: the app and its version, the way to a newer one, the
//! release notes, the licence and the notices of the libraries, as the
//! current client's (J3vb/OwnCord `Client/src/features/settings/AboutTab.ts`).

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, FocusHandle, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, px,
};
use owncord_client::settings::{SettingValue, registry};
use owncord_services::updates::{Answer, Progress, Updates};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};

use crate::SettingsActions;
use crate::controls::{SetSwitch, on_off};
use crate::pages::{Setting, row, section};
use crate::release_notes::{self, REPO_URL, Release, is_release, release_url};
use crate::search::marked;
use crate::update_button::{failure_text, open_page, progress_text, tile};

const CHECKS: Setting = Setting::noted(
    registry::UPDATE_CHECKS,
    Key::UpdateChecks,
    Key::UpdateChecksDesc,
);

/// The page's rows, for the search.
pub const SETTINGS: &[Setting] = &[CHECKS];

/// The page's other lines, for the search.
pub(crate) const TEXTS: &[Key] = &[
    Key::AboutAppSection,
    Key::AboutDesktop,
    Key::AboutGithub,
    Key::UpdatesHeading,
    Key::AboutNotesFor,
    Key::AboutHistory,
    Key::AboutFullHistory,
    Key::AboutLicenceSection,
    Key::AboutLicenceText,
    Key::AboutLicenceLink,
    Key::AboutSourceLink,
    Key::AboutNoticesDesc,
];

/// The page, built each time it opens.
pub struct AboutPage {
    actions: Rc<dyn SettingsActions>,
    version: SharedString,
    /// This version's notes, when the build has them.
    current: Option<Release>,
    /// Every other version, and whether its notes are unfolded.
    others: Vec<(Release, bool, FocusHandle)>,
    checks_focus: [FocusHandle; 2],
    _changes: Vec<Subscription>,
}

impl AboutPage {
    /// The page.
    pub fn new(actions: Rc<dyn SettingsActions>, cx: &mut Context<Self>) -> Self {
        let version = actions.version();
        let (current, others): (Vec<_>, Vec<_>) = release_notes::bundled()
            .into_iter()
            .partition(|r| r.version == *version);
        let mut changes = Vec::new();
        if let Some(updates) = Updates::global(cx) {
            changes.push(cx.observe(&updates, |_, _, cx| cx.notify()));
            changes.push(cx.on_release(move |_, cx| {
                updates.update(cx, |u, _| u.forget_answer());
            }));
        }
        let stop = |cx: &mut Context<Self>| cx.focus_handle().tab_stop(true);
        Self {
            version,
            current: current.into_iter().next(),
            others: others.into_iter().map(|r| (r, false, stop(cx))).collect(),
            checks_focus: [stop(cx), stop(cx)],
            _changes: changes,
            actions,
        }
    }

    fn app_section(&self, cx: &App) -> AnyElement {
        let t = *Theme::of(cx);
        let name = Text::new(Key::AboutAppName).arg("version", self.version.clone());
        let body = lines()
            .child(
                div()
                    .debug_selector(|| "about-version".into())
                    .text_size(t.text.lg)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(t.colors.text_normal)
                    .child(name.resolve()),
            )
            .child(muted(Key::AboutDesktop, cx))
            .child(link("about-github", Key::AboutGithub, REPO_URL, cx));
        section(Key::AboutAppSection, [body.into_any_element()], cx)
    }

    /// The offer, or what holds one back, then asking for one.
    fn update_section(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(updates) = Updates::global(cx) else {
            let none = lines().child(muted(Key::UpdatesNone, cx));
            return section(Key::UpdatesHeading, [none.into_any_element()], cx);
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        rows.extend(self.offer_row(cx));
        let u = updates.read(cx);
        rows.extend(u.waits().map(|waits| {
            let key = match waits.servers.len() {
                1 => Key::AboutUpdateWaits,
                _ => Key::AboutUpdateWaitsMany,
            };
            let text = Text::new(key)
                .arg("version", waits.offer.version.to_string())
                .arg("servers", waits.servers.join(", "));
            note("about-update-waits", text, cx)
        }));
        rows.extend(u.overdue().then(|| {
            let text = Text::new(Key::AboutUpdateOverdue);
            lines()
                .child(note("about-update-overdue", text, cx))
                .child(link(
                    "about-releases",
                    Key::AboutFullHistory,
                    &format!("{REPO_URL}/releases"),
                    cx,
                ))
                .into_any_element()
        }));
        rows.push(check_row(&updates, cx));
        let on = self.actions.store().bool(registry::UPDATE_CHECKS);
        let set: SetSwitch<Self> = Rc::new(|this, value, cx| {
            let store = this.actions.store();
            store
                .set(registry::UPDATE_CHECKS, SettingValue::Bool(value))
                .ok();
            cx.notify();
        });
        let switch = on_off(
            "update_checks",
            &self.checks_focus,
            on,
            true,
            set,
            window,
            cx,
        );
        rows.push(CHECKS.row(switch, cx));
        section(Key::UpdatesHeading, rows, cx)
    }

    fn offer_row(&self, cx: &App) -> Option<AnyElement> {
        let updates = Updates::global(cx)?;
        let u = updates.read(cx);
        let offer = u.offer()?.clone();
        let t = *Theme::of(cx);
        let c = t.colors;
        let progress = u.progress();
        let current = |key| {
            Text::new(key)
                .arg("current", self.version.clone())
                .resolve()
        };
        let version = Text::new(Key::AboutUpdateTitle).arg("version", offer.version.to_string());
        let (detail, failed) = match (progress, &offer.package) {
            (Progress::Failed(why), _) => (Text::new(failure_text(*why)).resolve(), true),
            (Progress::Downloading(_), Some(package)) => {
                let received = progress.received().unwrap_or(0);
                (progress_text(received, package.size), false)
            }
            (Progress::Restarting, _) => (Text::new(Key::UpdateRestarting).resolve(), false),
            (_, Some(_)) => (current(Key::AboutUpdateDesc), false),
            (_, None) => (current(Key::AboutUpdateByHand), false),
        };
        let by_itself = offer.package.is_some();
        let label = if by_itself {
            Key::UpdateNow
        } else {
            Key::UpdateDownload
        };
        let (act, page) = (updates.downgrade(), offer.clone());
        let button = Button::new("about-update-now", ButtonKind::Primary, Text::new(label))
            .disabled(progress.busy())
            .on_click(move |_, cx| {
                if by_itself {
                    act.update(cx, Updates::update_now).ok();
                } else {
                    open_page(&page, cx);
                }
            });
        let row = div()
            .debug_selector(|| "about-update".into())
            .py(px(10.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(tile(failed, &t))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .text_size(t.text.xs)
                    .text_color(if failed { c.text_danger } else { c.text_muted })
                    .child(
                        div()
                            .text_size(t.text.sm)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(version.resolve()),
                    )
                    .child(detail)
                    .child(link(
                        "about-see-new",
                        Key::UpdateSeeNew,
                        &offer.notes_url,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex_none()
                    .debug_selector(|| "about-update-now".into())
                    .child(button),
            );
        Some(row.into_any_element())
    }

    fn notes_section(&self, cx: &App) -> AnyElement {
        let releases = format!("{REPO_URL}/releases");
        let body = match &self.current {
            Some(release) => lines().child(release_notes::view("about-notes", &release.notes)),
            None => lines().child(link(
                "about-notes-missing",
                Key::AboutNotesMissing,
                &if is_release(&self.version) {
                    release_url(&self.version)
                } else {
                    releases
                },
                cx,
            )),
        };
        section(Key::AboutNotesFor, [body.into_any_element()], cx)
    }

    fn history_section(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let mut rows: Vec<AnyElement> = Vec::new();
        for (at, (release, open, focus)) in self.others.iter().enumerate() {
            let arrow = if *open {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            };
            let title = Text::new(Key::AboutVersion).arg("version", release.version.clone());
            let line = div()
                .id(("about-history", at))
                .debug_selector(move || format!("about-history-{at}"))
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
                .child(title.resolve())
                .on_click(cx.listener(move |this, _, _, cx| this.unfold(at, cx)))
                .on_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, _, cx| {
                    if matches!(ev.keystroke.key.as_str(), "enter" | "space") {
                        this.unfold(at, cx);
                        cx.stop_propagation();
                    }
                }));
            let notes = open.then(|| {
                let id = format!("about-history-notes-{at}");
                div()
                    .pl(px(22.))
                    .pb(px(8.))
                    .child(release_notes::view(SharedString::from(id), &release.notes))
            });
            rows.push(div().child(line).children(notes).into_any_element());
        }
        let all = format!("{REPO_URL}/releases");
        rows.push(
            lines()
                .when(self.others.is_empty(), |d| {
                    d.child(muted(Key::AboutHistoryEmpty, cx))
                })
                .child(link("about-full-history", Key::AboutFullHistory, &all, cx))
                .into_any_element(),
        );
        section(Key::AboutHistory, rows, cx)
    }

    fn unfold(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some((_, open, _)) = self.others.get_mut(at) {
            *open = !*open;
            cx.notify();
        }
    }

    fn licence_section(&self, cx: &App) -> AnyElement {
        let tree = if is_release(&self.version) {
            format!("{REPO_URL}/tree/v{}", self.version)
        } else {
            REPO_URL.to_owned()
        };
        let notices = match self.actions.third_party_notices() {
            Some(file) => {
                let open = move |_: &mut Window, cx: &mut App| cx.open_with_system(&file);
                Button::new(
                    "about-notices",
                    ButtonKind::Secondary,
                    Text::new(Key::AboutNotices),
                )
                .small()
                .on_click(open)
                .into_any_element()
            }
            None => muted(Key::AboutNoticesEmpty, cx),
        };
        let body = lines()
            .child(muted(Key::AboutLicenceText, cx))
            .child(link(
                "about-licence",
                Key::AboutLicenceLink,
                &format!("{REPO_URL}/blob/main/LICENSE"),
                cx,
            ))
            .child(link("about-source", Key::AboutSourceLink, &tree, cx))
            .child(muted(Key::AboutNoticesDesc, cx))
            .child(
                div()
                    .flex()
                    .debug_selector(|| "about-notices".into())
                    .child(notices),
            );
        section(Key::AboutLicenceSection, [body.into_any_element()], cx)
    }
}

/// "Check for updates" with how the last one went.
fn check_row(updates: &gpui::Entity<Updates>, cx: &App) -> AnyElement {
    let u = updates.read(cx);
    let answer = u.answer();
    let nothing = u.offer().is_none() && u.waits().is_none();
    let said = match answer {
        Answer::Checking => Some(Key::UpdatesChecking),
        Answer::Failed(_) => Some(Key::UpdatesFailed),
        Answer::Done if nothing => Some(Key::UpdatesUpToDate),
        Answer::Done | Answer::None => None,
    };
    let ask = updates.downgrade();
    let button = Button::new(
        "about-check-updates",
        ButtonKind::Secondary,
        Text::new(Key::UpdatesCheck),
    )
    .loading(answer == Answer::Checking)
    .on_click(move |_, cx| {
        ask.update(cx, Updates::check_now).ok();
    });
    let control = div()
        .debug_selector(|| "about-check-updates".into())
        .child(button);
    row(
        Key::UpdatesHeading,
        said.map(|key| Text::new(key).resolve()),
        control,
        cx,
    )
}

fn lines() -> gpui::Div {
    div()
        .py(px(10.))
        .flex()
        .flex_col()
        .items_start()
        .gap(px(6.))
}

fn muted(key: Key, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .text_size(t.text.sm)
        .text_color(t.colors.text_muted)
        .child(marked(Text::new(key).resolve(), cx))
        .into_any_element()
}

fn note(id: &'static str, text: Text, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    div()
        .debug_selector(move || id.into())
        .py(px(4.))
        .text_size(t.text.sm)
        .text_color(t.colors.text_warning)
        .child(text.resolve())
        .into_any_element()
}

/// A line that opens `url` in the browser.
pub(crate) fn link(id: &'static str, label: Key, url: &str, cx: &App) -> AnyElement {
    let t = Theme::of(cx);
    let c = t.colors;
    let url = url.to_owned();
    div()
        .id(id)
        .debug_selector(move || id.into())
        .tab_index(0)
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded(t.radius.sm)
        .text_size(t.text.sm)
        .text_color(c.text_link)
        .cursor_pointer()
        .hover(gpui::Styled::underline)
        .focus_visible(|s| s.bg(c.bg_active))
        .on_click(move |_, _, cx| cx.open_url(&url))
        .child(marked(Text::new(label).resolve(), cx))
        .child(
            icon(IconName::ExternalLink)
                .size(px(13.))
                .text_color(c.text_link),
        )
        .into_any_element()
}

impl Render for AboutPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .child(self.app_section(cx))
            .child(self.update_section(window, cx))
            .child(self.notes_section(cx))
            .child(self.history_section(window, cx))
            .child(self.licence_section(cx))
    }
}
