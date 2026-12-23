//! Content from other sites in messages (UI-21, D-210): the "Load external
//! content from {host}" button of a concealed item, the dialog that asks
//! how a server treats such content, and a link to an image shown as a
//! picture (UI-18) once it may load.

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, FocusHandle, InteractiveElement as _,
    IntoElement, ObjectFit, ParentElement as _, Render, SharedString, Styled as _, WeakEntity,
    Window, div, px, relative,
};
use owncord_client::ExternalChoice;
use owncord_client::gifs::is_gif_url;
use owncord_client::images::{ImageSource, ImageState};
use owncord_client::types::SessionId;
use owncord_ui::kit::IconName;
use owncord_ui::{Button, ButtonKind, Key, OverlayHost, Text, Theme};
use owncord_viewmodel::ViewModels;
use owncord_viewmodel::embeds::{LoadPress, load_press};
use owncord_viewmodel::media_layout::{self, MAX_HEIGHT, MAX_WIDTH};

use super::gif::{Place, player};
use super::gif_star;
use super::pictures::{Press, picture_box};
use super::shell::ServerShell;
use super::viewer::{Opener, Target};
use owncord_services::{ExternalContent, Pictures};
use owncord_ui::dialog::{frame, help, present};

/// One item from another site under a message: the Load button while it is
/// concealed on the server `key`, else the picture.
#[allow(clippy::too_many_arguments)]
pub(super) fn external_image(
    session: SessionId,
    key: &Arc<str>,
    (row, ix): (usize, usize),
    url: &Arc<str>,
    host: &str,
    shell: &WeakEntity<ServerShell>,
    opener: &dyn Fn() -> Opener,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    if ExternalContent::concealed(key, url, cx) {
        load_button(key, (row, ix), url, host, shell)
    } else {
        picture(session, (row, ix), url, opener(), window, cx)
    }
}

/// The "Load external content from {host}" button of the concealed item
/// `url` (UI-21).
pub(super) fn load_button(
    key: &Arc<str>,
    (row, ix): (usize, usize),
    url: &Arc<str>,
    host: &str,
    shell: &WeakEntity<ServerShell>,
) -> AnyElement {
    let (key, url, shell) = (Arc::clone(key), Arc::clone(url), shell.clone());
    div()
        .debug_selector(move || format!("external-load-{row}-{ix}"))
        .flex()
        .child(
            Button::new(
                ElementId::NamedInteger(format!("external-load-{ix}").into(), row as u64),
                ButtonKind::Secondary,
                Text::new(Key::ExternalLoad).arg("host", host.to_owned()),
            )
            .leading_icon(IconName::Shield)
            .small()
            .on_click(move |window, cx| {
                press(&shell, &key, &url, None, window, cx);
            }),
        )
        .into_any_element()
}

/// What to do once an item may load.
pub(super) type Then = Rc<dyn Fn(&mut Window, &mut App)>;

/// The Load button: asks how the server treats content from other sites
/// when it has no choice yet, else lets just this item load. `then` runs
/// once it may.
pub(super) fn press(
    shell: &WeakEntity<ServerShell>,
    key: &Arc<str>,
    url: &Arc<str>,
    then: Option<Then>,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(shell) = shell.upgrade() else {
        return;
    };
    let (models, overlay) = {
        let s = shell.read(cx);
        (s.models.clone(), s.overlay.clone())
    };
    match load_press(ExternalContent::choice(key, cx)) {
        LoadPress::Admit => {
            ExternalContent::admit(key, url, cx);
            models.update(cx, |m, cx| m.redraw_windows(cx));
            if let Some(then) = then {
                then(window, cx);
            }
        }
        LoadPress::AskServer => {
            let dialog = ConsentDialog::open(
                &overlay,
                &models,
                Arc::clone(key),
                Arc::clone(url),
                then,
                window,
                cx,
            );
            shell.update(cx, |s, _| s.consent = Some(dialog.downgrade()));
        }
    }
}

