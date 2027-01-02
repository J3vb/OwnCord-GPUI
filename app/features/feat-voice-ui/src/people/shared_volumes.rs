//! How loud a sound that somebody shares plays: a slider for each, in every
//! window that shows it.

use gpui::{
    App, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Subscription, Window, div, px,
};
use owncord_client::types::{SessionId, SharedSound, SoundSource, UserId};
use owncord_ui::kit::{IconName, icon};
use owncord_ui::{Button, Key, SliderField, Text, Theme};
use owncord_viewmodel::ViewModels;

use crate::music::Music;

/// The volume of one shared sound, in one window.
pub(crate) struct Volume {
    pub(crate) of: SoundSource,
    slider: SliderField,
    _moves: Subscription,
}

impl Volume {
    pub(crate) fn new<V: 'static>(
        music: &Entity<Music>,
        of: SoundSource,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let now = music.read(cx).volume(of, cx);
        let slider = SliderField::new(0, 100, 1, i64::from(now), cx);
        let music = music.clone();
        let moves = slider.subscribe(window, cx, move |_, percent, _, cx| {
            let percent = u16::try_from(percent).unwrap_or(0);
            music.update(cx, |m, cx| m.set_volume(of, percent, cx));
        });
        Self {
            of,
            slider,
            _moves: moves,
        }
    }

    /// The thumb goes where the volume is.
    pub(crate) fn follow(&self, music: &Entity<Music>, window: &mut Window, cx: &mut App) {
        let now = music.read(cx).volume(self.of, cx);
        self.slider.set_value(i64::from(now), window, cx);
    }

    /// The same on a dark pill over a picture, with a button that mutes it.
    pub(crate) fn pill(&self, music: &Entity<Music>, cx: &App) -> Div {
        let (of, now) = (self.of, music.read(cx).volume(self.of, cx));
        let percent = Text::new(Key::Percent).arg("percent", now.to_string());
        let (glyph, label) = if now == 0 {
            (IconName::VolumeX, Key::TileUnmuteStream)
        } else {
            (IconName::Volume2, Key::TileMuteStream)
        };
        let music = music.clone();
        let face = icon(glyph).size(px(16.));
        let mute = Button::on_scrim("stream-mute", Text::new(label), face, 24., cx)
            .on_click(move |_, cx| music.update(cx, |m, cx| m.set_muted(of, now != 0, cx)));
        div()
            .p(px(2.))
            .pr(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(div().debug_selector(|| "stream-mute".into()).child(mute))
            .child(div().w(px(80.)).child(self.slider.render()))
            .child(
                div()
                    .w(px(32.))
                    .text_size(Theme::of(cx).text.xs)
                    .child(percent.resolve()),
            )
    }

    /// The slider with its sign and percentage. The sign of music mutes it.
    pub(crate) fn line(&self, music: &Entity<Music>, cx: &App) -> Div {
        let t = Theme::of(cx);
        let (of, now) = (self.of, music.read(cx).volume(self.of, cx));
        let percent = Text::new(Key::Percent).arg("percent", now.to_string());
        let (glyph, mute) = if now == 0 {
            (IconName::VolumeX, Key::MusicUnmute)
        } else {
            (IconName::Volume2, Key::MusicMute)
        };
        let sign = match of.sound {
            SharedSound::Music => {
                let music = music.clone();
                Button::icon("music-mute", glyph, Text::new(mute))
                    .small()
                    .on_click(move |_, cx| music.update(cx, |m, cx| m.set_muted(of, now != 0, cx)))
                    .into_any_element()
            }
            SharedSound::Stream => icon(glyph).size(px(16.)).into_any_element(),
        };
        div()
            .max_w_full()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .text_size(t.text.sm)
            .child(div().flex_none().child(sign))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .mr(px(6.))
                    .child(self.slider.render()),
            )
            .child(div().flex_none().w(px(38.)).child(percent.resolve()))
    }
}

/// How loud what one person shares plays, for in their volume menu; it draws
/// nothing while they share no sound in the user's call.
pub(crate) struct PersonVolumes {
    models: Entity<ViewModels>,
    music: Entity<Music>,
    session: SessionId,
    user: UserId,
    volumes: Vec<Volume>,
    _subscriptions: [Subscription; 2],
}

impl PersonVolumes {
    pub(crate) fn new(
        models: &Entity<ViewModels>,
        music: &Entity<Music>,
        (session, user): (SessionId, UserId),
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        let grid = models.read(cx).call_grid.clone();
        cx.new(|cx| {
            let mut this = Self {
                models: models.clone(),
                music: music.clone(),
                session,
                user,
                volumes: Vec::new(),
                _subscriptions: [
                    cx.observe_in(&grid, window, |this: &mut Self, _, window, cx| {
                        this.sync(window, cx);
                    }),
                    cx.observe_in(music, window, |this, _, window, cx| this.sync(window, cx)),
                ],
            };
            this.sync(window, cx);
            this
        })
    }

    /// One slider for each sound they share now, where its volume is.
    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let grid = self.models.read(cx).call_grid.read(cx);
        let here = grid.place().is_some_and(|p| p.0 == self.session);
        let person = grid.person(self.user).filter(|p| here && !p.me);
        let sounds = person.map_or([None, None], |p| {
            [
                p.live.then_some(SharedSound::Stream),
                p.music.then_some(SharedSound::Music),
            ]
        });
        let sounds: Vec<_> = sounds.into_iter().flatten().collect();
        self.volumes.retain(|v| sounds.contains(&v.of.sound));
        for (at, sound) in sounds.into_iter().enumerate() {
            if let Some(volume) = self.volumes.get(at).filter(|v| v.of.sound == sound) {
                volume.follow(&self.music, window, cx);
                continue;
            }
            let user = self.user;
            let volume = Volume::new(&self.music, SoundSource { user, sound }, window, cx);
            self.volumes.insert(at, volume);
        }
        cx.notify();
    }
}

impl Render for PersonVolumes {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        div().children(self.volumes.iter().map(|volume| {
            let (name, label) = match volume.of.sound {
                SharedSound::Music => ("volume-music", Key::VolumeMusic),
                SharedSound::Stream => ("volume-stream", Key::VolumeStream),
            };
            div()
                .debug_selector(|| name.into())
                .px(t.space.s2)
                .py(px(6.))
                .child(
                    div()
                        .mb(px(4.))
                        .text_size(t.text.xs)
                        .text_color(t.colors.text_muted)
                        .child(Text::new(label).resolve()),
                )
                .child(volume.line(&self.music, cx))
        }))
    }
}
