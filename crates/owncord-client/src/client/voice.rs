//! Calls: joining, the voice controls and the keys of the people in them.

use super::*;

impl ClientHandle {
    /// Joins voice because the user clicked (`user_initiated: true`).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`], [`ClientError::Busy`],
    /// [`ClientError::VoiceNotReady`] while the voice identity key loads, or
    /// [`ClientError::VoiceKey`] when its last load failed (another one is
    /// then started).
    pub fn join_voice(
        &self,
        session: SessionId,
        channel: ChannelId,
    ) -> Result<RequestId, ClientError> {
        self.join(session, channel, None)
    }

    /// [`ClientHandle::join_voice`] with the channel's password: the answer
    /// to a [`VoiceNotice::JoinRefused`] for a missing or wrong one.
    ///
    /// # Errors
    ///
    /// As [`ClientHandle::join_voice`].
    pub fn join_voice_with_password(
        &self,
        session: SessionId,
        channel: ChannelId,
        password: SecretString,
    ) -> Result<RequestId, ClientError> {
        self.join(session, channel, Some(password))
    }

    /// Gives up the join of `channel` while it waits for its answer (Cancel
    /// in the password dialog); a call held meanwhile goes on.
    pub fn cancel_voice_join(&self, session: SessionId, channel: ChannelId) {
        self.inner.voice.cancel_join(session, channel);
    }

    fn join(
        &self,
        session: SessionId,
        channel: ChannelId,
        password: Option<SecretString>,
    ) -> Result<RequestId, ClientError> {
        match self.inner.voice.join(session, channel, password) {
            Err(ClientError::VoiceNotReady) => Err(self
                .retry_identity(session)
                .map_or(ClientError::VoiceNotReady, ClientError::VoiceKey)),
            joined => joined,
        }
    }

    /// When the voice identity key failed to load, loads it again (one load
    /// at a time) and says what the last one ran into.
    fn retry_identity(&self, session: SessionId) -> Option<IdentityError> {
        let source = Arc::clone(
            lock(&self.inner.registry)
                .sessions
                .get(&session)?
                .identity
                .as_ref()?,
        );
        let failed = {
            let mut load = lock(&source.load);
            let failed = load.failed?;
            if std::mem::replace(&mut load.running, true) {
                return Some(failed);
            }
            failed
        };
        let (voice, stop) = (Arc::clone(&self.inner.voice), self.inner.root.clone());
        // detached: ends with the load or the client; a panic leaves calls off until the
        // next start.
        self.inner.runtime.spawn(async move {
            // Cancel safety: `cancelled` loses nothing, and a load dropped
            // at shutdown is made again at the next start.
            tokio::select! {
                () = stop.cancelled() => {}
                result = source.load() => source.set(&voice, session, result),
            }
        });
        Some(failed)
    }

    /// Sets the voice identity and pins `session`'s calls use; joins are
    /// refused with [`ClientError::VoiceNotReady`] until it is set.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`], or [`ClientError::VoiceIdentity`] when
    /// the key does not parse, differs from the key the session sent in
    /// `auth`, or `security.me` is not the session's user.
    pub fn set_voice_security(
        &self,
        session: SessionId,
        security: CallSecurity,
    ) -> Result<(), ClientError> {
        self.inner.voice.set_security(session, security)
    }

    /// Leaves the call if it is held on `session`.
    pub fn leave_voice(&self, session: SessionId) {
        let _ = self.inner.voice.leave(session);
    }

    /// Mutes or unmutes the microphone of the held call and of every later
    /// call.
    pub fn set_voice_muted(&self, muted: bool) {
        self.inner.voice.set_muted(muted);
    }

    /// Deafens or undeafens the held call and every later call.
    pub fn set_voice_deafened(&self, deafened: bool) {
        self.inner.voice.set_deafened(deafened);
    }

    /// Volumes were imported into the store of [`Self::set_peer_volumes`]:
    /// the held call plays at them at once.
    pub fn peer_volumes_imported(&self) {
        self.inner.voice.volumes_imported();
    }

    /// Turns the camera on or off in the held call; nothing without one.
    /// Every other call starts with it off.
    pub fn set_voice_camera(&self, on: bool) {
        self.inner.voice.set_camera(on);
    }

