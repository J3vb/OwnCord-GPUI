//! The picker of the app whose sound is shared as music (UI-161).

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, ElementId, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, RenderImage, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, WeakEntity, Window, div, img,
    prelude::FluentBuilder as _, px,
};
use owncord_client::images::picture_frame;
use owncord_client::types::{Picture, PictureSize, SoundApp, SoundAppId, SoundShareProblem};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Button, ButtonKind, Key, Text, Theme, UserText};

use super::Music;
use crate::actions::CallActions;
use crate::view::focus::Back;

/// An app in the list.
struct Listed {
    id: SoundAppId,
    name: SharedString,
    playing: bool,
    icon: Option<Arc<RenderImage>>,
}

impl Listed {
    fn new(app: SoundApp) -> Self {
        let icon = app.icon.and_then(|icon| {
            // As GPUI takes it: blue first.
            let mut bgra = icon.rgba.to_vec();
            for pixel in bgra.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
            let size = PictureSize {
                width: icon.width,
                height: icon.height,
            };
            let frame = picture_frame(Picture { size, bgra })?;
            Some(Arc::new(RenderImage::new(vec![frame])))
        });
        Self {
            id: app.id,
            name: UserText::new(app.name.to_string()).0,
            playing: app.playing,
            icon,
        }
    }
}

/// Those that play first, then by name.
fn sorted(apps: Vec<SoundApp>) -> Vec<Listed> {
    let mut apps: Vec<_> = apps.into_iter().map(Listed::new).collect();
    apps.sort_by_cached_key(|a| (!a.playing, a.name.to_lowercase()));
    apps
}

/// The open picker.
pub(crate) struct MusicPicker {
    actions: Rc<dyn CallActions>,
    music: WeakEntity<Music>,
    /// `None` until the system answered.
    apps: Option<Result<Vec<Listed>, SoundShareProblem>>,
    picked: Option<SoundAppId>,
    /// The list is asked for.
    asking: Option<Task<()>>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _closed: Subscription,
}

impl MusicPicker {
    pub(super) fn new(
        actions: Rc<dyn CallActions>,
        music: WeakEntity<Music>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let back = Back::take(&focus, window, cx);
        let mut picker = Self {
            actions,
            music,
            apps: None,
            picked: None,
            asking: None,
            focus,
            scroll: ScrollHandle::new(),
            _closed: cx.on_release(move |this, cx| {
                this.forget_icons(cx);
                back.give(&this.focus, cx);
            }),
        };
        picker.ask(cx);
        picker
    }

