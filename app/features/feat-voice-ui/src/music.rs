//! Sharing music and listening to it (UI-160, UI-161): the picker of the app
//! whose sound is shared, the tile of somebody who shares, and the bar in the
//! voice panel while the user listens.
//!
//! [`Music`] is one for the app: it tells the client whom the user listens
//! to, and knows in which window the picker is open.

mod picker;

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, Subscription, Task,
    Window, WindowId, div, prelude::FluentBuilder as _, px,
};
use owncord_client::types::{
    CallStatus, ChannelId, EngineState, SessionId, SharedSound, SoundShareProblem, SoundShareState,
    SoundSource, UserId, VoiceOwner,
};
use owncord_ui::kit::{IconName, icon, tooltip};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme};
use owncord_viewmodel::{CallExtra, TileKey, ViewModels};

use crate::actions::CallActions;
use crate::view::call_view::CallView;
use crate::view::plate::shown_name;
use crate::view::tile::tile_id;
use crate::view::watching::names;
use picker::MusicPicker;

/// Music that stops for less than this goes on by itself for who listens:
/// the sharer picked another app, or their connection dropped for a moment.
/// The time without a connection of the listener's own does not count.
const LINGER: Duration = Duration::from_secs(15);

/// The music `user` shares.
fn music_of(user: UserId) -> SoundSource {
    SoundSource {
        user,
        sound: SharedSound::Music,
    }
}

/// What this system lacks to give one app's sound.
pub(crate) const UNSUPPORTED: Key = if cfg!(windows) {
    Key::MusicWindowsOld
} else {
    Key::MusicNoServer
};

/// The words for why no music is shared.
pub fn problem_text(problem: SoundShareProblem) -> Text {
    Text::new(match problem {
        SoundShareProblem::AppGone => Key::MusicGone,
        SoundShareProblem::Unsupported => UNSUPPORTED,
        SoundShareProblem::NotAllowed => Key::MusicNotAllowed,
        _ => Key::MusicFailed,
    })
}