/// The layout size of a decoded picture, in the same units the layout
/// gives an attachment's source size. Decoding never enlarges, so a picture
/// that reaches neither side of its `box_px` is the source itself, laid out
/// at its own size like an attachment, on any display; one that reaches a
/// side was shrunk to the box and is that box's share in logical pixels.
fn logical_size((pw, ph): (i32, i32), (bw, bh): (u32, u32), scale: f32) -> (u32, u32) {
    let pw = u32::try_from(pw).unwrap_or(1).max(1);
    let ph = u32::try_from(ph).unwrap_or(1).max(1);
    if pw < bw && ph < bh {
        return (pw, ph);
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let logical = |v: u32| (v as f32 / scale.max(0.01)).round().max(1.0) as u32;
    (logical(pw), logical(ph))
}

/// The box, in physical pixels, an image link's picture is decoded for:
/// the single-picture box (420 x 320).
pub(super) fn decode_box(scale: f32) -> (u32, u32) {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let px_of = |v: f32| (v * scale).ceil().clamp(1.0, 16_384.0) as u32;
    (px_of(MAX_WIDTH), px_of(MAX_HEIGHT))
}

/// The picture of an admitted image link. Its size is known only once it
/// is decoded, so it is decoded to fit the single-picture box (420 x 320)
/// and, until then, reserves the box of a picture of unknown size
/// (320 x 240, as an attachment without dimensions does). A click opens
/// the viewer (`opener`).
fn picture(
    session: SessionId,
    (row, ix): (usize, usize),
    url: &Arc<str>,
    opener: Opener,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let scale = window.scale_factor();
    let (w, h) = decode_box(scale);
    let state = Pictures::external(session, url, w, h, cx);
    let playable = Pictures::animation(session, ImageSource::external(url), (w, h), cx);
    let gif = player(playable, &opener.owner(), Place::Message, window, cx);
    let shown = match &state {
        ImageState::Ready(image) => {
            let size = image.size(0);
            Some(logical_size((size.width.0, size.height.0), (w, h), scale))
        }
        _ => None,
    };
    // From KLIPY: its mark, and the star that saves the GIF (UI-124).
    let klipy = shown.is_some() && is_gif_url(url);
    let star = klipy
        .then(|| gif_star::star(session, (row, ix), url, cx))
        .flatten();
    let block = media_layout::layout(&[shown], MAX_WIDTH);
    let (bw, bh) = block.first().map_or((1.0, 1.0), |m| (m.width, m.height));
    let place = div().absolute().top_0().left_0().size_full();
    let target = Arc::clone(url);
    let url = Arc::clone(url);
    div()
        .debug_selector(move || format!("external-image-{row}-{ix}"))
        .group(gif_star::group((row, ix)))
        .relative()
        .mt(px(4.))
        // Its own width, not the column's (G-454).
        .w(px(bw))
        .max_w(relative(1.))
        .aspect_ratio(bw / bh.max(1.0))
        .rounded(Theme::of(cx).radius.md)
        .overflow_hidden()
        .child(picture_box(
            place,
            state,
            ObjectFit::Contain,
            ElementId::NamedInteger(format!("external-retry-{ix}").into(), row as u64),
            move |cx| Pictures::retry_external(session, &url, w, h, cx),
            Press {
                id: ElementId::NamedInteger(format!("external-open-{ix}").into(), row as u64),
                selector: format!("external-open-{row}-{ix}"),
                opener,
                target: Target::External(Arc::clone(&target)),
                scale,
                gif,
                name: None,
            },
            cx,
        ))
        .when(klipy, |d| d.child(gif_star::mark((row, ix))))
        .children(star)
        .into_any_element()
}

/// "Load external content on this server?": Cancel (focused), Ask each
/// time, Load automatically on this server.
pub(crate) struct ConsentDialog {
    host: WeakEntity<OverlayHost>,
    models: WeakEntity<ViewModels>,
    key: Arc<str>,
    url: Arc<str>,
    then: Option<Then>,
    cancel: FocusHandle,
}

impl ConsentDialog {
    fn open(
        host: &gpui::Entity<OverlayHost>,
        models: &gpui::Entity<ViewModels>,
        key: Arc<str>,
        url: Arc<str>,
        then: Option<Then>,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Entity<Self> {
        let dialog = cx.new(|cx| Self {
            host: host.downgrade(),
            models: models.downgrade(),
            key,
            url,
            then,
            cancel: cx.focus_handle(),
        });
        present(host, &dialog, window, cx);
        let cancel = dialog.update(cx, |d, _| d.cancel.clone());
        window.focus(&cancel, cx);
        dialog
    }

    /// Closes the dialog `me`, gives the focus back, then applies `choice`
    /// (`None`: Cancel, nothing changes).
    fn answer(
        me: &WeakEntity<Self>,
        choice: Option<ExternalChoice>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(d) = me.upgrade() else {
            return;
        };
        let (host, models, key, url, then) = {
            let d = d.read(cx);
            let (key, url) = (Arc::clone(&d.key), Arc::clone(&d.url));
            (d.host.clone(), d.models.clone(), key, url, d.then.clone())
        };
        drop(host.update(cx, |o, cx| o.close(me.entity_id(), window, cx)));
        let Some(choice) = choice else {
            return;
        };
        ExternalContent::choose(&key, choice, cx);
        if choice == ExternalChoice::Ask {
            ExternalContent::admit(&key, &url, cx);
        }
        drop(models.update(cx, |m, cx| m.redraw_windows(cx)));
        if let Some(then) = then {
            then(window, cx);
        }
    }
}

impl Render for ConsentDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let me = cx.entity().downgrade();
        let button = |id: &'static str, kind: ButtonKind, label: Key, choice| {
            let me = me.clone();
            div().debug_selector(move || id.into()).child(
                Button::new(SharedString::from(id), kind, Text::new(label))
                    .on_click(move |window, cx| Self::answer(&me, choice, window, cx)),
            )
        };
        let cancel = {
            let me = me.clone();
            div()
                .debug_selector(|| "external-consent-cancel".into())
                .child(
                    Button::new(
                        "external-consent-cancel",
                        ButtonKind::Secondary,
                        Text::new(Key::Cancel),
                    )
                    .track_focus(&self.cancel)
                    .on_click(move |window, cx| Self::answer(&me, None, window, cx)),
                )
        };
        frame(&t, Text::new(Key::ExternalConsentTitle))
            .debug_selector(|| "external-consent-dialog".into())
            .w(px(520.))
            .child(help(&t, Text::new(Key::ExternalConsentBody)))
            .child(
                div()
                    .mt(t.space.s5)
                    .flex()
                    .justify_end()
                    .gap(t.space.s2)
                    .child(cancel)
                    .child(button(
                        "external-consent-ask",
                        ButtonKind::Secondary,
                        Key::ExternalConsentAsk,
                        Some(ExternalChoice::Ask),
                    ))
                    .child(button(
                        "external-consent-auto",
                        ButtonKind::Primary,
                        Key::ExternalConsentAuto,
                        Some(ExternalChoice::Auto),
                    )),
            )
    }
}

impl ServerShell {
    /// Whether the external-content dialog is open with Cancel focused
    /// (tests); `None` when it is not open.
    pub fn consent_cancel_focused(&self, window: &Window, cx: &App) -> Option<bool> {
        let dialog = self.consent.as_ref()?.upgrade()?;
        Some(dialog.read(cx).cancel.is_focused(window))
    }
}

#[cfg(test)]
mod tests {
    use super::logical_size;

    #[test]
    fn a_small_picture_keeps_its_own_size_on_any_display() {
        assert_eq!(logical_size((400, 200), (840, 640), 2.0), (400, 200));
        assert_eq!(logical_size((400, 200), (420, 320), 1.0), (400, 200));
    }

    #[test]
    fn a_shrunk_picture_takes_its_share_of_the_box() {
        assert_eq!(logical_size((840, 420), (840, 640), 2.0), (420, 210));
        assert_eq!(logical_size((420, 210), (420, 320), 1.0), (420, 210));
    }
}
