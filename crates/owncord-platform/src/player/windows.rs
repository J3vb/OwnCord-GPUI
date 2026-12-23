//! The player in WebView2, hosted in a composition visual: it has no window
//! of its own, so GPUI can draw over it.

use std::path::Path;

use tokio::sync::{mpsc, oneshot};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    BasicAuthenticationRequestedEventHandler, ClientCertificateRequestedEventHandler,
    ContainsFullScreenElementChangedEventHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2CompositionControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DownloadStartingEventHandler,
    LaunchingExternalUriSchemeEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, PermissionRequestedEventHandler, ProcessFailedEventHandler,
    WebResourceRequestedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{E_POINTER, HWND};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{BOOL, HSTRING, IUnknown, Interface, PCWSTR, PWSTR, w};

use super::{NativeWindow, PlayerError, PlayerEvent, PlayerEvents, leads_to_youtube};

/// Where our page lives. Only this process answers for it, before anything
/// reaches the network; YouTube wants a page with an http address around its
/// player.
const PAGE: &str = "http://player.localhost/";

/// The page may hold YouTube's player and nothing else.
const HEADERS: PCWSTR = w!(
    "Content-Type: text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; frame-src https://www.youtube.com\r\nPermissions-Policy: autoplay=(self \"https://www.youtube.com\"), encrypted-media=(self \"https://www.youtube.com\"), fullscreen=(self \"https://www.youtube.com\"), picture-in-picture=(), camera=(), microphone=(), geolocation=(), display-capture=(), midi=(), usb=(), serial=(), hid=(), payment=(), clipboard-read=(), publickey-credentials-get=(), identity-credentials-get=()"
);

/// The user pressed play in our card, which the web view does not know of.
/// The keyboard's media keys would start a video that nobody sees.
const ARGUMENTS: &str =
    "--autoplay-policy=no-user-gesture-required --disable-features=HardwareMediaKeyHandling";

/// Room for the events of one turn of the app's thread.
const EVENTS: usize = 64;

impl From<windows::core::Error> for PlayerError {
    fn from(e: windows::core::Error) -> Self {
        Self::Failed(e.to_string())
    }
}

type Com<T> = windows::core::Result<T>;

/// An open player. Dropping it closes the web view and ends its processes.
pub struct Player {
    controller: ICoreWebView2Controller,
    composition: ICoreWebView2CompositionController,
}

impl std::fmt::Debug for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Player").finish_non_exhaustive()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        // SAFETY: a live interface, on the thread that made it (`Player` is
        // not `Send`). A web view whose process is gone returns an error.
        if let Err(e) = unsafe { self.controller.Close() } {
            tracing::debug!(error = %e, "closing the player's web view");
        }
    }
}

impl Player {
    fn new(composition: ICoreWebView2CompositionController) -> Com<Self> {
        Ok(Self {
            controller: composition.cast()?,
            composition,
        })
    }

    /// The web view, for `gpui::NativeView::from_web_view`.
    #[must_use]
    pub fn view(&self) -> IUnknown {
        self.composition.clone().into()
    }

    /// Ends the full screen the user asked for in the player.
    pub fn leave_full_screen(&self) {
        // SAFETY: a live interface, on the thread that made it.
        let web = unsafe { self.controller.CoreWebView2() };
        let left = web.and_then(|web| {
            // SAFETY: as above, and a constant string.
            unsafe { web.ExecuteScript(w!("document.exitFullscreen()"), None) }
        });
        if let Err(e) = left {
            tracing::debug!(error = %e, "ending the player's full screen");
        }
    }

    /// Whether any of the player was on screen in the last frame. Not when
    /// its process or window is gone.
    #[must_use]
    pub fn is_visible(&self) -> bool {
        let mut visible = BOOL::default();
        // SAFETY: a live interface, on the thread that made it, and a result
        // that outlives the call.
        unsafe { self.controller.IsVisible(&raw mut visible) }.is_ok() && visible.as_bool()
    }
}

pub(super) fn available() -> bool {
    let mut version = PWSTR::null();
    // SAFETY: null asks for the installed runtime; `version` outlives the
    // call.
    let found = unsafe { GetAvailableCoreWebView2BrowserVersionString(None, &raw mut version) };
    // Also frees the string.
    found.is_ok() && !take_pwstr(version).is_empty()
}

pub(super) async fn open(
    window: NativeWindow,
    data: &Path,
    page: String,
) -> Result<(Player, PlayerEvents), PlayerError> {
    if !available() {
        return Err(PlayerError::Unavailable);
    }
    let NativeWindow::Win32(hwnd) = window;
    let hwnd = HWND(hwnd as *mut core::ffi::c_void);
    let environment = environment(data).await?;
    let player = controller(&environment, hwnd).await?;
    // SAFETY: a live interface, on the thread that made it.
    let web = unsafe { player.controller.CoreWebView2() }?;
    // The frames that show the player say when it may start.
    // SAFETY: as above.
    unsafe { player.controller.SetIsVisible(false) }?;
    let (events, received) = mpsc::channel(EVENTS);
    restrict(&player, &web)?;
    serve(&environment, &web, page)?;
    listen(&web, events)?;
    // SAFETY: a live interface, and a string that outlives the call.
    unsafe { web.Navigate(&HSTRING::from(PAGE)) }?;
    Ok((player, received))
}

