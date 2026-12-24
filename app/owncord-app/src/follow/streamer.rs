//! Streamer mode's wiring: the settings, the call and the look for a
//! streaming program go into [`Automatic`], and what comes out goes to every
//! screen (`owncord_ui::streamer`) and to the notices. The program list is
//! read only while the user wants it. After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/streamer-mode/{streamerAuto,streamerToggle}.ts`.

use std::sync::Arc;

use gpui::{App, Entity, Global, Task};
use owncord_client::settings::registry;
use owncord_client::streamer::{Automatic, Reasons, SEES_PROGRAMS, streaming_program_runs};
use owncord_client::types::ScreenShareState;
use owncord_client::{SettingGroup, SettingValue, SettingsStore};
use owncord_services::programs::{ProgramWatch, Seen, watch_programs};
use owncord_ui::{Key, Text, Toast, ToastKind, streamer};
use owncord_viewmodel::ViewModels;

struct Streamer {
    settings: Arc<SettingsStore>,
    models: Entity<ViewModels>,
    automatic: Automatic,
    /// Looks now and then, while the user wants it.
    looking: Option<ProgramWatch>,
    /// The last look found one.
    found: bool,
    /// Waits for the end of the time it holds on.
    holding: Option<Task<()>>,
    /// Follows the settings.
    _changes: Task<()>,
}

impl Global for Streamer {}

/// Starts it for the app's life.
pub fn start(settings: Arc<SettingsStore>, models: &Entity<ViewModels>, cx: &mut App) {
    let changes = settings.subscribe(SettingGroup::App);
    let changes = owncord_bridge::follow(changes, cx, |_, cx| follow(cx));
    cx.set_global(Streamer {
        settings,
        models: models.clone(),
        automatic: Automatic::default(),
        looking: None,
        found: false,
        holding: None,
        _changes: changes,
    });
    let call = models.read(cx).call_grid.clone();
    cx.observe(&call, |_, cx| follow(cx)).detach();
    let voice = models.read(cx).voice.clone();
    cx.observe(&voice, |_, cx| follow(cx)).detach();
    follow(cx);
}

/// Takes everything as it is now.
fn follow(cx: &mut App) {
    let Some(state) = cx.try_global::<Streamer>() else {
        return;
    };
    let group = state.settings.group(SettingGroup::App);
    let on_obs = SEES_PROGRAMS && group.bool(registry::STREAMER_ON_OBS);
    if on_obs != state.looking.is_some() {
        // Dropping the watch drops an answer that is still on its way.
        let looking = on_obs.then(|| watch_programs(look_for_streaming, cx));
        let state = cx.global_mut::<Streamer>();
        state.looking = looking;
        state.found = false;
    }
    let state = cx.global::<Streamer>();
    let models = state.models.read(cx);
    // What this app sends counts, also before or without the server's word.
    let sends = models.voice.read(cx).screen() != ScreenShareState::Off;
    let reasons = Reasons {
        sharing: sends || models.call_grid.read(cx).sharing().0,
        on_share: group.bool(registry::STREAMER_ON_SHARE),
        obs: state.found,
        on_obs,
    };
    let now = cx.background_executor().now();
    let state = cx.global_mut::<Streamer>();
    state.automatic.update(reasons, now);
    let (automatic, until) = (state.automatic.on(), state.automatic.until());
    let holding = until.map(|until| {
        let wait = cx.background_executor().timer(until - now);
        cx.spawn(async move |cx| {
            wait.await;
            cx.update(|cx| {
                // The task that runs this: dropped last.
                let spent = cx.global_mut::<Streamer>().holding.take();
                follow(cx);
                drop(spent);
            });
        })
    });
    cx.global_mut::<Streamer>().holding = holding;
    show(automatic || group.bool(registry::STREAMER_MODE), cx);
}

fn look_for_streaming(seen: Seen, cx: &mut App) -> Task<()> {
    let found = cx
        .background_executor()
        .spawn(async move { seen.is_some_and(|all| streaming_program_runs(&all)) });
    cx.spawn(async move |cx| {
        let found = found.await;
        cx.update(|cx| {
            cx.global_mut::<Streamer>().found = found;
            follow(cx);
        });
    })
}

fn show(on: bool, cx: &mut App) {
    if streamer::on(cx) != on {
        streamer::set(on, cx);
        // The rows of a chat are drawn again only when asked to.
        let models = cx.global::<Streamer>().models.clone();
        models.update(cx, |m, cx| m.redraw_windows(cx));
    }
}

