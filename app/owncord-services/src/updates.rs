//! Newer versions of the app (D-363): when to look for one, the offer the
//! bar and the About page show, and the way from "Update now" to the new
//! version starting. The app brings what checks and installs
//! ([`UpdateHost`]); a build that cannot update itself has none, and nothing
//! about updates shows.

use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Global, Task};
use owncord_client::updater::{Offer, ReadyUpdate, UpdateError, Verdict, Version};

/// From the start of the app to the first check: its window comes first.
const FIRST_CHECK: Duration = Duration::from_secs(3);
/// Between two checks.
const CHECK_EVERY: Duration = Duration::from_secs(4 * 60 * 60);
/// After a check that failed, up to [`RETRIES`] times: at least this long,
const RETRY_AFTER: Duration = Duration::from_secs(2 * 60);
/// and up to this much longer, so not every app asks at the same moment.
const RETRY_SPREAD_SECS: u64 = 3 * 60;
const RETRIES: u32 = 3;
/// How often the bar redraws while the update downloads.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// A checked update, waiting to be put in place.
pub trait Ready: Send {
    /// Puts it in place. Blocking. On an error the app is as it was.
    ///
    /// # Errors
    ///
    /// Why it was not.
    fn install(self: Box<Self>) -> Result<(), UpdateError>;
}

impl Ready for ReadyUpdate {
    fn install(self: Box<Self>) -> Result<(), UpdateError> {
        Self::install(*self)
    }
}

/// What checks for updates and installs them.
pub trait UpdateHost {
    /// Asks what is newest; `asked` says that the user did.
    fn check(&self, asked: bool, cx: &mut App) -> Task<Result<Verdict, UpdateError>>;

    /// Downloads and checks the package of `offer`.
    fn download(
        &self,
        offer: Offer,
        progress: Arc<AtomicU64>,
        cx: &mut App,
    ) -> Task<Result<Box<dyn Ready>, UpdateError>>;

    /// Whether the app may quit now. When it may not, this shows the user
    /// what has to be done first.
    fn may_quit(&self, cx: &mut App) -> bool;

    /// Quits, and starts the new version when it does not do so itself.
    fn restart(&self, cx: &mut App);
}

/// How the last check the user asked for went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Answer {
    /// Nobody asked since the page was opened.
    #[default]
    None,
    /// It runs.
    Checking,
    /// Nothing newer, or nothing that can be used yet.
    Done,
    /// It is not known whether there is something newer.
    Failed(UpdateError),
}

/// How far the update the user started is.
#[derive(Debug, Clone, Default)]
pub enum Progress {
    /// Not started.
    #[default]
    None,
    /// Downloading: the bytes that arrived.
    Downloading(Arc<AtomicU64>),
    /// Downloaded and checked, but the app could not quit yet.
    Waiting,
    /// In place, or the installer runs: the app is about to quit.
    Restarting,
    /// It did not work; the app is as it was.
    Failed(UpdateError),
}

impl Progress {
    /// Whether the update cannot be called off or started again now.
    #[must_use]
    pub fn busy(&self) -> bool {
        matches!(self, Self::Downloading(_) | Self::Restarting)
    }

    /// The bytes that arrived, while it downloads.
    #[must_use]
    pub fn received(&self) -> Option<u64> {
        match self {
            Self::Downloading(bytes) => Some(bytes.load(Ordering::Relaxed)),
            _ => None,
        }
    }
}

/// A newer version that has to wait for servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waits {
    /// The version as it will be offered.
    pub offer: Offer,
    /// The names of the servers it would not work with.
    pub servers: Vec<String>,
}

/// What the app knows about newer versions.
pub struct Updates {
    host: Rc<dyn UpdateHost>,
    offer: Option<Offer>,
    waits: Option<Waits>,
    /// It is too long ago that the release channel was heard.
    overdue: bool,
    answer: Answer,
    progress: Progress,
    /// The version whose bar the user closed.
    put_off: Option<Version>,
    ready: Option<Box<dyn Ready>>,
    /// The checks in the background; `None` while they are off.
    rounds: Option<Task<()>>,
    /// The check the user asked for.
    asking: Option<Task<()>>,
    /// The update under way.
    work: Option<Task<()>>,
}