async fn environment(data: &Path) -> Result<ICoreWebView2Environment, PlayerError> {
    let (sender, made) = oneshot::channel();
    let options = CoreWebView2EnvironmentOptions::default();
    // SAFETY: nothing else has a reference to `options` yet.
    unsafe { options.set_additional_browser_arguments(ARGUMENTS.into()) };
    // Its crash records stay on this computer.
    // SAFETY: as above.
    unsafe { options.set_is_custom_crash_reporting_enabled(true) };
    let options: ICoreWebView2EnvironmentOptions = options.into();
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |result, environment| {
            let made = result.and_then(|()| environment.ok_or_else(|| E_POINTER.into()));
            let _ = sender.send(made);
            Ok(())
        },
    ));
    // SAFETY: the strings and the options outlive the call, which returns
    // before the handler runs on this thread.
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &HSTRING::from(data),
            &options,
            &handler,
        )
    }?;
    Ok(made.await.map_err(|_| dropped())??)
}

async fn controller(
    environment: &ICoreWebView2Environment,
    hwnd: HWND,
) -> Result<Player, PlayerError> {
    let environment: ICoreWebView2Environment10 = environment.cast().map_err(PlayerError::from)?;
    // SAFETY: a live interface, on the thread that made it.
    let options = unsafe { environment.CreateCoreWebView2ControllerOptions() }?;
    // SAFETY: as above.
    unsafe { options.SetIsInPrivateModeEnabled(true) }?;
    let (sender, made) = oneshot::channel();
    // A player that nobody waits for any more is dropped here, which closes
    // it.
    let handler = CreateCoreWebView2CompositionControllerCompletedHandler::create(Box::new(
        move |result, controller| {
            let made = result
                .and_then(|()| controller.ok_or_else(|| E_POINTER.into()))
                .and_then(Player::new);
            let _ = sender.send(made);
            Ok(())
        },
    ));
    // SAFETY: a live interface; a window that is gone is an error.
    unsafe {
        environment.CreateCoreWebView2CompositionControllerWithOptions(hwnd, &options, &handler)
    }?;
    Ok(made.await.map_err(|_| dropped())??)
}

/// The web view let go of a handler without calling it.
fn dropped() -> PlayerError {
    PlayerError::Failed("the web view did not answer".into())
}

/// Takes away what a player has no use for.
fn restrict(player: &Player, web: &ICoreWebView2) -> Com<()> {
    let controller: ICoreWebView2Controller2 = player.controller.cast()?;
    let black = COREWEBVIEW2_COLOR {
        A: 255,
        ..Default::default()
    };
    // SAFETY: here and below, live interfaces on the thread that made them.
    unsafe { controller.SetDefaultBackgroundColor(black) }?;
    // SAFETY: see above.
    let settings = unsafe { web.Settings() }?;
    // SAFETY: see above.
    unsafe { settings.SetAreDevToolsEnabled(false) }?;
    // SAFETY: see above.
    unsafe { settings.SetAreDefaultContextMenusEnabled(false) }?;
    // SAFETY: see above.
    unsafe { settings.SetAreDefaultScriptDialogsEnabled(false) }?;
    // SAFETY: see above.
    unsafe { settings.SetAreHostObjectsAllowed(false) }?;
    // SAFETY: see above.
    unsafe { settings.SetIsWebMessageEnabled(false) }?;
    // SAFETY: see above.
    unsafe { settings.SetIsStatusBarEnabled(false) }?;
    // SAFETY: see above.
    unsafe { settings.SetIsZoomControlEnabled(false) }?;
    let keys: ICoreWebView2Settings3 = settings.cast()?;
    // SAFETY: see above.
    unsafe { keys.SetAreBrowserAcceleratorKeysEnabled(false) }?;
    // The address of every page would go to Microsoft; ours never changes.
    let settings: ICoreWebView2Settings8 = settings.cast()?;
    // SAFETY: see above.
    unsafe { settings.SetIsReputationCheckingRequired(false) }
}

/// Answers for our page, and for nothing else.
fn serve(environment: &ICoreWebView2Environment, web: &ICoreWebView2, page: String) -> Com<()> {
    let environment = environment.clone();
    let handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: the bytes are copied.
        let body = unsafe { SHCreateMemStream(Some(page.as_bytes())) };
        // SAFETY: live interfaces, on the thread that made them; constant
        // strings.
        let response = unsafe {
            environment.CreateWebResourceResponse(body.as_ref(), 200, w!("OK"), HEADERS)
        }?;
        // SAFETY: as above.
        unsafe { args.SetResponse(&response) }
    }));
    let filter = HSTRING::from(format!("{PAGE}*"));
    let mut token = 0;
    // SAFETY: a live interface, and a string that outlives the call.
    unsafe { web.AddWebResourceRequestedFilter(&filter, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL) }?;
    // SAFETY: a live interface; the web view keeps the handler until closed.
    unsafe { web.add_WebResourceRequested(&handler, &raw mut token) }
}

