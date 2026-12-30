//! How the session task is built, and what it tells the outside: deltas, alerts
//! and its connection state.

use crate::delta::{DeltaGroup, DeltaKind, Rev};
use crate::session::{
    AlertMemory, Backoff, ConnectionState, HISTORY_QUEUE, LiveAlert, PendingActions, ReplayGate,
    SeqState, SessionCommand, SessionCounters, SessionParams, Subscriptions, Task, VisiblePanes,
    actions, calls,
};
use crate::state::DomainState;
use owncord_proto::payloads::Auth;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// Nothing but what the last run left unsent.
fn starting_state(unsent: Option<crate::outbox::Unsent>) -> DomainState {
    let mut domain = DomainState::new();
    if let Some(unsent) = unsent {
        domain.outbox_mut().restore(unsent);
    }
    domain
}

impl Task {
    pub(super) fn new(
        p: SessionParams,
        commands: mpsc::Receiver<SessionCommand>,
        state_tx: watch::Sender<ConnectionState>,
        stop: CancellationToken,
        kill: CancellationToken,
        counters: Arc<SessionCounters>,
    ) -> Self {
        let (history_tx, history_rx) = mpsc::channel(HISTORY_QUEUE);
        let (page_tx, page_rx) = mpsc::channel(HISTORY_QUEUE);
        let (dm_tx, dm_rx) = mpsc::channel(HISTORY_QUEUE);
        let (lists_tx, lists_rx) = mpsc::channel(4);
        let (act_tx, act_rx) = mpsc::channel(HISTORY_QUEUE);
        let limits = actions::call_limits();
        let now = Instant::now();
        let seed = p.warm.as_ref().and_then(|w| w.seed.clone());
        Self {
            id: p.session_id,
            token: p.token,
            identity_key: p
                .identity_public_key
                .filter(|k| Auth::identity_key_is_valid(k)),
            backoff: Backoff::new(p.config.backoff_base, p.config.backoff_cap),
            first_auth: p.first_sign_in.then(|| (now, now + p.config.first_auth)),
            cfg: p.config,
            connector: p.connector,
            history: p.history,
            dms: p.dms,
            profile_source: p.profile_source,
            privacy_source: p.privacy_source,
            channels_source: p.channels_source,
            shown_panes: VisiblePanes::default(),
            consents_withdrawn: HashMap::new(),
            dm_tx,
            dm_rx,
            assets: p.assets,
            lists_tx,
            lists_rx,
            presence: crate::session::PresenceOut::resumed(seed.as_ref()),
            warm_seed: seed,
            warm_sink: p.warm.map(|w| w.sink),
            warm_saved: None,
            warm_next: None,
            marks_held: true,
            last_main: None,
            warm_failed: Arc::new(AtomicBool::new(false)),
            clock: p.clock,
            root: p.parent.clone(),
            sink: p.sink,
            alerts: p.alerts,
            replay: ReplayGate::default(),
            alert_memory: AlertMemory::default(),
            voice_tx: p.voice,
            voice_resync_owed: false,
            voice_told: BTreeMap::new(),
            user_away: false,
            voice_lost: false,
            voice_resync_after: false,
            voice_lost_after: false,
            voice_parked: VecDeque::new(),
            panes: p.panes,
            panes_open: true,
            commands,
            state_tx,
            stop,
            kill,
            counters,
            rng: rng(p.rng_seed),
            domain: starting_state(p.unsent),
            subs: Subscriptions::new(),
            seq: SeqState::default(),
            rev: Rev::default(),
            attempts: 0,
            full_state_owed: false,
            screen_behind: false,
            told: crate::session::told::Told::default(),
            unreadable: false,
            unreached: None,
            wake_next_dial: false,
            woke_at: None,
            dialled_ms: 0,
            leave_owed: p.leave_owed,
            thread_focus_sent: None,
            thread_focus_at: None,
            late_reads: Vec::new(),
            landed: Vec::new(),
            lists_missing: false,
            leaves_unwritten: Arc::new(AtomicUsize::new(0)),
            restart: None,
            restart_recovery: false,
            gap_streak: 0,
            last_gap: None,
            heard_ms: None,
            outstanding_join: None,
            last_join: None,
            desk: calls::CallDesk::default(),
            video_frames: Vec::new(),
            video_rules: (0, false),
            watching: Arc::default(),
            watching_anew: false,
            game: crate::session::GameOut::default(),
            song: crate::session::SongOut::default(),
            typing_out: crate::session::TypingOut::default(),
            pings: Vec::new(),
            terminal: None,
            cert_forgotten: false,
            close_reply: None,
            history_tx,
            history_rx,
            page_tx,
            page_rx,
            act_tx,
            act_rx,
            actions: PendingActions::default(),
            posts: crate::session::PendingPosts::default(),
            file_sends: HashMap::new(),
            rereading_dms: false,
            clock_known: false,
            aux: JoinSet::new(),
            action_calls: limits.0,
            read_calls: Arc::new(tokio::sync::Semaphore::new(actions::MAX_READ_CALLS)),
            hover_calls: Arc::new(tokio::sync::Semaphore::new(actions::MAX_HOVER_CALLS)),
            recheck_calls: limits.1,
            pinning: std::collections::HashSet::new(),
            rechecking: std::collections::HashSet::new(),
            fetches: HashMap::new(),
            pages: HashMap::new(),
        }
    }

    // ----- outputs ---------------------------------------------------------

    pub(super) fn alert(&self, alert: LiveAlert) {
        if let Some(sink) = self.alerts.as_ref().filter(|_| !self.stop.is_cancelled()) {
            sink.offer(self.id, alert);
        }
    }

    pub(super) fn emit(&mut self, kinds: Vec<DeltaKind>) {
        if kinds.is_empty() || self.stop.is_cancelled() {
            return;
        }
        self.rev = self.rev.next();
        let group = DeltaGroup::new(self.id, self.rev, kinds);
        let told = self.told.after(&group);
        let outcome = self.sink.push(group);
        if let Some(told) = told {
            self.told = told;
        }
        for w in outcome.overflowed {
            self.rev = self.rev.next();
            let snap = self.domain.snapshot(w, self.rev);
            let _ = self
                .sink
                .push(DeltaGroup::new(self.id, self.rev, vec![snap]));
        }
    }

    pub(super) fn set_state(&self, s: ConnectionState) {
        self.state_tx.send_replace(s);
    }
}

/// The session's random numbers, the same each time from a `seed`.
fn rng(seed: Option<u64>) -> fastrand::Rng {
    seed.map_or_else(fastrand::Rng::new, fastrand::Rng::with_seed)
}