struct Installed(Entity<Updates>);

impl Global for Installed {}

/// Lets the app update itself. No check runs before
/// [`Updates::set_background`].
pub fn init_updates(host: Rc<dyn UpdateHost>, cx: &mut App) -> Entity<Updates> {
    let updates = cx.new(|_| Updates {
        host,
        offer: None,
        waits: None,
        overdue: false,
        answer: Answer::None,
        progress: Progress::None,
        put_off: None,
        ready: None,
        rounds: None,
        asking: None,
        work: None,
    });
    cx.set_global(Installed(updates.clone()));
    updates
}

impl Updates {
    /// The app's updates; `None` when this build does not update itself.
    #[must_use]
    pub fn global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<Installed>().map(|i| i.0.clone())
    }

    /// The newer version that can be had.
    #[must_use]
    pub fn offer(&self) -> Option<&Offer> {
        self.offer.as_ref()
    }

    /// The offer the bar shows: not one the user closed, unless it is being
    /// installed.
    #[must_use]
    pub fn in_bar(&self) -> Option<&Offer> {
        self.offer.as_ref().filter(|offer| {
            !matches!(self.progress, Progress::None)
                || self.put_off.as_ref() != Some(&offer.version)
        })
    }

    /// The newer version that waits for servers.
    #[must_use]
    pub fn waits(&self) -> Option<&Waits> {
        self.waits.as_ref()
    }

    /// Whether nothing was heard of newer versions for so long that the app
    /// may be missing one, whoever asked.
    #[must_use]
    pub fn overdue(&self) -> bool {
        self.overdue
    }

    /// How the last check the user asked for went.
    #[must_use]
    pub fn answer(&self) -> Answer {
        self.answer
    }

    /// How far the update is.
    #[must_use]
    pub fn progress(&self) -> &Progress {
        &self.progress
    }

    /// Whether the app asks by itself.
    #[must_use]
    pub fn background(&self) -> bool {
        self.rounds.is_some()
    }

    /// Turns the checks in the background on or off. On, the first one runs
    /// [`FIRST_CHECK`] later.
    pub fn set_background(&mut self, on: bool, cx: &mut Context<Self>) {
        if !on {
            self.rounds = None;
        } else if self.rounds.is_none() {
            self.rounds = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(FIRST_CHECK).await;
                let mut failed = 0;
                loop {
                    let Ok(check) =
                        this.update(cx, |this, cx| Rc::clone(&this.host).check(false, cx))
                    else {
                        return;
                    };
                    let result = check.await;
                    let ok = result.is_ok();
                    if this.update(cx, |this, cx| this.learn(result, cx)).is_err() {
                        return;
                    }
                    let wait = if ok || failed == RETRIES {
                        failed = 0;
                        CHECK_EVERY
                    } else {
                        failed += 1;
                        RETRY_AFTER + Duration::from_secs(fastrand::u64(0..=RETRY_SPREAD_SECS))
                    };
                    cx.background_executor().timer(wait).await;
                }
            }));
        }
    }

    /// Takes in what a check found. One that failed says nothing, so what
    /// was known stays; so does an offer that is being installed.
    fn learn(&mut self, result: Result<Verdict, UpdateError>, cx: &mut Context<Self>) {
        let overdue = result == Err(UpdateError::Expired);
        if self.overdue != overdue && (result.is_ok() || overdue) {
            self.overdue = overdue;
            cx.notify();
        }
        let Ok(verdict) = result else { return };
        if self.progress.busy() || self.ready.is_some() {
            return;
        }
        let (offer, waits) = match verdict {
            Verdict::Offer(offer) => (Some(offer), None),
            Verdict::WaitsForServers { offer, servers } => (None, Some(Waits { offer, servers })),
            Verdict::UpToDate => (None, None),
            // Not this install's turn: an offer the user asked for stays.
            Verdict::LaterInRollout => return,
        };
        if self.offer != offer {
            self.progress = Progress::None;
        }
        self.offer = offer;
        self.waits = waits;
        cx.notify();
    }

    /// The user asks whether there is a newer version. An offer they put off
    /// shows again.
    pub fn check_now(&mut self, cx: &mut Context<Self>) {
        if self.answer == Answer::Checking {
            return;
        }
        self.answer = Answer::Checking;
        self.put_off = None;
        cx.notify();
        let check = self.host.check(true, cx);
        self.asking = Some(cx.spawn(async move |this, cx| {
            let result = check.await;
            this.update(cx, |this, cx| {
                this.answer = result
                    .as_ref()
                    .map_or_else(|e| Answer::Failed(*e), |_| Answer::Done);
                this.learn(result, cx);
                cx.notify();
            })
            .ok();
        }));
    }

    /// The page with the answer closed: the next one starts without it.
    pub fn forget_answer(&mut self) {
        if self.answer != Answer::Checking {
            self.answer = Answer::None;
        }
    }

    /// The user closed the bar: it stays away until the app starts again, a
    /// newer version is offered or they ask.
    pub fn put_off(&mut self, cx: &mut Context<Self>) {
        if !self.progress.busy() {
            self.put_off = self.offer.as_ref().map(|o| o.version.clone());
            if matches!(self.progress, Progress::Failed(_)) {
                self.progress = Progress::None;
            }
            cx.notify();
        }
    }

    /// Downloads the offered version, puts it in place and starts it. Also
    /// goes on where a try before stopped.
    pub fn update_now(&mut self, cx: &mut Context<Self>) {
        if self.progress.busy() {
            return;
        }
        if self.ready.is_some() {
            self.finish(cx);
            return;
        }
        let Some(offer) = self.offer.clone().filter(|o| o.package.is_some()) else {
            return;
        };
        let bytes = Arc::new(AtomicU64::new(0));
        self.progress = Progress::Downloading(Arc::clone(&bytes));
        cx.notify();
        let download = self.host.download(offer, bytes, cx);
        let redraw = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS_EVERY).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        self.work = Some(cx.spawn(async move |this, cx| {
            let result = download.await;
            drop(redraw);
            this.update(cx, |this, cx| match result {
                Ok(ready) => {
                    this.ready = Some(ready);
                    this.finish(cx);
                }
                Err(e) => this.failed(e, cx),
            })
            .ok();
        }));
    }

    /// Takes the version that waits for servers, for a user whose server
    /// already refuses this one.
    pub fn update_anyway(&mut self, cx: &mut Context<Self>) {
        if let Some(waits) = self.waits.take() {
            self.offer = Some(waits.offer);
        }
        self.update_now(cx);
    }

    fn failed(&mut self, why: UpdateError, cx: &mut Context<Self>) {
        self.progress = Progress::Failed(why);
        cx.notify();
    }

    /// Puts the downloaded version in place and restarts, when the app may
    /// quit: an installer that was started waits only so long for that.
    fn finish(&mut self, cx: &mut Context<Self>) {
        self.progress = Progress::Waiting;
        cx.notify();
        if !self.host.may_quit(cx) {
            return;
        }
        let Some(ready) = self.ready.take() else {
            return;
        };
        self.progress = Progress::Restarting;
        let install = cx
            .background_executor()
            .spawn(async move { ready.install() });
        self.work = Some(cx.spawn(async move |this, cx| {
            let result = install.await;
            this.update(cx, |this, cx| match result {
                Ok(()) => {
                    let host = Rc::clone(&this.host);
                    cx.defer(move |cx| host.restart(cx));
                }
                Err(e) => this.failed(e, cx),
            })
            .ok();
        }));
    }
}