/// Refuses what the page asks for, and reports links and a lost process.
fn listen(web: &ICoreWebView2, events: mpsc::Sender<PlayerEvent>) -> Com<()> {
    let mut token = 0;

    let navigation = NavigationStartingEventHandler::create(Box::new(|_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut uri = PWSTR::null();
        // SAFETY: live arguments, and `uri` outlives the call.
        unsafe { args.Uri(&raw mut uri) }?;
        let ours = take_pwstr(uri) == PAGE;
        // SAFETY: live arguments.
        unsafe { args.SetCancel(!ours) }
    }));
    // SAFETY: here and below, a live interface on the thread that made it;
    // the web view keeps the handler until closed.
    unsafe { web.add_NavigationStarting(&navigation, &raw mut token) }?;

    let links = events.clone();
    let window = NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: here and below, live arguments, and results that outlive
        // the calls.
        unsafe { args.SetHandled(true) }?;
        let mut asked = BOOL::default();
        // SAFETY: see above.
        unsafe { args.IsUserInitiated(&raw mut asked) }?;
        let mut uri = PWSTR::null();
        // SAFETY: see above.
        unsafe { args.Uri(&raw mut uri) }?;
        let link = take_pwstr(uri);
        if asked.as_bool() && leads_to_youtube(&link) {
            let _ = links.try_send(PlayerEvent::Link(link));
        } else {
            tracing::debug!("a link in the player that does not lead to YouTube");
        }
        Ok(())
    }));
    // SAFETY: see above.
    unsafe { web.add_NewWindowRequested(&window, &raw mut token) }?;

    let full = events.clone();
    let full_screen =
        ContainsFullScreenElementChangedEventHandler::create(Box::new(move |web, _| {
            let Some(web) = web else { return Ok(()) };
            let mut on = BOOL::default();
            // SAFETY: a live interface, and a result that outlives the call.
            unsafe { web.ContainsFullScreenElement(&raw mut on) }?;
            let _ = full.try_send(PlayerEvent::FullScreen(on.as_bool()));
            Ok(())
        }));
    // SAFETY: see above.
    unsafe { web.add_ContainsFullScreenElementChanged(&full_screen, &raw mut token) }?;

    let permission = PermissionRequestedEventHandler::create(Box::new(|_, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: live arguments.
        unsafe { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY) }
    }));
    // SAFETY: see above.
    unsafe { web.add_PermissionRequested(&permission, &raw mut token) }?;

    let download = DownloadStartingEventHandler::create(Box::new(|_, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: live arguments.
        unsafe { args.SetCancel(true) }
    }));
    let web4: ICoreWebView2_4 = web.cast()?;
    // SAFETY: see above.
    unsafe { web4.add_DownloadStarting(&download, &raw mut token) }?;

    let app = LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: live arguments.
        unsafe { args.SetCancel(true) }
    }));
    let web18: ICoreWebView2_18 = web.cast()?;
    // SAFETY: see above.
    unsafe { web18.add_LaunchingExternalUriScheme(&app, &raw mut token) }?;

    let password = BasicAuthenticationRequestedEventHandler::create(Box::new(|_, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: live arguments.
        unsafe { args.SetCancel(true) }
    }));
    let web10: ICoreWebView2_10 = web.cast()?;
    // SAFETY: see above.
    unsafe { web10.add_BasicAuthenticationRequested(&password, &raw mut token) }?;

    let certificate = ClientCertificateRequestedEventHandler::create(Box::new(|_, args| {
        let Some(args) = args else { return Ok(()) };
        // SAFETY: here and below, live arguments.
        unsafe { args.SetHandled(true) }?;
        // SAFETY: see above.
        unsafe { args.SetCancel(true) }
    }));
    let web5: ICoreWebView2_5 = web.cast()?;
    // SAFETY: see above.
    unsafe { web5.add_ClientCertificateRequested(&certificate, &raw mut token) }?;

    let failed = ProcessFailedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
        // SAFETY: live arguments, and `kind` outlives the call.
        unsafe { args.ProcessFailedKind(&raw mut kind) }?;
        // The web view starts its other processes again by itself.
        if matches!(
            kind,
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED
                | COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED
                | COREWEBVIEW2_PROCESS_FAILED_KIND_FRAME_RENDER_PROCESS_EXITED
        ) {
            let _ = events.try_send(PlayerEvent::Gone);
        }
        Ok(())
    }));
    // SAFETY: see above.
    unsafe { web.add_ProcessFailed(&failed, &raw mut token) }
}
