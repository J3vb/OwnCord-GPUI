//! The background picture in the theme editor (UI-126): picking one, taking
//! it away, and how much the chat's colour and a blur soften it.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyElement, Context, Entity, InteractiveElement as _, IntoElement as _, ObjectFit,
    ParentElement as _, PathPromptOptions, RenderImage, Styled as _, StyledImage as _,
    Subscription, Task, Window, div, img, px,
};
use owncord_client::themes::ThemePicture;
use owncord_services::ThemeDesk;
use owncord_services::themes::picture_problem;
use owncord_ui::{Button, ButtonKind, Key, SliderField, Text, Theme};

use crate::pages::section;
use crate::your_games::named;

/// How much of the chat's colour lies over a new picture, percent.
const DIM: u8 = 60;
const MAX_DIM: i64 = 90;
const MAX_BLUR: i64 = 20;

pub(crate) struct PicturePart {
    desk: Entity<ThemeDesk>,
    now: Option<ThemePicture>,
    /// It, blurred, once it is loaded.
    image: Option<Arc<RenderImage>>,
    working: bool,
    error: Option<Text>,
    dim: SliderField,
    blur: SliderField,
    /// Drawing the picture there is; each move of Blur starts it again.
    drawing: Task<()>,
    /// Picking and copying a new one, which nothing but closing may stop.
    copying: Task<()>,
    _subs: [Subscription; 3],
}

/// The place of a slider as a byte.
fn byte(value: i64) -> u8 {
    u8::try_from(value).unwrap_or(0)
}

impl PicturePart {
    pub(crate) fn new(
        desk: Entity<ThemeDesk>,
        now: Option<ThemePicture>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (dim, blur) = now.as_ref().map_or((DIM, 0), |p| (p.dim, p.blur));
        let dim = SliderField::new(0, MAX_DIM, 5, dim.into(), cx);
        let blur = SliderField::new(0, MAX_BLUR, 1, blur.into(), cx);
        let subs = [
            dim.subscribe(window, cx, |this: &mut Self, value, _, cx| {
                if let Some(now) = &mut this.now {
                    now.dim = byte(value);
                }
                cx.notify();
            }),
            blur.subscribe(window, cx, |this: &mut Self, value, _, cx| {
                if let Some(now) = &mut this.now {
                    now.blur = byte(value);
                }
                cx.notify();
            }),
            // Blurring takes a moment: once per move of the thumb.
            blur.subscribe_released(window, cx, |this: &mut Self, _, _, cx| this.load(cx)),
        ];
        let mut this = Self {
            desk,
            now,
            image: None,
            working: false,
            error: None,
            dim,
            blur,
            drawing: Task::ready(()),
            copying: Task::ready(()),
            _subs: subs,
        };
        this.load(cx);
        this
    }

    /// The picture as it would be saved.
    pub(crate) fn now(&self) -> Option<&ThemePicture> {
        self.now.as_ref()
    }

    /// The picture to draw, and how much lies over it.
    pub(crate) fn shown(&self) -> Option<(Arc<RenderImage>, u8)> {
        Some((self.image.clone()?, self.now.as_ref()?.dim))
    }

    /// Whether a picture is being copied.
    pub(crate) fn working(&self) -> bool {
        self.working
    }

