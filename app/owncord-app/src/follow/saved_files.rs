//! Names the saved files this run does not write: damaged ones, and those of
//! a newer version (docs/architecture/11-storage.md 11.2). The sign-in screen names some
//! of them too, but a sign-in at launch passes it by.

use std::path::Path;

use gpui::{App, Entity, Subscription};
use owncord_client::persistence::LoadProblem;
use owncord_ui::{Key, Text, Toast, ToastKind};
use owncord_viewmodel::ViewModels;

/// Shows one message, until it is closed, when the first server shows.
/// `None` when every file is in use.
pub(crate) fn follow(
    problems: &[LoadProblem],
    models: &Entity<ViewModels>,
    cx: &mut App,
) -> Option<Subscription> {
    let mut says = Some(says(problems)?);
    let navigator = models.read(cx).navigator.clone();
    Some(cx.observe(&navigator, move |navigator, cx| {
        if navigator.read(cx).session().is_some()
            && let Some(says) = says.take()
        {
            Toast::new(ToastKind::Warning, says).sticky().show(cx);
        }
    }))
}

fn says(problems: &[LoadProblem]) -> Option<Text> {
    let folder = problems.first()?.path.parent().unwrap_or(Path::new(""));
    let files: Vec<_> = (problems.iter())
        .filter_map(|p| Some(p.path.file_name()?.to_string_lossy()))
        .collect();
    let text = Text::new(Key::SavedFilesUnused)
        .arg("files", files.join(", "))
        .arg("folder", folder.display().to_string());
    Some(text)
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use gpui::{AppContext as _, TestAppContext};
    use owncord_client::persistence::{LoadIssue, SavedDoc};
    use owncord_client::types::SessionId;
    use owncord_ui::toast::shown;
    use owncord_viewmodel::TimeZone;

    use super::*;

    /// One message names every file, when the first server shows and not
    /// again with the next.
    #[gpui::test]
    fn the_first_server_shows_with_one_message_about_the_files(cx: &mut TestAppContext) {
        cx.update(owncord_ui::init);
        let models =
            cx.update(|cx| cx.new(|cx| ViewModels::new(cx, TimeZone::UTC, Rc::new(|_| {}))));
        let problem = |doc, issue, name: &str| LoadProblem {
            doc,
            issue,
            path: Path::new("data").join(name),
        };
        let problems = [
            problem(SavedDoc::Layout, LoadIssue::Newer, "layout.json"),
            problem(SavedDoc::Games, LoadIssue::Unreadable, "games.json"),
        ];
        assert!(cx.update(|cx| follow(&[], &models, cx)).is_none());
        let _follow = cx.update(|cx| follow(&problems, &models, cx));
        let said = |cx: &mut TestAppContext| cx.update(|cx| shown(cx));
        assert!(said(cx).is_empty());
        for session in [1, 2] {
            cx.update(|cx| {
                let navigator = models.read(cx).navigator.clone();
                navigator.update(cx, |n, cx| {
                    n.open_server(SessionId::new(session).unwrap());
                    cx.notify();
                });
            });
            cx.run_until_parked();
            let said = said(cx);
            assert_eq!((said.len(), said[0].count), (1, 1));
            assert!(said[0].message.contains("layout.json, games.json"));
        }
    }
}