/// The music the user shares and hears.
pub struct Music {
    models: Entity<ViewModels>,
    actions: Rc<dyn CallActions>,
    picker: Option<(WindowId, Entity<MusicPicker>)>,
    /// The call: its server and channel.
    place: Option<(SessionId, ChannelId)>,
    /// In which call the client was told to listen to whom.
    told: Option<(VoiceOwner, UserId)>,
    /// Whose music the user heard last, and their name.
    hears: Option<(UserId, Arc<str>)>,
    /// Ends the listening to somebody whose music stopped.
    linger: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Music {
    /// Nothing shared, nobody heard.
    pub fn new(
        models: Entity<ViewModels>,
        actions: Rc<dyn CallActions>,
        cx: &mut Context<Self>,
    ) -> Self {
        let m = models.read(cx);
        let (grid, voice) = (m.call_grid.clone(), m.voice.clone());
        let me = cx.weak_entity();
        let subs = vec![
            cx.observe(&grid, |this: &mut Self, _, cx| this.follow(cx)),
            cx.observe(&voice, |this: &mut Self, voice, cx| {
                let place = voice.read(cx).place();
                if std::mem::replace(&mut this.place, place) != place {
                    this.close_picker(cx);
                }
                this.follow(cx);
            }),
            cx.on_window_closed(move |cx, window| {
                me.update(cx, |this, cx| {
                    if this.picker.as_ref().is_some_and(|p| p.0 == window) {
                        this.close_picker(cx);
                    }
                })
                .ok();
            }),
        ];
        Self {
            place: voice.read(cx).place(),
            models,
            actions,
            picker: None,
            told: None,
            hears: None,
            linger: None,
            _subscriptions: subs,
        }
    }

    /// Tells the client whom the user listens to, when that changed; and
    /// ends it once their music stays away.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let m = self.models.read(cx);
        let (grid, voice) = (m.call_grid.read(cx), m.voice.read(cx));
        let CallStatus::Held { owner, media, .. } = voice.status() else {
            // Joined again: what plays there is not known yet.
            self.linger = None;
            return;
        };
        if grid.place() != voice.place() {
            return; // The grid still has the call before this one.
        }
        let now = grid.listening().map(|user| (*owner, user));
        let hears = grid.hears().map(|p| (p.user, Arc::clone(&p.name)));
        // Without a room nobody's music plays, and it goes on in the next one.
        let in_room = matches!(media.state, Some(EngineState::Connected { .. }));
        let silent = in_room && now.is_some() && hears.is_none();
        if std::mem::replace(&mut self.told, now) != now {
            self.actions.listen_to_music(now.map(|n| n.1), cx);
        }
        if !silent {
            self.linger = None;
        } else if self.linger.is_none() {
            self.linger = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(LINGER).await;
                this.update(cx, |this, cx| this.listen(None, cx)).ok();
            }));
        }
        // The call changes with everybody who starts or stops speaking.
        if self.hears != hears {
            self.hears = hears;
            cx.notify();
        }
    }

    /// Listens to the music of `user`, or to nobody's.
    fn listen(&mut self, user: Option<UserId>, cx: &mut Context<Self>) {
        self.models.update(cx, |m, cx| m.listen(user, cx));
    }

    /// How loud `of` plays: music, or the sound of a screen.
    pub(crate) fn volume(&self, of: SoundSource, cx: &App) -> u16 {
        self.place.map_or(100, |(session, _)| {
            self.actions.sound_volume(session, of, cx)
        })
    }

    pub(crate) fn set_volume(&self, of: SoundSource, percent: u16, cx: &mut Context<Self>) {
        if let Some((session, _)) = self.place {
            self.actions.set_sound_volume(session, of, percent, cx);
            cx.notify();
        }
    }

    pub(crate) fn set_muted(&self, of: SoundSource, muted: bool, cx: &mut Context<Self>) {
        if let Some((session, _)) = self.place {
            self.actions.set_sound_muted(session, of, muted, cx);
            cx.notify();
        }
    }

    /// The music button is pressed: what is shared stops, or the picker
    /// opens in `window`.
    pub fn press(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let voice = self.models.read(cx).voice.read(cx);
        if voice.music() != SoundShareState::Off {
            self.actions.share_music(None, cx);
            return;
        }
        if voice.why_off(CallExtra::Music).is_some() {
            return;
        }
        let (me, actions) = (cx.entity().downgrade(), Rc::clone(&self.actions));
        let picker = cx.new(|cx| MusicPicker::new(actions, me, window, cx));
        self.picker = Some((window.window_handle().window_id(), picker));
        cx.notify();
    }

    fn close_picker(&mut self, cx: &mut Context<Self>) {
        if self.picker.take().is_some() {
            cx.notify();
        }
    }
}

/// Where a window draws the picker: over everything in it.
pub(crate) struct PickerSlot {
    music: Entity<Music>,
    window: WindowId,
    _subscription: Subscription,
}

impl PickerSlot {
    /// The slot of `window`.
    pub(crate) fn new(music: &Entity<Music>, window: &Window, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            _subscription: cx.observe(music, |_, _, cx| cx.notify()),
            music: music.clone(),
            window: window.window_handle().window_id(),
        })
    }
}

impl Render for PickerSlot {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let here = (self.music.read(cx).picker.as_ref()).filter(|p| p.0 == self.window);
        let Some((_, picker)) = here else {
            return div().into_any_element();
        };
        let focus = picker.read(cx).keys();
        owncord_ui::dialog::modal(Theme::of(cx), "music-picker", &focus, picker.clone())
    }
}