    /// Shares a screen or window in the held call, changes how that goes, or
    /// stops it with `None`; nothing without a call. With `sound`, the
    /// window's app is heard too, or for a whole screen, and for what the
    /// desktop picked, everything but this app. Every other call starts without.
    pub fn share_screen(&self, share: Option<ScreenShare>, sound: bool) {
        let share = share.map(|share| {
            let target = match share.source {
                ScreenSource::Screen { .. } | ScreenSource::Desktop { .. } => {
                    Some(SoundTarget::Everything)
                }
                ScreenSource::Window { window, process } => {
                    Some(SoundTarget::Window { window, process })
                }
                _ => None,
            };
            (share, target.filter(|_| sound))
        });
        self.inner.voice.share_screen(share);
    }

    /// The source that opens the system's own dialog, another one each time,
    /// where only that picks what is shared or where it can and is `wanted`;
    /// `None` where [`Self::shareable_screens`] lists them.
    pub fn desktop_picks_screen(&self, wanted: bool) -> Option<ScreenSource> {
        self.inner.engine.desktop_picks(wanted)
    }

    /// The screens that can be shared now, then the windows from front to
    /// back. Waits for the system, so off the UI thread.
    ///
    /// # Errors
    ///
    /// Why there is no list.
    pub fn shareable_screens(&self) -> Result<Vec<ShareableScreen>, ScreenShareProblem> {
        self.inner.engine.screens()
    }

    /// Hands a small picture of each of `sources` that gives one to `each`,
    /// with its place in the list, as they come: BGRA, as GPUI's
    /// `RenderImage` takes it. It covers `at_least`, and is less than twice as
    /// large. `each` says whether to go on, and so does `wanted` between two
    /// pictures. Takes a few hundred milliseconds, so off the UI thread.
    ///
    /// # Errors
    ///
    /// When this system gives no pictures at all.
    pub fn screen_previews(
        &self,
        sources: &[ScreenSource],
        at_least: PictureSize,
        each: &mut dyn FnMut(usize, image::Frame) -> bool,
        wanted: &dyn Fn() -> bool,
    ) -> Result<(), ScreenShareProblem> {
        let mut take = |place, ScreenPreview { size, bgra }| {
            image::RgbaImage::from_raw(size.width, size.height, bgra)
                .is_none_or(|pixels| each(place, image::Frame::new(pixels)))
        };
        self.inner
            .engine
            .screen_previews(sources, at_least, &mut take, wanted)
    }

    /// Whether the user sees on their screen that those are taken: then not
    /// again and again.
    pub fn screen_previews_show(&self) -> bool {
        self.inner.engine.screen_previews_show()
    }

    /// Tells the server whose shared screens the user watches in the held
    /// call; all of them each time. Every call starts with nobody.
    pub fn set_voice_watching(&self, users: Vec<UserId>) {
        if self.remembers_stream_mutes() {
            self.inner.voice.recall_stream_mutes(None, &users);
        }
        self.inner.voice.set_watching(users);
    }

    fn remembers_stream_mutes(&self) -> bool {
        (self.inner.settings).bool(crate::settings::registry::REMEMBER_MUTED_STREAMS)
    }

    /// Shares a sound of this computer in the held call, or stops that with
    /// `None`; nothing without a call. Every other call starts without.
    pub fn share_sound(&self, sound: SharedSound, target: Option<SoundTarget>) {
        self.inner.voice.share_sound(sound, target);
    }

    /// The apps whose sound can be shared now, those that play first. Waits
    /// for the system, so off the UI thread.
    ///
    /// # Errors
    ///
    /// Why there is no list.
    pub fn sound_apps(&self) -> Result<Vec<SoundApp>, SoundShareProblem> {
        self.inner.engine.sound_apps()
    }

    /// Listens to the music `user` shares in the held call, or to nobody's.
    pub fn listen_to_music(&self, user: Option<UserId>) {
        self.inner.voice.set_listening(user);
    }

    /// Changes how the music or the screen sound of somebody on `session`'s
    /// server plays, until the app ends. A muted screen stays muted after
    /// that where the user chose so.
    pub fn set_shared_sound(&self, session: SessionId, source: SoundSource, sound: PeerSound) {
        let voice = &self.inner.voice;
        voice.set_shared_sound(session, source, sound);
        let silent = sound.silent();
        // The end of a mute counts also while none is remembered.
        if source.sound == SharedSound::Stream && (!silent || self.remembers_stream_mutes()) {
            voice.keep_stream_mute(session, source.user, silent);
        }
    }