    /// The editor closes.
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        self.drawing = Task::ready(());
        self.copying = Task::ready(());
        self.show(None, cx);
    }

    fn show(&mut self, image: Option<Arc<RenderImage>>, cx: &mut Context<Self>) {
        if let Some(old) = std::mem::replace(&mut self.image, image) {
            cx.drop_image(old, None);
        }
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(now) = &self.now else {
            return;
        };
        let load = (self.desk.read(cx)).load_picture(now.file.clone(), now.blur, cx);
        self.drawing = cx.spawn(async move |this, cx| {
            let image = load.await;
            this.update(cx, |this, cx| this.show(image, cx)).ok();
        });
    }

    /// Asks for a file and takes it.
    fn choose(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        self.error = None;
        cx.notify();
        self.copying = cx.spawn(async move |this, cx| {
            let path = match chosen.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Err(_)) => {
                    this.update(cx, |this, cx| {
                        this.error = Some(Text::new(Key::AttachUnavailable));
                        cx.notify();
                    })
                    .ok();
                    None
                }
                Ok(Ok(None)) | Err(_) => None,
            };
            if let Some(path) = path {
                this.update(cx, |this, cx| this.take(path, cx)).ok();
            }
        });
    }

    /// Copies the picture at `path` in and shows it.
    pub(crate) fn take(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let add = self.desk.read(cx).add_picture(path, cx);
        self.working = true;
        self.error = None;
        cx.notify();
        self.copying = cx.spawn(async move |this, cx| {
            let added = add.await;
            this.update(cx, |this, cx| {
                this.working = false;
                match added {
                    Ok(file) => {
                        this.now = Some(ThemePicture {
                            file,
                            dim: byte(this.dim.value(cx)),
                            blur: byte(this.blur.value(cx)),
                        });
                        this.load(cx);
                    }
                    Err(why) => this.error = Some(picture_problem(why)),
                }
                cx.notify();
            })
            .ok();
        });
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        self.now = None;
        self.drawing = Task::ready(());
        self.show(None, cx);
    }

    pub(crate) fn section(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let note = |text: Text, color| {
            div()
                .text_size(t.text.xs)
                .text_color(color)
                .child(text.resolve())
        };
        let (me, other) = (cx.entity().downgrade(), cx.entity().downgrade());
        let choose = if self.now.is_some() {
            Key::ThemePictureChange
        } else {
            Key::ThemePictureChoose
        };
        let choose = Button::new(
            "theme-picture-choose",
            ButtonKind::Secondary,
            Text::new(choose),
        )
        .disabled(self.working)
        .on_click(move |_, cx| {
            me.update(cx, |this, cx| this.choose(cx)).ok();
        });
        let remove = Button::new(
            "theme-picture-remove",
            ButtonKind::Secondary,
            Text::new(Key::ThemePictureRemove),
        )
        .disabled(self.working)
        .on_click(move |_, cx| {
            other.update(cx, |this, cx| this.remove(cx)).ok();
        });
        let slider = |id: &'static str, label, slider: &SliderField, value: Text| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .text_size(t.text.sm)
                .text_color(c.text_normal)
                .child(div().w(px(36.)).child(Text::new(label).resolve()))
                .child(
                    div()
                        .debug_selector(move || id.into())
                        .w(px(180.))
                        .min_w(px(80.))
                        .child(slider.render()),
                )
                .child(
                    div()
                        .w(px(48.))
                        .text_right()
                        .text_color(c.text_muted)
                        .child(value.resolve()),
                )
        };
        let picked = self.now.as_ref();
        let sliders = picked.map(|now| {
            let of = |key, value: u8| Text::new(key).arg("value", value.to_string());
            div()
                .max_w_full()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(slider(
                    "theme-picture-dim",
                    Key::ThemePictureDim,
                    &self.dim,
                    of(Key::SettingPercent, now.dim),
                ))
                .child(slider(
                    "theme-picture-blur",
                    Key::ThemePictureBlur,
                    &self.blur,
                    of(Key::SettingPixels, now.blur),
                ))
        });
        let thumb = self.image.clone().map(|image| {
            div()
                .debug_selector(|| "theme-picture-thumb".into())
                .flex_none()
                .w(px(96.))
                .h(px(56.))
                .rounded(px(3.))
                .overflow_hidden()
                .child(img(image).size_full().object_fit(ObjectFit::Cover))
        });
        let row = div()
            .py(px(10.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .children(thumb)
            .child(named("theme-picture-choose", choose))
            .children(picked.map(|_| named("theme-picture-remove", remove)))
            .child(div().flex_1())
            .children(sliders);
        let mut rows = vec![
            div()
                .py(px(10.))
                .child(note(Text::new(Key::ThemePictureDesc), c.text_muted))
                .into_any_element(),
            row.into_any_element(),
        ];
        if self.working {
            let working = note(Text::new(Key::ThemePictureWorking), c.text_muted);
            rows.push(div().py(px(8.)).child(working).into_any_element());
        }
        if let Some(error) = &self.error {
            let error = named("theme-picture-error", note(error.clone(), c.text_danger));
            rows.push(error.py(px(8.)).into_any_element());
        }
        section(Key::ThemePicture, rows, cx)
    }
}
