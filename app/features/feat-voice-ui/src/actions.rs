//! What the call's screens ask of the app: [`CallActions`].

use std::sync::Arc;

use gpui::{App, KeyDownEvent, RenderImage, Task, Window};
use owncord_client::types::{
    DeviceInfo, PictureSize, ScreenShare, ScreenShareProblem, ScreenSource, SessionId,
    ShareableScreen, SoundApp, SoundAppId, SoundShareProblem, SoundSource, UserId, VideoViews,
};
use owncord_client::{PeerSound, SettingsStore};
use owncord_viewmodel::VoiceControl;

/// Takes the small picture of a source.
pub type EachPreview = Box<dyn Fn(ScreenSource, Arc<RenderImage>, &mut App)>;

/// What the call view asks of the app.
pub trait CallActions: 'static {
    /// The pictures of the call.
    fn videos(&self) -> VideoViews;

    /// The client's settings store.
    fn store(&self) -> Arc<SettingsStore>;

    /// The cameras the OS offers now (asked off the UI thread).
    fn cameras(&self, cx: &mut App) -> Task<Vec<DeviceInfo>>;

    /// Whether this system can share its screens.
    fn can_share_screens(&self) -> bool;

    /// The source that opens the system's own dialog, another one each time,
    /// where only that picks what is shared or where it can and is `wanted`;
    /// `None` where this app's picker does.
    fn desktop_picks(&self, wanted: bool) -> Option<ScreenSource>;

    /// The screens and windows that can be shared now (asked off the UI
    /// thread).
    fn shareable_screens(
        &self,
        cx: &mut App,
    ) -> Task<Result<Vec<ShareableScreen>, ScreenShareProblem>>;

    /// Hands small pictures of `sources` to `each` as they come, none smaller
    /// than `at_least` unless its source is; the task ends with the last one,
    /// and dropping it ends that.
    fn screen_previews(
        &self,
        sources: Vec<ScreenSource>,
        at_least: PictureSize,
        each: EachPreview,
        cx: &mut App,
    ) -> Task<()>;

    /// Whether the user sees on their screen that those are taken: then not
    /// again and again.
    fn previews_show(&self) -> bool;

    /// Shares a screen or window in the held call, with its sound or without,
    /// or stops that.
    fn share_screen(&self, share: Option<ScreenShare>, sound: bool, cx: &mut App);

    /// The apps whose sound can be shared now (asked off the UI thread).
    fn sound_apps(&self, cx: &mut App) -> Task<Result<Vec<SoundApp>, SoundShareProblem>>;

    /// Shares the sound of an app as music in the held call, or stops that.
    fn share_music(&self, app: Option<SoundAppId>, cx: &mut App);

    /// Listens to the music `user` shares in the held call, or to nobody's.
    fn listen_to_music(&self, user: Option<UserId>, cx: &mut App);

    /// How loud a sound shared on `session`'s server plays, in percent.
    fn sound_volume(&self, session: SessionId, of: SoundSource, cx: &App) -> u16;

    /// Changes that, until the app ends.
    fn set_sound_volume(&self, session: SessionId, of: SoundSource, percent: u16, cx: &mut App);

    /// Mutes that sound on this device, or plays it again as loud as before.
    fn set_sound_muted(&self, session: SessionId, of: SoundSource, muted: bool, cx: &mut App);

    /// How this device plays the voice of somebody on `session`'s server.
    fn peer_sound(&self, session: SessionId, user: UserId, cx: &App) -> PeerSound;

    /// Changes how loud that is, in percent; a mute ends.
    fn set_peer_volume(&self, session: SessionId, user: UserId, percent: u16, cx: &mut App);

    /// Mutes them on this device, or plays them again as loud as before.
    fn set_peer_muted(&self, session: SessionId, user: UserId, muted: bool, cx: &mut App);

    /// Turns the user's camera on or off in the held call.
    fn set_camera(&self, on: bool, cx: &mut App);

    /// Tells the server whose shared screens the user watches now.
    fn set_watching(&self, users: Vec<UserId>, cx: &mut App);

    /// The user's own mute or deafen.
    fn set_voice_control(&self, control: VoiceControl, cx: &mut App);

    /// A key press in one of the call's own windows; whether it was a voice
    /// shortcut.
    fn key_down(&self, _: &KeyDownEvent, _: &mut App) -> bool {
        false
    }

    /// A key went up there, or `None` when the window lost the focus.
    fn key_up(&self, _: Option<&str>, _: &mut App) {}

    /// Leaves the call of `session`.
    fn leave(&self, session: SessionId, cx: &mut App);

    /// Opens the direct message with `user`.
    fn open_dm(&self, session: SessionId, user: UserId, cx: &mut App);

    /// Brings the main window to the front, or opens it again when it was
    /// closed to the tray.
    fn show_main_window(&self, cx: &mut App);

    /// Whether [`Self::keep_above`] works on this window: some systems have
    /// no way to ask for it. Asked once per window.
    fn can_keep_above(&self, window: &Window) -> bool;

    /// Keeps a window over the others, or no longer. Whether it did.
    fn keep_above(&self, window: &Window, on: bool) -> bool;

    /// Whether any of the window is on the shared `screen`; no where the
    /// system does not say (asked off the UI thread).
    fn window_is_on(&self, window: &Window, screen: ScreenSource, cx: &mut App) -> Task<bool>;

    /// Keeps the display on until the task is dropped.
    fn keep_display_on(&self, cx: &mut App) -> Task<()>;

    /// Moves the window with the pointer, which presses it now.
    fn start_move(&self, window: &Window);
}