    pub(super) fn keys(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn forget_icons(&mut self, cx: &mut App) {
        let apps = self.apps.take().and_then(Result::ok).unwrap_or_default();
        for icon in apps.into_iter().filter_map(|a| a.icon) {
            cx.drop_image(icon, None);
        }
    }

    /// Asks for the list, also again.
    fn ask(&mut self, cx: &mut Context<Self>) {
        let read = self.actions.sound_apps(cx);
        self.asking = Some(cx.spawn(async move |this, cx| {
            let apps = read.await;
            this.update(cx, |p, cx| p.listed(apps, cx)).ok();
        }));
        cx.notify();
    }

    fn listed(&mut self, apps: Result<Vec<SoundApp>, SoundShareProblem>, cx: &mut Context<Self>) {
        self.asking = None;
        self.forget_icons(cx);
        self.apps = Some(apps.map(sorted));
        if self.at().is_none() {
            self.picked = self.all().first().map(|a| a.id.clone());
        }
        cx.notify();
    }

    fn all(&self) -> &[Listed] {
        match &self.apps {
            Some(Ok(apps)) => apps,
            _ => &[],
        }
    }

    /// The place of the picked one.
    fn at(&self) -> Option<usize> {
        let picked = self.picked.as_ref()?;
        self.all().iter().position(|a| a.id == *picked)
    }

    fn pick(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(app) = self.all().get(at) {
            self.picked = Some(app.id.clone());
            self.scroll.scroll_to_item(at);
            cx.notify();
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.music.update(cx, Music::close_picker).ok();
    }

    /// "Share".
    fn confirm(&mut self, cx: &mut Context<Self>) {
        if self.at().is_some() {
            self.actions.share_music(self.picked.clone(), cx);
            self.close(cx);
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.all().len().saturating_sub(1);
        let at = self.at().unwrap_or(0);
        match ev.keystroke.key.as_str() {
            "escape" => self.close(cx),
            // On a button it presses that one.
            "enter" if self.focus.is_focused(window) => self.confirm(cx),
            "up" => self.pick(at.checked_sub(1).unwrap_or(last), cx),
            "down" => self.pick(if at == last { 0 } else { at + 1 }, cx),
            "home" => self.pick(0, cx),
            "end" => self.pick(last, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn does(
        &self,
        f: fn(&mut Self, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> impl Fn(&mut Window, &mut App) + use<> {
        let me = cx.entity().downgrade();
        move |_, cx| {
            me.update(cx, f).ok();
        }
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let c = t.colors;
        div()
            .flex_none()
            .px(t.space.s4)
            .py(t.space.s3)
            .flex()
            .items_center()
            .border_b_1()
            .border_color(c.border)
            .child(
                div()
                    .flex_1()
                    .text_size(t.text.md)
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(c.header_primary)
                    .child(Text::new(Key::MusicShare).resolve()),
            )
            .child(
                div().debug_selector(|| "music-close".into()).child(
                    Button::icon("music-close", IconName::X, Text::new(Key::Cancel))
                        .small()
                        .on_click(self.does(Self::close, cx)),
                ),
            )
    }

    fn row(&self, at: usize, app: &Listed, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let on = self.picked.as_ref() == Some(&app.id);
        let (state, ink) = if app.playing {
            (Key::MusicPlaying, c.text_positive)
        } else {
            (Key::MusicQuiet, c.text_muted)
        };
        owncord_ui::pressable(div().id(ElementId::from(("music-app", at))), cx)
            .debug_selector(move || format!("music-app-{at}"))
            .flex_none()
            .p(px(8.))
            .flex()
            .items_center()
            .gap(t.space.s3)
            .rounded(t.radius.sm)
            .border_l_2()
            .border_color(if on {
                c.accent
            } else {
                gpui::transparent_black()
            })
            .when(on, |d| {
                d.debug_selector(|| "music-picked".into()).bg(c.bg_active)
            })
            .hover(move |s| s.bg(c.bg_active))
            .cursor_pointer()
            .child(
                div()
                    .flex_none()
                    .size(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(c.text_muted)
                    .map(|d| match &app.icon {
                        Some(image) => d.child(img(Arc::clone(image)).size_full()),
                        None => d.child(icon(IconName::Music).size(px(18.))),
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(c.text_normal)
                    .child(app.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(t.text.sm)
                    .text_color(ink)
                    .child(Text::new(state).resolve()),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.pick(at, cx)))
            .into_any_element()
    }

    /// Why the list is empty, or that it comes.
    fn empty(&self) -> Option<Key> {
        match &self.apps {
            None => Some(Key::MusicLooking),
            Some(Err(SoundShareProblem::Unsupported)) => Some(Key::MusicUnsupported),
            Some(Err(_)) => Some(Key::MusicNoList),
            Some(Ok(apps)) => apps.is_empty().then_some(Key::MusicNone),
        }
    }

    fn footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *Theme::of(cx);
        let button = |id: &'static str, kind, label: Key| Button::new(id, kind, Text::new(label));
        let refresh = button("music-refresh", ButtonKind::Secondary, Key::MusicRefresh)
            .disabled(self.asking.is_some())
            .on_click(self.does(Self::ask, cx));
        let cancel = button("music-cancel", ButtonKind::Secondary, Key::Cancel)
            .on_click(self.does(Self::close, cx));
        let share = button("music-go", ButtonKind::Primary, Key::MusicGo)
            .leading_icon(IconName::Music)
            .disabled(self.at().is_none())
            .on_click(self.does(Self::confirm, cx));
        div()
            .flex_none()
            .px(t.space.s4)
            .py(t.space.s3)
            .flex()
            .gap(t.space.s2)
            .border_t_1()
            .border_color(t.colors.border)
            .child(
                div()
                    .debug_selector(|| "music-refresh".into())
                    .child(refresh),
            )
            .child(div().flex_1())
            .child(div().debug_selector(|| "music-cancel".into()).child(cancel))
            .child(div().debug_selector(|| "music-go".into()).child(share))
    }
}

impl Render for MusicPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let room = window.viewport_size();
        let rows: Vec<_> = (self.all().iter().enumerate())
            .map(|(at, app)| self.row(at, app, cx))
            .collect();
        let line = |text: Key| {
            div()
                .text_size(t.text.sm)
                .text_color(c.text_muted)
                .child(Text::new(text).resolve())
        };
        div()
            .id("music-picker")
            .debug_selector(|| "music-picker".into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close(cx)))
            .w(px(480.).min(room.width - px(32.)))
            .h(px(460.).min(room.height - px(32.)))
            .flex()
            .flex_col()
            .rounded(t.radius.lg)
            .overflow_hidden()
            .bg(c.bg_primary)
            .border_1()
            .border_color(c.border_strong)
            .shadow_lg()
            .child(self.header(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p(t.space.s4)
                    .flex()
                    .flex_col()
                    .gap(t.space.s3)
                    .child(line(Key::MusicHint).flex_none())
                    .children(
                        self.empty()
                            .map(|key| line(key).debug_selector(|| "music-empty".into())),
                    )
                    .child(
                        div()
                            .id("music-apps")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .children(rows)
                            .with_bar_of(&self.scroll, Bar::List),
                    ),
            )
            .child(self.footer(cx))
    }
}