    /// Mutes that sound on this device only, or plays it again at the volume
    /// it had (the default one when that was 0).
    pub fn set_shared_sound_muted(&self, session: SessionId, source: SoundSource, muted: bool) {
        let sound = self.shared_sound(session, source).mute(muted);
        self.set_shared_sound(session, source, sound);
    }

    /// How that plays.
    #[must_use]
    pub fn shared_sound(&self, session: SessionId, source: SoundSource) -> PeerSound {
        let voice = &self.inner.voice;
        if source.sound == SharedSound::Stream && self.remembers_stream_mutes() {
            voice.recall_stream_mutes(Some(session), &[source.user]);
        }
        voice.shared_sound(session, source)
    }

    /// Where the screen opens views on the cameras and shared screens of a
    /// call, and on this computer's camera.
    pub fn video(&self) -> owncord_voice_api::VideoViews {
        self.inner.engine.video()
    }

    /// Sets the playback volume of `user` on `session`'s server, for the
    /// held call and every later call on that server; a mute on this
    /// device ends with it.
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`].
    pub fn set_peer_volume(
        &self,
        session: SessionId,
        user: UserId,
        volume: PeerVolume,
    ) -> Result<(), ClientError> {
        self.inner
            .voice
            .set_peer_sound(session, user, |_| volume.into())
    }

    /// Mutes `user` on this device only, or plays them again at the volume
    /// they had (the default one when that was 0).
    ///
    /// # Errors
    ///
    /// [`ClientError::NoSession`].
    pub fn set_peer_muted(
        &self,
        session: SessionId,
        user: UserId,
        muted: bool,
    ) -> Result<(), ClientError> {
        (self.inner.voice).set_peer_sound(session, user, |s| s.mute(muted))
    }

    /// How this device plays `user` on `session`'s server.
    pub fn peer_sound(&self, session: SessionId, user: UserId) -> PeerSound {
        self.inner.voice.peer_sound(session, user)
    }

    /// The keys trusted for `user` on `session`'s server, newest first;
    /// `None` when they cannot be read.
    pub fn trusted_keys(&self, session: SessionId, user: UserId) -> Option<Vec<TrustedKey>> {
        voice_trust::trusted_keys(&*self.inner.voice.pins(session)?, user)
    }

    /// Trusts exactly `key` for `user`, whose safety number the user was
    /// shown and compared. A call held on `session` uses it at once; the
    /// future ends when the file is written.
    pub fn confirm_peer_key(
        &self,
        session: SessionId,
        user: UserId,
        key: &str,
    ) -> impl Future<Output = KeyChange> + Send + 'static {
        let change = match self.inner.voice.pins(session) {
            Some(pins) => voice_trust::confirm(&*pins, user, key),
            None => KeyChange::Failed,
        };
        if change == KeyChange::Done {
            self.inner.voice.pins_changed(session, user);
        }
        self.pins_saved(change)
    }

    /// Forgets an older key of `user`; the one they use in the call now and
    /// their only one stay ([`KeyChange::Kept`]). The future ends when the
    /// file is written.
    pub fn forget_peer_key(
        &self,
        session: SessionId,
        user: UserId,
        key: &str,
    ) -> impl Future<Output = KeyChange> + Send + 'static {
        let in_call = self.inner.voice.key_in_call(session, user);
        let change = match self.inner.voice.pins(session) {
            Some(pins) => voice_trust::forget(&*pins, user, key, in_call.as_deref()),
            None => KeyChange::Failed,
        };
        // What is known here of the call can be behind the engine: when it
        // was the key in use after all, the call takes it as a new one.
        if change == KeyChange::Done {
            self.inner.voice.pins_changed(session, user);
        }
        self.pins_saved(change)
    }

    /// `change` once it is on disk.
    fn pins_saved(&self, change: KeyChange) -> impl Future<Output = KeyChange> + Send + 'static {
        let store = lock(&self.inner.peer_pins).clone();
        async move {
            match store.filter(|_| change == KeyChange::Done) {
                Some(store) if store.flush().await.is_err() => KeyChange::NotSaved,
                _ => change,
            }
        }
    }

    /// What the user has to be told about voice; `None` when taken before.
    pub fn take_voice_notices(&self) -> Option<mpsc::Receiver<VoiceNotice>> {
        self.inner.voice.take_notices()
    }
}
