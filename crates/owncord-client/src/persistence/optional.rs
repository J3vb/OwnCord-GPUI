//! The saved files the app runs without: levels, layout, volumes, sites,
//! themes and games.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use owncord_persist::{
    Access, AppPaths, DocFile, Document, GamesFile, NotifyChoicesFile, PeerVolumeFile,
    PersistError, PlayersFile, ThemePictureDir, ThemesFile, TrustedSitesFile,
};

use super::{DebouncedSaver, DocSink, LoadIssue, LoadProblem, Outbox, SavedDoc, problem};
use crate::games::GameStore;
use crate::layout::LayoutFile;
use crate::notify_choices::{NotifyChoices, NotifyChoicesSink};
use crate::peer_volumes::{PeerVolumeSink, PeerVolumeStore};
use crate::players::PlayerStore;
use crate::saved_choices::ChoicesSink;
use crate::themes::{ThemePictures, ThemeStore};
use crate::trusted_sites::{TrustedSites, TrustedSitesSink};

/// A document the app runs without. One that does not load, and one from a
/// newer version, is left as it is: changes last for this run only, which
/// [`super::Persistence::problems`] says.
fn load_or_go_without<T: Document>(
    doc: SavedDoc,
    path: PathBuf,
    load: impl FnOnce(&Path) -> Result<DocFile<T>, PersistError>,
    problems: &mut Vec<LoadProblem>,
) -> Option<DocFile<T>> {
    match load(&path) {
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
    let kind = SavedDoc::NotifyChoices;
    let Some(doc) = load_or_go_without(kind, path, NotifyChoicesFile::load, problems) else {
        return NotifyChoices::default();
    };
    let file = doc.value.clone();
    let sink = (doc.access() == Access::ReadWrite).then(|| {
        Arc::new(DocSink {
            doc: Mutex::new(doc),
            outbox: Arc::clone(outbox),
        }) as Arc<dyn NotifyChoicesSink>
    });
    NotifyChoices::new(file, sink)
}

/// The saved window layout.
pub(super) fn load_layout(
    path: PathBuf,
    outbox: &Arc<Outbox>,
    problems: &mut Vec<LoadProblem>,
) -> (LayoutFile, Option<Arc<DebouncedSaver<LayoutFile>>>) {
    let Some(doc) = load_or_go_without(SavedDoc::Layout, path, LayoutFile::load, problems) else {
        return (LayoutFile::default(), None);
    };
    let file = doc.value.clone();
    let saver = (doc.access() == Access::ReadWrite).then(|| DebouncedSaver::spawn(doc, outbox));
    (file, saver)
}

/// The saved call volumes.
pub(super) fn load_peer_volumes(
    path: PathBuf,
    outbox: &Arc<Outbox>,
    problems: &mut Vec<LoadProblem>,
) -> (PeerVolumeStore, Option<Arc<DebouncedSaver<PeerVolumeFile>>>) {
    let Some(doc) = load_or_go_without(SavedDoc::Volumes, path, PeerVolumeFile::load, problems)
    else {
        return (PeerVolumeStore::default(), None);
    };
    let file = doc.value.clone();
    let saver = (doc.access() == Access::ReadWrite).then(|| DebouncedSaver::spawn(doc, outbox));
    let sink = saver
        .as_ref()
        .map(|s| Arc::clone(s) as Arc<dyn PeerVolumeSink>);
    (PeerVolumeStore::new(file, sink), saver)
}

/// The trusted sites.
pub(super) fn load_trusted_sites(
    path: PathBuf,
    outbox: &Arc<Outbox>,
    problems: &mut Vec<LoadProblem>,
) -> (TrustedSites, Option<Arc<DebouncedSaver<TrustedSitesFile>>>) {
    let kind = SavedDoc::TrustedSites;
    let Some(doc) = load_or_go_without(kind, path, TrustedSitesFile::load, problems) else {
        return (TrustedSites::default(), None);
    };
    let file = doc.value.clone();
    let saver = (doc.access() == Access::ReadWrite).then(|| DebouncedSaver::spawn(doc, outbox));
    let sink = saver
        .as_ref()
        .map(|s| Arc::clone(s) as Arc<dyn TrustedSitesSink>);
    (TrustedSites::new(file, sink), saver)
}

/// The user's own themes.
pub(super) fn load_themes(
    paths: &AppPaths,
    outbox: &Arc<Outbox>,
    problems: &mut Vec<LoadProblem>,
) -> ThemeStore {
    let path = paths.themes_file();
    let Some(doc) = load_or_go_without(SavedDoc::Themes, path, ThemesFile::load, problems) else {
        return ThemeStore::default();
    };
    let file = doc.value.clone();
    if doc.access() != Access::ReadWrite {
        return ThemeStore::new(file, None);
    }
    let sink = Arc::new(DocSink {
        doc: Mutex::new(doc),
        outbox: Arc::clone(outbox),
    });
    let pictures = ThemePictureDir::new(paths.theme_pictures_dir());
    ThemeStore::new(file, Some(sink)).with_pictures(ThemePictures::new(pictures))
}

/// What the user decided about their games. Which ones are hidden is not
/// known when that does not load, so none is shared.
pub(super) fn load_games(
    paths: &AppPaths,
    outbox: &Arc<Outbox>,
    problems: &mut Vec<LoadProblem>,
) -> GameStore {
    let path = paths.games_file();
    load_or_go_without(SavedDoc::Games, path, GamesFile::load, problems)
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
    load_or_go_without(SavedDoc::Players, path, PlayersFile::load, problems)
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