impl CallView {
    /// Somebody who shares music; a `low` tile has room for the button only.
    pub(crate) fn music_tile(&self, user: UserId, low: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let grid = self.grid(cx);
        let name = shown_name(grid.person(user));
        let on = grid.listening() == Some(user);
        let who = grid.listeners(user);
        let who = names(&who, Key::MusicListeners, Key::MusicListenersMore);
        let (glyph, line, ink) = if on {
            (IconName::AudioLines, Key::MusicListening, c.accent_text)
        } else {
            (IconName::Music, Key::MusicSharing, c.text_muted)
        };
        let (kind, label, sign) = if on {
            (ButtonKind::Secondary, Key::MusicStopListening, IconName::X)
        } else {
            (ButtonKind::Primary, Key::MusicListen, IconName::Headphones)
        };
        let volume = self.volume(music_of(user)).filter(|_| on && !low);
        let volume = volume.map(|v| {
            v.line(&self.music, cx)
                .debug_selector(|| "music-volume".into())
                .w(px(200.))
        });
        let music = self.music.clone();
        let id = ("music-listen", user.get().unsigned_abs());
        let button = if low {
            // Its words are the tooltip.
            Button::icon(id, sign, label.into())
        } else {
            Button::new(id, kind, label.into()).leading_icon(sign)
        };
        let key = TileKey::Music(user);
        let button = (button.small().tab_stop(self.keyed(key))).on_click(move |_, cx| {
            music.update(cx, |m, cx| m.listen((!on).then_some(user), cx));
        });
        let button = div()
            .debug_selector(move || format!("music-listen-{user}"))
            .child(button);
        let focus = self.tiles.row(tile_id(key), cx);
        focus
            .framed(div().id(tile_id(key)))
            .debug_selector(move || format!("tile-music-{user}"))
            .size_full()
            .p(t.space.s2)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(t.space.s2)
            .rounded(t.radius.md)
            .overflow_hidden()
            .bg(c.bg_tertiary)
            .border_1()
            .border_color(if on { c.accent } else { c.border_strong })
            .focus_visible(move |s| s.border_color(c.focus_ring))
            .when(!low, |d| {
                d.child(
                    div()
                        .flex_none()
                        .size(px(64.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(c.bg_active)
                        .border_2()
                        .border_color(if on { c.accent } else { c.border_strong })
                        .text_color(ink)
                        .child(icon(glyph).size(px(30.))),
                )
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(c.header_primary)
                        .child(Text::new(line).arg("name", name).resolve()),
                )
                .children(who.map(|who| {
                    div()
                        .debug_selector(|| "music-listeners".into())
                        .max_w_full()
                        .truncate()
                        .text_size(t.text.sm)
                        .text_color(c.text_muted)
                        .child(who)
                }))
            })
            .child(button)
            .children(volume)
            .into_any_element()
    }
}

/// The bar in the voice panel: whose music the user hears, how loud, and its
/// end.
pub(crate) struct ListeningBar {
    music: Entity<Music>,
    _subscription: Subscription,
}

impl ListeningBar {
    pub(crate) fn new(music: &Entity<Music>, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self {
            _subscription: cx.observe(music, |_, _, cx| cx.notify()),
            music: music.clone(),
        })
    }
}

impl Render for ListeningBar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m = self.music.read(cx);
        let grid = m.models.read(cx).call_grid.read(cx);
        let Some(person) = grid.hears() else {
            return div().into_any_element();
        };
        let t = *Theme::of(cx);
        let c = t.colors;
        let name = shown_name(Some(person));
        let stop = Text::new(Key::MusicStopListeningTo).arg("name", name.clone());
        let title = Text::new(Key::MusicListening).arg("name", name);
        let percent = m.volume(music_of(person.user), cx);
        let level = Text::new(Key::MusicLevel).arg("percent", percent.to_string());
        let music = self.music.clone();
        div()
            .debug_selector(|| "listening-bar".into())
            .px(px(8.))
            .py(px(6.))
            .flex()
            .items_center()
            .gap(t.space.s2)
            .mb(px(8.))
            .rounded(t.radius.md)
            .bg(c.success_fill.opacity(0.22))
            .border_1()
            .border_color(c.success_fill)
            .child(
                div()
                    .flex_none()
                    .text_color(c.text_positive)
                    .child(icon(IconName::AudioLines).size(px(20.))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(t.text.sm)
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(c.text_normal)
                            .child(title.resolve()),
                    )
                    .child(
                        div()
                            .text_size(t.text.xs)
                            .text_color(c.text_muted)
                            .child(level.resolve()),
                    ),
            )
            .child(
                owncord_ui::pressable(div().id("listening-stop"), cx)
                    .debug_selector(|| "listening-stop".into())
                    .flex_none()
                    .px(px(10.))
                    .py(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(t.radius.sm)
                    .bg(c.bg_active)
                    .text_size(t.text.xs)
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(c.text_normal)
                    .cursor_pointer()
                    .hover(move |s| s.bg(c.bg_hover))
                    .tooltip(tooltip(stop.resolve()))
                    .child(icon(IconName::X).size(px(14.)))
                    .child(Text::new(Key::MusicBarStop).resolve())
                    .on_click(move |_, _, cx| {
                        music.update(cx, |m, cx| m.listen(None, cx));
                    }),
            )
            .into_any_element()
    }
}
