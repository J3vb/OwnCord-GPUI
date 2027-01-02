//! The saved files the app runs without: levels, layout, volumes, sites,
//! themes and games.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use owncord_persist::{
    Access, AppPaths, DocFile, Document, GamesFile, PersistError, PlayersFile, ThemePictureDir,
};

use super::{DebouncedSaver, DocSink, Finish, LoadIssue, LoadProblem, Outbox, SavedDoc, problem};
use crate::games::GameStore;
use crate::layout::{LayoutFile, LayoutSink};
use crate::notify_choices::NotifyChoices;
use crate::peer_volumes::PeerVolumeStore;
use crate::players::PlayerStore;
use crate::saved_choices::ChoicesSink;
use crate::themes::{ThemePictures, ThemeStore};
use crate::trusted_sites::TrustedSites;

/// A document the app runs without. One that does not load, and one from a
/// newer version, is left as it is: changes last for this run only, which
/// [`super::Persistence::problems`] says.
fn load_or_go_without<T: Document>(
    doc: SavedDoc,
    path: PathBuf,
    problems: &mut Vec<LoadProblem>,
) -> Option<DocFile<T>> {
    match DocFile::<T>::load(&path) {
        Ok(file) => {
            if file.access() != Access::ReadWrite {
                tracing::warn!(
                    ?doc,
                    "a saved file is from a newer version; not saved this run"
                );
                problems.push(problem(doc, LoadIssue::Newer, path));
            }
            Some(file)
        }
        Err(e) => {
            tracing::warn!(?doc, error = %e, "a saved file was not loaded; it is left as it is");
            let issue = match e {
                PersistError::NewerVersion { .. } => LoadIssue::Newer,
                _ => LoadIssue::Unreadable,
            };
            problems.push(problem(doc, issue, path));
            None
        }
    }
}

/// The saved notification choices.
pub(super) fn load_notify_choices(
    path: PathBuf,
    outbox: &Arc<Outbox>,
    problems: &mut Vec<LoadProblem>,
) -> NotifyChoices {
    load_or_go_without(SavedDoc::NotifyChoices, path, problems)
        .map(|doc| choices(doc, outbox))
        .map_or_else(NotifyChoices::default, |(file, sink)| {
            NotifyChoices::new(file, sink)
        })
}

/// The saved window layout, and where its changes are saved.
pub(super) fn load_layout(
    path: PathBuf,
    outbox: &Arc<Outbox>,
    savers: &mut Vec<Arc<dyn Finish>>,
    problems: &mut Vec<LoadProblem>,
) -> (LayoutFile, Option<Arc<dyn LayoutSink>>) {
    let Some(doc) = load_or_go_without::<LayoutFile>(SavedDoc::Layout, path, problems) else {
        return (LayoutFile::default(), None);
    };
    let file = doc.value.clone();
    let saver = debounced(doc, outbox, savers);
    (file, saver.map(|s| s as Arc<dyn LayoutSink>))
}

/// The saved call volumes.
pub(super) fn load_peer_volumes(
    path: PathBuf,
    outbox: &Arc<Outbox>,
    savers: &mut Vec<Arc<dyn Finish>>,
    problems: &mut Vec<LoadProblem>,
) -> PeerVolumeStore {
    load_or_go_without(SavedDoc::Volumes, path, problems)
        .map(|doc| debounced_choices(doc, outbox, savers))
        .map_or_else(PeerVolumeStore::default, |(file, sink)| {
            PeerVolumeStore::new(file, sink)
        })
}

/// The trusted sites.
pub(super) fn load_trusted_sites(
    path: PathBuf,
    outbox: &Arc<Outbox>,
    savers: &mut Vec<Arc<dyn Finish>>,
    problems: &mut Vec<LoadProblem>,
) -> TrustedSites {
    load_or_go_without(SavedDoc::TrustedSites, path, problems)
        .map(|doc| debounced_choices(doc, outbox, savers))
        .map_or_else(TrustedSites::default, |(file, sink)| {
            TrustedSites::new(file, sink)
        })
}

/// The user's own themes; without their pictures when nothing is saved.
pub(super) fn load_themes(
    paths: &AppPaths,
    outbox: &Arc<Outbox>,
    problems: &mut Vec<LoadProblem>,
) -> ThemeStore {
    let Some(doc) = load_or_go_without(SavedDoc::Themes, paths.themes_file(), problems) else {
        return ThemeStore::default();
    };
    let (file, sink) = choices(doc, outbox);
    let saved = sink.is_some();
    let themes = ThemeStore::new(file, sink);
    if saved {
        let pictures = ThemePictureDir::new(paths.theme_pictures_dir());
        themes.with_pictures(ThemePictures::new(pictures))
    } else {
        themes
    }
}

/// What the user decided about their games. Which ones are hidden is not
/// known when that does not load, so none is shared.
pub(super) fn load_games(
    paths: &AppPaths,
    outbox: &Arc<Outbox>,
    problems: &mut Vec<LoadProblem>,
) -> GameStore {
    let path = paths.games_file();
    load_or_go_without::<GamesFile>(SavedDoc::Games, path, problems)
        .map(|doc| choices(doc, outbox))
        .map_or_else(GameStore::unread, |(file, sink)| GameStore::new(file, sink))
}

/// What the user decided about their media players; as with the games, none is
/// shared when that does not load.
pub(super) fn load_players(
    paths: &AppPaths,
    outbox: &Arc<Outbox>,
    problems: &mut Vec<LoadProblem>,
) -> PlayerStore {
    let path = paths.players_file();
    load_or_go_without::<PlayersFile>(SavedDoc::Players, path, problems)
        .map(|doc| choices(doc, outbox))
        .map_or_else(PlayerStore::unread, |(file, sink)| {
            PlayerStore::new(file, sink)
        })
}

/// Where the changes of a loaded file go.
type Sink<T> = Arc<dyn ChoicesSink<T>>;

/// The choices of a loaded file, and where their changes go: nowhere for one
/// from a newer version.
fn choices<T: Document + Clone + Send + 'static>(
    doc: DocFile<T>,
    outbox: &Arc<Outbox>,
) -> (T, Option<Sink<T>>) {
    let file = doc.value.clone();
    let sink = (doc.access() == Access::ReadWrite).then(|| {
        Arc::new(DocSink {
            doc: Mutex::new(doc),
            outbox: Arc::clone(outbox),
        }) as Sink<T>
    });
    (file, sink)
}

/// As [`choices`], for changes that come many at a time.
fn debounced_choices<T: Document + Clone + Send + 'static>(
    doc: DocFile<T>,
    outbox: &Arc<Outbox>,
    savers: &mut Vec<Arc<dyn Finish>>,
) -> (T, Option<Sink<T>>) {
    let file = doc.value.clone();
    let saver = debounced(doc, outbox, savers);
    (file, saver.map(|s| s as Sink<T>))
}

/// The saver of a loaded file, which the quit step finishes; `None` for one
/// from a newer version.
pub(super) fn debounced<T: Document + Send + 'static>(
    doc: DocFile<T>,
    outbox: &Arc<Outbox>,
    savers: &mut Vec<Arc<dyn Finish>>,
) -> Option<Arc<DebouncedSaver<T>>> {
    if doc.access() != Access::ReadWrite {
        return None;
    }
    let saver = DebouncedSaver::spawn(doc, outbox);
    savers.push(Arc::clone(&saver) as Arc<dyn Finish>);
    Some(saver)
}