/// The key: flips the user's own switch and says what came of it.
pub fn toggle(cx: &mut App) {
    let Some(settings) = cx.try_global::<Streamer>().map(|s| Arc::clone(&s.settings)) else {
        return;
    };
    let on = !settings.bool(registry::STREAMER_MODE);
    settings
        .set(registry::STREAMER_MODE, SettingValue::Bool(on))
        .ok();
    follow(cx);
    let said = match (on, streamer::on(cx)) {
        (true, _) => Key::StreamerToastOn,
        (false, false) => Key::StreamerToastOff,
        (false, true) => Key::StreamerToastStays,
    };
    Toast::new(ToastKind::Info, Text::new(said)).show(cx);
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::TestAppContext;
    use owncord_client::platform::programs::Program;
    use owncord_client::streamer::HOLD;
    use owncord_services::programs::{LOOK_EVERY, set_program_look};
    use owncord_viewmodel::fixtures;

    use super::*;

    /// A streaming program that a test starts and ends, and how often the
    /// app looked.
    #[derive(Clone, Default)]
    struct Computer(Rc<Cell<bool>>, Rc<Cell<u32>>);

    fn started(cx: &mut TestAppContext) -> (Arc<SettingsStore>, Computer) {
        let store = Arc::new(SettingsStore::new());
        let computer = Computer::default();
        let (settings, seen) = (Arc::clone(&store), computer.clone());
        cx.update(|cx| {
            let models = fixtures::models(cx);
            let obs = Program {
                paths: vec!["/usr/bin/obs".into()],
                command: String::new(),
                started_at_ms: None,
            };
            let look = move |_: &App| {
                seen.1.set(seen.1.get() + 1);
                let running = seen.0.get().then(|| obs.clone());
                Task::ready(Some(running.into_iter().collect()))
            };
            set_program_look(look, cx);
            start(settings, &models, cx);
        });
        cx.run_until_parked();
        (store, computer)
    }

    fn on(cx: &mut TestAppContext) -> bool {
        cx.run_until_parked();
        cx.update(|cx| streamer::on(cx))
    }

    fn set(store: &SettingsStore, key: &str, on: bool) {
        store.set(key, SettingValue::Bool(on)).unwrap();
    }

    #[gpui::test]
    fn it_follows_a_streaming_program_and_holds_on_after_it(cx: &mut TestAppContext) {
        let (store, computer) = started(cx);
        assert!(!on(cx));
        computer.0.set(true);
        cx.executor().advance_clock(LOOK_EVERY);
        assert!(on(cx));
        computer.0.set(false);
        cx.executor().advance_clock(LOOK_EVERY);
        assert!(on(cx), "it holds on");
        cx.executor().advance_clock(HOLD);
        assert!(!on(cx));

        // What the user switched on stays when the reason goes.
        set(&store, registry::STREAMER_MODE, true);
        assert!(on(cx));
        cx.executor().advance_clock(LOOK_EVERY + HOLD);
        assert!(on(cx));
    }

    /// Edge case: the switch goes off while a program was found; it counts
    /// at once, and nothing looks at the programs any more.
    #[gpui::test]
    fn the_switch_ends_it_at_once_and_stops_the_looking(cx: &mut TestAppContext) {
        let (store, computer) = started(cx);
        computer.0.set(true);
        cx.executor().advance_clock(LOOK_EVERY);
        assert!(on(cx));
        set(&store, registry::STREAMER_ON_OBS, false);
        assert!(!on(cx));
        let looked = computer.1.get();
        cx.executor().advance_clock(LOOK_EVERY * 4);
        assert!(!on(cx));
        assert_eq!(computer.1.get(), looked);
        set(&store, registry::STREAMER_ON_OBS, true);
        assert!(on(cx), "it looks at once");
    }

    /// The app's own share counts before a server says that it runs.
    #[gpui::test]
    fn it_follows_the_share_of_this_app(cx: &mut TestAppContext) {
        use std::time::Instant;

        use owncord_client::types::{ChannelId, SessionId};
        use owncord_client::voice::{CallStatus, Resumes};

        let (_store, _) = started(cx);
        let models = cx.update(|cx| cx.global::<Streamer>().models.clone());
        let joining = |screen| CallStatus::Joining {
            session: SessionId::new(1).unwrap(),
            channel: ChannelId::new(2).unwrap(),
            moved: false,
            resumes: Resumes {
                screen,
                ..Resumes::default()
            },
        };
        for screen in [false, true] {
            models.update(cx, |m, cx| {
                m.set_call_status(joining(screen), Instant::now(), cx);
            });
            assert_eq!(on(cx), screen);
        }
        models.update(cx, |m, cx| {
            m.set_call_status(CallStatus::Idle, Instant::now(), cx)
        });
        cx.executor().advance_clock(HOLD);
        assert!(!on(cx));
    }

    #[gpui::test]
    fn the_key_flips_the_users_own_switch_only(cx: &mut TestAppContext) {
        owncord_ui::testing::init(cx);
        let (store, computer) = started(cx);
        cx.update(toggle);
        assert!(on(cx) && store.bool(registry::STREAMER_MODE));
        computer.0.set(true);
        cx.executor().advance_clock(LOOK_EVERY);
        cx.update(toggle);
        assert!(!store.bool(registry::STREAMER_MODE));
        assert!(on(cx), "the program still runs");
    }
}
