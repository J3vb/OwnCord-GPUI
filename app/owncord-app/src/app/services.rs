//! Starts the services the features read, in the order they need.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Entity, Task};
use owncord_client::last_run::LeftRun;
use owncord_client::platform as os;
use owncord_client::{ClientHandle, Persistence};
use owncord_viewmodel::ViewModels;

use crate::app::screens::build_models;
use crate::process::logging::Logs;

/// Starts the services of `owncord-services` and builds the view models they
/// follow. The tasks keep the look of times, pictures and texts in step with
/// the settings.
pub(super) fn start(
    handle: &ClientHandle,
    persistence: &Persistence,
    logs: &Logs,
    left: Option<Option<LeftRun>>,
    cx: &mut App,
) -> (Entity<ViewModels>, [Task<()>; 2]) {
    owncord_services::init_pictures(handle.media_fetch(), cx);
    owncord_services::init_text_files(handle.text_fetch(), cx);
    owncord_services::init_downloads(handle.file_saver(), cx);
    owncord_services::init_uploads(std::sync::Arc::new(handle.uploads()), cx);
    let uploads = handle.uploads();
    owncord_services::init_picture_upload(
        std::rc::Rc::new(move |session, place, picture| {
            uploads.set_picture(session, place, picture)
        }),
        cx,
    );
    owncord_services::init_gifs(std::rc::Rc::new(handle.clone()), cx);
    let consent = handle.consent();
    consent.set_profiles(Arc::clone(&persistence.profiles));
    owncord_services::init_external_content(consent, cx);
    owncord_services::init_trusted_sites(Arc::clone(&persistence.trusted_sites), cx);
    crate::actions::certificates::init(persistence, handle.clone(), cx);
    owncord_services::init_videos(handle.video_fetch(), cx);
    owncord_services::init_clips(
        handle.clip_fetch(),
        std::sync::Arc::new(crate::voice::ClipDevice),
        cx,
    );
    let microphone = crate::voice::MessageMicrophone(handle.settings());
    owncord_services::init_recording(std::sync::Arc::new(microphone), cx);
    #[cfg(windows)]
    if let Some((paths, _)) = persistence.disk() {
        crate::desktop::youtube::start(paths.cache_dir().join("player"), cx);
    }
    let models = build_models(handle, cx);
    owncord_services::follow_reconnects(&models, cx);
    owncord_services::forget_left_pictures(&models, cx);
    owncord_services::gifs::follow_sessions(&models, cx);
    let times = models.read(cx).times.clone();
    let followed = [
        crate::follow::time_format::follow(&times, handle.settings(), os::region(), cx),
        crate::follow::text_images::follow(handle.settings(), models.downgrade(), cx),
    ];
    crate::follow::streamer::start(handle.settings(), &models, cx);
    let about = (handle.clone(), Arc::clone(&persistence.profiles));
    let dir = logs.dir.clone();
    owncord_services::init_support(
        Rc::new(move |tests| {
            crate::actions::settings::report_parts(&about.0, &about.1, dir.clone(), tests)
        }),
        left.flatten(),
        cx,
    );
    owncord_services::init_games(Arc::clone(&persistence.games), handle, &models, cx);
    owncord_services::init_music(Arc::clone(&persistence.players), handle, &models, cx);
    (models, followed)
}
