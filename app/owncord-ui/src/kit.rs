//! The facade over gpui-kit (section 10.3, D-01). This is the only module
//! in the workspace that names `gpui_kit`; features use these wrappers, so a
//! breaking gpui-kit release changes one crate.

mod button_ring;
mod menu_head;
mod menu_mark;
mod slider_line;

use std::borrow::Cow;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, AppContext as _, AssetSource, Context, ElementId, Entity, FocusHandle,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, Subscription, Task, Window, WindowOptions, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox as KitCheckbox;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch as KitSwitch;
use gpui_kit::component::{Icon as KitIcon, Sizable as _};

use crate::server_marks::{AwaySign, Ground, ServerFace};
use crate::text::{Key, Text, UserText};
use crate::theme::{Theme, ThemeTokens};

pub use menu_head::MenuTile;
pub use menu_mark::MenuMark;

pub use gpui_kit::assets::IconName;
pub use gpui_kit::base::input::Paste;
pub use gpui_kit::base::{FocusTrapElement, Root};

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        Hash,
        ExternalLink,
        Volume2,
        Headphones,
        Users,
        MessageSquare,
        Send,
        ShieldCheck,
        X,
        PictureInPicture2,
        ExternalLink,
        Server,
        WifiOff,
        Wifi,
        MicOff,
        HeadphoneOff,
        Mail,
        Lock,
        Video,
        Monitor,
        Music,
        AudioLines,
        Activity,
        Eye,
        Phone,
        PhoneOff,
        PhoneIncoming,
        Moon,
        ArrowRight,
        ArrowUp,
        ArrowDown,
        Shield,
        Image,
        ImageOff,
        Download,
        FileText,
        FileArchive,
        FileCode,
        FileImage,
        FileVideoCamera,
        Keyboard,
        KeyRound,
        ScrollText,
        LogOut,
        Reply,
        Pin,
        PinOff,
        Trash,
        Ellipsis,
        Copy,
        Pencil,
        FolderPlus,
        Clock,
        FaceSlightlySmiling,
        FaceSlightlySmilingPlus,
        Hand,
        Leaf,
        Pizza,
        Car,
        Gamepad2,
        Lightbulb,
        Flag,
        Link,
        MessagesSquare,
        Archive,
        LockOpen,
        Play,
        Pause,
        VolumeX,
        AtSign,
        Megaphone,
        Ban,
        MonitorSmartphone,
        ServerCog,
        Plus,
        Link,
        UserPlus,
        CheckCheck,
        Timer,
        Funnel,
        ZoomIn,
        ZoomOut,
        LayoutGrid,
        List,
        Columns2,
        GalleryVertical,
        Tag,
        Maximize,
        Minimize,
        EyeOff,
        CameraOff,
        TriangleAlert,
        CircleCheck,
        CircleX,
        CircleDashed,
        ShieldAlert,
        ShieldQuestionMark,
        LogIn,
        Square,
        CheckCheck,
        BellOff,
        Bell,
        Link,
        Circle,
        CircleDot,
        ChevronUp,
        ChevronsDownUp,
        Paperclip,
        Upload,
        SendHorizontal,
        Sticker,
        ArrowLeft,
        FolderMinus,
        Palette,
        Settings2,
        SquareCheck,
        ChartBar,
        Forward,
        Mic
    ]
);

/// The bundled icons: the kit's component icons plus the few the shell
/// adds.
#[derive(Debug, Clone, Copy, Default)]
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        match ExtraIcons.load(path)? {
            Some(bytes) => Ok(Some(bytes)),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        let mut all = gpui_kit::assets::Assets.list(path)?;
        all.extend(ExtraIcons.list(path)?);
        all.sort();
        all.dedup();
        Ok(all)
    }
}

/// The application with the platform and bundled icons.
pub fn application() -> gpui::Application {
    gpui_kit::application().with_assets(AppAssets)
}

/// Initialises the kit and installs the default theme (Gunmetal).
pub fn init(cx: &mut App) {
    crate::fonts::install(cx);
    gpui_kit::init(cx);
    // The kit has Shift+F10 only.
    cx.bind_keys([gpui::KeyBinding::new(
        "menu",
        gpui_kit::component::menu::ShowContextMenu,
        None,
    )]);
    Theme::install(ThemeTokens::gunmetal(), cx);
}

/// Caret blink: on in a focused input, off after 30 s without activity
/// (section 8: nothing draws continuously while idle, B7).
pub const CARET_BLINK: Duration = Duration::from_millis(500);
/// When the caret stops blinking.
pub const CARET_IDLE: Duration = Duration::from_secs(30);

/// Maps the tokens onto the kit's theme (section 10.4: once per change).
/// Goes through `Theme::update`, which keeps the kit's render tokens in
/// step with its colours (G-126).
pub(crate) fn apply_theme(t: &ThemeTokens, cx: &mut App) {
    if !cx.has_global::<gpui_kit::component::Theme>() {
        return;
    }
    let t = *t;
    gpui_kit::component::Theme::update(cx, move |k| map_theme(&t, k));
}

fn map_theme(t: &ThemeTokens, k: &mut gpui_kit::component::Theme) {
    let c = t.colors;
    k.background = c.bg_primary;
    k.foreground = c.text_normal;
    k.border = c.border;
    k.input = c.border_control;
    k.ring = c.focus_ring;
    k.caret = c.text_normal;
    k.selection = c.selection();
    k.muted = c.bg_secondary;
    k.muted_foreground = c.text_muted;
    k.popover = c.bg_secondary;
    k.popover_foreground = c.text_normal;
    k.accent = c.modifier_hover;
    k.accent_foreground = menu_head::highlight_ink(c.text_normal);
    k.primary = c.accent;
    k.primary_hover = c.accent_hover;
    k.primary_active = c.accent_active;
    k.primary_foreground = c.on_accent;
    let button = t.button();
    k.button_primary = button.rest;
    k.button_primary_hover = button.hover;
    k.button_primary_active = button.active;
    k.button_primary_foreground = button.text;
    k.secondary = c.bg_input;
    k.secondary_hover = c.bg_active;
    k.secondary_active = c.bg_active;
    k.secondary_foreground = c.text_normal;
    // The kit's plain button (`ButtonKind::Secondary`) has its own colours
    // (G-572).
    k.button = c.bg_input;
    k.button_hover = c.bg_active;
    k.button_active = c.bg_active;
    k.button_foreground = c.text_normal;
    k.button_secondary = c.bg_input;
    k.button_secondary_hover = c.bg_active;
    k.button_secondary_active = c.bg_active;
    k.button_secondary_foreground = c.text_normal;
    k.danger = c.danger_fill;
    k.danger_hover = c.danger_fill_hover;
    k.danger_active = c.danger_fill_hover;
    k.danger_foreground = c.on_fill;
    k.button_danger = c.danger_fill;
    k.button_danger_hover = c.danger_fill_hover;
    k.button_danger_active = c.danger_fill_hover;
    k.button_danger_foreground = c.on_fill;
    k.button_success = c.success_fill;
    k.button_success_hover = c.success_fill_hover();
    k.button_success_active = c.success_fill_hover();
    k.button_success_foreground = c.on_fill;
    k.link = c.text_link;
    // The knob is the same on both: black or white, as the accent takes it.
    k.switch = c.border_control;
    k.switch_thumb = c.on_accent;
    k.slider_bar = c.accent;
    k.slider_thumb = c.on_fill;
    k.scrollbar_thumb = c.scrollbar_thumb;
    k.scrollbar_thumb_hover = c.text_muted;
    k.scrollbar_mode = gpui_kit::component::scroll::ScrollbarMode::Always;
    k.title_bar = c.bg_tertiary;
    k.title_bar_border = c.bg_tertiary;
    // Solid: outside the frame there is only the desktop.
    k.window_border = c.bg_tertiary.blend(c.border_strong);
    k.radius = t.radius.sm;
    k.radius_lg = t.radius.lg;
    k.font_family = crate::fonts::UI_FONT.into();
    k.mono_font_family = crate::fonts::MONO_FONT.into();
    k.font_size = t.text.lg;
    k.shadow = false;
    k.cursor_blink = gpui_kit::component::input::CursorBlink::blinking(CARET_BLINK)
        .with_idle_timeout(CARET_IDLE);
}

/// The families the kit draws normal and code text with.
#[cfg(test)]
pub(crate) fn families(cx: &App) -> [String; 2] {
    let k = gpui_kit::component::Theme::global(cx);
    [k.font_family.to_string(), k.mono_font_family.to_string()]
}

/// Opens a window whose root hosts the kit's dialogs and popovers.
pub fn open_window<V: Render>(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> Task<gpui::Result<(AnyWindowHandle, Entity<V>)>> {
    gpui_kit::open_window(options, cx, build)
}

/// The part of `value`, the text `s` holds, before the caret; `None` while
/// text is selected or an input method is composing.
fn before_caret<S: gpui::EntityInputHandler>(
    s: &mut S,
    value: &str,
    window: &mut Window,
    cx: &mut Context<S>,
) -> Option<String> {
    if s.marked_text_range(window, cx).is_some() {
        return None;
    }
    let sel = s.selected_text_range(false, window, cx)?;
    sel.range
        .is_empty()
        .then(|| utf16_prefix(value, sel.range.end).to_owned())
}

/// Replaces byte `start` up to the caret of `value`, the text `s` holds.
fn replace_before<S: gpui::EntityInputHandler>(
    s: &mut S,
    value: &str,
    start: usize,
    with: &str,
    window: &mut Window,
    cx: &mut Context<S>,
) {
    let Some(sel) = s.selected_text_range(false, window, cx) else {
        return;
    };
    let Some(head) = utf16_prefix(value, sel.range.end).get(..start) else {
        return;
    };
    let from = head.encode_utf16().count();
    s.replace_text_in_range(Some(from..sel.range.end), with, window, cx);
}

/// What a text field reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldEvent {
    /// The text changed.
    Changed,
    /// Enter was pressed (without Shift).
    Submit,
}

/// A single-line text input with IME support (section 10.3).
#[derive(Debug, Clone)]
pub struct TextField {
    state: Entity<InputState>,
    /// Read-only ([`Self::set_locked`]). Drawing the field sets its state
    /// each time, so the state alone does not keep it.
    locked: Rc<std::cell::Cell<bool>>,
}

impl TextField {
    /// A field with `placeholder`; `masked` hides the text (passwords).
    pub fn new(placeholder: Text, masked: bool, window: &mut Window, cx: &mut App) -> Self {
        let state = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder.resolve())
                .masked(masked)
        });
        Self {
            state,
            locked: Rc::default(),
        }
    }

    /// The field shows dots while streamer mode is on.
    #[must_use]
    pub fn sensitive(self, window: &mut Window, cx: &mut App) -> Self {
        self.state.update(cx, |s, cx| {
            s.set_masked(crate::streamer::on(cx), window, cx);
            cx.observe_global_in::<crate::streamer::Streaming>(window, |s, window, cx| {
                s.set_masked(crate::streamer::on(cx), window, cx);
            })
            .detach();
        });
        self
    }

    /// The current text.
    pub fn value(&self, cx: &App) -> SharedString {
        self.state.read(cx).value()
    }

    /// Replaces the text.
    pub fn set_value(&self, value: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
        let value = value.into();
        self.state
            .update(cx, |s, cx| s.set_value(value, window, cx));
    }

    /// Empties a password field; its eye is closed again.
    pub fn clear_password(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.set_masked(true, window, cx);
        });
    }

    /// Whether the text is hidden (tests).
    #[cfg(any(test, feature = "test-support"))]
    pub fn is_masked(&self, cx: &App) -> bool {
        self.state.read(cx).presentation().is_masked()
    }

    /// Puts `value` at the caret, over the selection.
    pub fn insert(&self, value: &str, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| {
            gpui::EntityInputHandler::replace_text_in_range(s, None, value, window, cx);
        });
    }

    /// Replaces the placeholder.
    pub fn set_placeholder(&self, placeholder: Text, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| {
            s.set_placeholder(placeholder.resolve(), window, cx)
        });
    }

    /// Moves keyboard focus here.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Whether an input method is composing (the marked text is not final).
    pub fn is_composing(&self, cx: &App) -> bool {
        self.state.read(cx).is_composing()
    }

    /// Whether the field has keyboard focus.
    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        gpui::Focusable::focus_handle(self.state.read(cx), cx).is_focused(window)
    }

    /// The text before the caret; `None` while text is selected or an
    /// input method is composing.
    pub fn text_before_caret(&self, window: &mut Window, cx: &mut App) -> Option<String> {
        self.state.update(cx, |s, cx| {
            let value = s.value();
            before_caret(s, &value, window, cx)
        })
    }

    /// Replaces the text from byte `start` of the text before the caret up
    /// to the caret with `with`; the caret then sits after it.
    pub fn replace_before_caret(
        &self,
        start: usize,
        with: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.state.update(cx, |s, cx| {
            let value = s.value();
            replace_before(s, &value, start, with, window, cx);
        });
    }

    /// Moves keyboard focus here with the whole text selected.
    pub fn focus_all(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
    }

    /// Calls `f` on every change and on Enter.
    pub fn subscribe<T: 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<T>,
        f: impl Fn(&mut T, FieldEvent, &mut Window, &mut Context<T>) + 'static,
    ) -> Subscription {
        cx.subscribe_in(
            &self.state,
            window,
            move |this, _, ev: &InputEvent, w, cx| match ev {
                InputEvent::Change => f(this, FieldEvent::Changed, w, cx),
                InputEvent::PressEnter { shift: false, .. } => f(this, FieldEvent::Submit, w, cx),
                _ => {}
            },
        )
    }

    /// Calls `f` when the field loses the focus.
    pub fn on_blur<T: 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<T>,
        f: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    ) -> Subscription {
        cx.subscribe_in(
            &self.state,
            window,
            move |this, _, ev: &InputEvent, w, cx| {
                if matches!(ev, InputEvent::Blur) {
                    f(this, w, cx);
                }
            },
        )
    }

    /// Makes the field read-only, or lets the user type again. Its text
    /// stays and can be selected and copied.
    pub fn set_locked(&self, locked: bool, cx: &mut App) {
        self.locked.set(locked);
        self.state.update(cx, |s, cx| s.set_readonly(locked, cx));
    }

    fn input(&self, id: ElementId) -> Input {
        Input::new(&self.state).id(id).readonly(self.locked.get())
    }

    /// The element, `id` for tests and focus order.
    pub fn render(&self, id: ElementId) -> impl IntoElement + use<> {
        self.input(id).large()
    }

    /// The field with how many of its `max` characters are used at the end,
    /// red past them.
    pub fn render_counted(
        &self,
        id: ElementId,
        used: usize,
        max: usize,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let t = Theme::of(cx);
        let color = if used > max {
            t.colors.text_danger
        } else {
            t.colors.text_muted
        };
        self.input(id).large().suffix(
            gpui::div()
                .text_size(t.text.xs)
                .text_color(color)
                .child(format!("{used}/{max}")),
        )
    }

    /// The field of a list's search: a magnifier before the text.
    pub fn render_search(&self, id: ElementId, cx: &App) -> impl IntoElement + use<> {
        let muted = Theme::of(cx).colors.text_muted;
        self.input(id)
            .prefix(icon(IconName::Search).size(gpui::px(14.)).text_color(muted))
    }

    /// A masked field with an eye button that shows the text.
    pub fn render_password(&self, id: ElementId) -> impl IntoElement + use<> {
        self.input(id).large().mask_toggle()
    }

    /// The field without its own border and fill, for a box drawn around
    /// it (the top bar's search).
    pub fn render_plain(&self, id: ElementId) -> impl IntoElement + use<> {
        self.input(id).appearance(false).small()
    }

    /// Plays what a platform input method sends: marked `text` with the
    /// caret at `caret` (UTF-16), or an empty text that cancels.
    #[cfg(feature = "test-support")]
    pub fn simulate_preedit(&self, text: &str, caret: usize, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| {
            gpui::EntityInputHandler::replace_and_mark_text_in_range(
                s,
                None,
                text,
                Some(caret..caret),
                window,
                cx,
            )
        });
    }
}

/// What a [`ComposerEditor`] reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposerEvent {
    /// The text changed (typing, paste, an IME commit).
    Changed,
    /// Enter (without Shift) asked to send. Never raised for the Enter that
    /// an input method uses to commit a composition.
    Submit,
}

/// Most rows the composer grows to before it scrolls.
pub const COMPOSER_MAX_ROWS: usize = 10;

/// The message composer (section 10.3): multi-line, grows from one row to
/// [`COMPOSER_MAX_ROWS`], Enter sends, Shift+Enter inserts a newline, IME
/// through the kit's input handler. Mentions, emoji tokens and caret-anchored
/// popups build on this type in phase 2.
#[derive(Debug, Clone)]
pub struct ComposerEditor {
    state: Entity<TextareaState>,
    /// Read-only ([`Self::set_locked`]).
    locked: std::rc::Rc<std::cell::Cell<bool>>,
}

impl ComposerEditor {
    /// An empty composer with `placeholder`.
    pub fn new(placeholder: Text, window: &mut Window, cx: &mut App) -> Self {
        let state = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, COMPOSER_MAX_ROWS)
                .submit_on_enter(true)
                .placeholder(placeholder.resolve())
        });
        Self {
            state,
            locked: std::rc::Rc::default(),
        }
    }

    /// A plain multi-line field (About me): `min_rows` to `max_rows` high,
    /// Enter types a new line. Draw it with [`Self::render_area`].
    pub fn area(
        placeholder: Text,
        min_rows: usize,
        max_rows: usize,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let state = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(min_rows, max_rows)
                .placeholder(placeholder.resolve())
        });
        Self {
            state,
            locked: std::rc::Rc::default(),
        }
    }

    /// Whether it is read-only.
    pub fn is_locked(&self) -> bool {
        self.locked.get()
    }

    /// Makes the field read-only, or lets the user type again. Its text
    /// stays, can be selected and copied, and can still be set from here. A
    /// composition under way becomes typed text first.
    pub fn set_locked(&self, locked: bool, window: &mut Window, cx: &mut App) {
        if locked {
            self.end_composition(window, cx);
        }
        self.locked.set(locked);
        self.state.update(cx, |s, cx| s.set_readonly(locked, cx));
    }

    /// The current text, including any text an IME is still composing.
    pub fn value(&self, cx: &App) -> SharedString {
        self.state.read(cx).value()
    }

    /// Whether an input method is composing (the marked text is not final).
    pub fn is_composing(&self, cx: &App) -> bool {
        self.state.read(cx).is_composing()
    }

    /// Keeps the text an input method is composing as typed text and ends
    /// the composition here, as the platforms do when a field loses focus.
    /// Call it before the text is parked or sent elsewhere: GPUI has no call
    /// that cancels the platform's composition (G-245), so a key the input
    /// method still sends lands in the composer as new text.
    pub fn end_composition(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| {
            use gpui::EntityInputHandler as _;
            let Some(marked) = s.marked_text_range(window, cx) else {
                return;
            };
            // The input method's caret may sit inside the marked text; put it
            // after the text before it becomes plain text, so typing goes on
            // at the end.
            if let Some(text) = s.text_for_range(marked.clone(), &mut None, window, cx) {
                let end = text.encode_utf16().count();
                s.replace_and_mark_text_in_range(Some(marked), &text, Some(end..end), window, cx);
            }
            s.unmark_text(window, cx);
        });
    }

    /// Replaces the text. The caret is not moved to its end and no
    /// change event is raised (G-466); [`Self::insert`] into an empty field
    /// does both.
    pub fn set_value(&self, value: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
        let value = value.into();
        self.state
            .update(cx, |s, cx| s.set_value(value, window, cx));
    }

    /// The text before the caret; `None` while text is selected or an
    /// input method is composing.
    pub fn text_before_caret(&self, window: &mut Window, cx: &mut App) -> Option<String> {
        self.state.update(cx, |s, cx| {
            let value = s.value();
            before_caret(s, &value, window, cx)
        })
    }

    /// Replaces the text from byte `start` of the text before the caret up
    /// to the caret with `with`; the caret then sits after it.
    pub fn replace_before_caret(
        &self,
        start: usize,
        with: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.state.update(cx, |s, cx| {
            let value = s.value();
            replace_before(s, &value, start, with, window, cx);
        });
    }

    /// Puts `value` at the caret, which then sits after it. A field made
    /// with a text to change uses this: `set_value` before the first frame
    /// leaves the caret at the start.
    pub fn insert(&self, value: &str, window: &mut Window, cx: &mut App) {
        let locked = self.locked.get();
        self.state.update(cx, |s, cx| {
            // A read-only field refuses what comes in as typed text.
            s.set_readonly(false, cx);
            gpui::EntityInputHandler::replace_text_in_range(s, None, value, window, cx);
            s.set_readonly(locked, cx);
        });
    }

    /// Wraps the selection in `marker`, or takes it off again.
    fn toggle_marker(&self, marker: &str, window: &mut Window, cx: &mut App) {
        if self.is_composing(cx) {
            return;
        }
        self.state.update(cx, |s, cx| {
            let value = s.value();
            let Some(w) = owncord_text::format::wrap(&value, s.selected_range(), marker) else {
                return;
            };
            let units = |to: usize| value.get(..to).unwrap_or(&value).encode_utf16().count();
            let range = units(w.range.start)..units(w.range.end);
            gpui::EntityInputHandler::replace_text_in_range(s, Some(range), &w.with, window, cx);
            s.set_selected_range(w.select, cx);
        });
    }

    /// Replaces the placeholder.
    pub fn set_placeholder(&self, placeholder: Text, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| {
            s.set_placeholder(placeholder.resolve(), window, cx)
        });
    }

    /// The placeholder shown while the field is empty.
    pub fn placeholder(&self, cx: &App) -> SharedString {
        self.state.read(cx).presentation().placeholder().clone()
    }

    /// Moves keyboard focus here.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| s.focus(window, cx));
    }

    /// The field's focus.
    pub fn focus_handle(&self, cx: &App) -> gpui::FocusHandle {
        gpui::Focusable::focus_handle(self.state.read(cx), cx)
    }

    /// Whether the composer has keyboard focus.
    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        gpui::Focusable::focus_handle(self.state.read(cx), cx).is_focused(window)
    }

    /// Plays what a platform input method sends: marked `text` with the
    /// caret at `caret` (UTF-16), or an empty text that cancels.
    #[cfg(feature = "test-support")]
    pub fn simulate_preedit(&self, text: &str, caret: usize, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| {
            gpui::EntityInputHandler::replace_and_mark_text_in_range(
                s,
                None,
                text,
                Some(caret..caret),
                window,
                cx,
            )
        });
    }

    /// Plays an input method committing `text`.
    #[cfg(feature = "test-support")]
    pub fn simulate_commit(&self, text: &str, window: &mut Window, cx: &mut App) {
        self.state.update(cx, |s, cx| {
            gpui::EntityInputHandler::replace_text_in_range(s, None, text, window, cx)
        });
    }

    /// The bytes of the text that are selected, which typing replaces.
    pub fn selected(&self, cx: &App) -> std::ops::Range<usize> {
        self.state.read(cx).selected_range()
    }

    /// Asks to send, as Enter does (the Send button).
    pub fn submit(&self, cx: &mut App) {
        self.state.update(cx, |_, cx| {
            cx.emit(InputEvent::PressEnter {
                secondary: false,
                shift: false,
            });
        });
    }

    /// Calls `f` on every change and on Enter.
    pub fn subscribe<T: 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<T>,
        f: impl Fn(&mut T, ComposerEvent, &mut Window, &mut Context<T>) + 'static,
    ) -> Subscription {
        cx.subscribe_in(
            &self.state,
            window,
            move |this, _, ev: &InputEvent, w, cx| match ev {
                InputEvent::Change => f(this, ComposerEvent::Changed, w, cx),
                InputEvent::PressEnter { shift: false, .. } => {
                    f(this, ComposerEvent::Submit, w, cx)
                }
                _ => {}
            },
        )
    }

    /// The element, `id` for tests and focus order.
    pub fn render(&self, id: ElementId) -> impl IntoElement + use<> {
        self.framed(id, self.field())
    }

    /// As [`Self::render`], with room kept free at the box's left and right
    /// ends for buttons drawn over it. `on_paste` sees what is pasted first (a
    /// picture, copied files): `true` takes it, `false` pastes its text.
    pub fn render_with(
        &self,
        id: ElementId,
        (start, end): (Pixels, Pixels),
        on_paste: impl Fn(&gpui::ClipboardItem, &mut Window, &mut App) -> bool + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        let mut field = self.field().on_paste(on_paste).pr(end);
        if start > Pixels::ZERO {
            field = field.pl(start);
        }
        self.framed(id, field)
    }

    fn field(&self) -> Textarea {
        Textarea::new(&self.state).readonly(self.locked.get())
    }

    fn framed(&self, id: ElementId, field: Textarea) -> gpui::Stateful<gpui::Div> {
        let editor = self.clone();
        gpui::div()
            .relative()
            .id(id)
            .w_full()
            // Ctrl+B, Ctrl+I and Ctrl+U put markdown markers around the
            // selection.
            //
            // The kit's submit-on-Enter raises its event and lets the key go
            // on, and a key nothing takes is typed: the Enter would land as a
            // newline after the send (G-246). Key listeners run after the
            // bindings, so stopping it here keeps the submit and drops the
            // newline. Shift+Enter is the editor's own newline.
            .capture_key_down(move |ev, window, cx| {
                let m = &ev.keystroke.modifiers;
                if m.secondary(cx)
                    && !m.alt
                    && !m.shift
                    && let Some(marker) = owncord_text::format::marker_for(&ev.keystroke.key)
                {
                    editor.toggle_marker(marker, window, cx);
                    cx.stop_propagation();
                    return;
                }
                if ev.keystroke.key == "enter" && !m.shift && !m.alt {
                    cx.stop_propagation();
                }
            })
            .child(field)
    }

    /// The element of a field made with [`Self::area`].
    pub fn render_area(&self, id: ElementId) -> impl IntoElement + use<> {
        gpui::div().id(id).w_full().child(self.field())
    }

    /// As [`Self::render_area`] without the field's own box, for one drawn
    /// around it.
    pub fn render_area_bare(&self, id: ElementId) -> impl IntoElement + use<> {
        gpui::div()
            .id(id)
            .w_full()
            .child(self.field().appearance(false))
    }

    /// As [`Self::render_area`]; `on_paste` as for [`Self::render_with`].
    pub fn render_area_with(
        &self,
        id: ElementId,
        on_paste: impl Fn(&gpui::ClipboardItem, &mut Window, &mut App) -> bool + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        gpui::div()
            .id(id)
            .w_full()
            .child(self.field().on_paste(on_paste))
    }
}

/// A horizontal slider over whole numbers; arrow keys move it one step.
#[derive(Debug, Clone)]
pub struct SliderField {
    state: Entity<SliderState>,
}

impl SliderField {
    /// A slider from `min` to `max` in steps of `step`, at `value`.
    pub fn new(min: i64, max: i64, step: i64, value: i64, cx: &mut App) -> Self {
        #[expect(clippy::cast_precision_loss, reason = "settings are small numbers")]
        let f = |v: i64| v as f32;
        let state = cx.new(|_| {
            SliderState::new()
                .min(f(min))
                .max(f(max))
                .step(f(step))
                .default_value(f(value))
        });
        Self { state }
    }

    /// Where the thumb is.
    pub fn value(&self, cx: &App) -> i64 {
        whole(self.state.read(cx).value().end())
    }

    /// Moves the thumb to `value`; raises no change.
    pub fn set_value(&self, value: i64, window: &mut Window, cx: &mut App) {
        if self.value(cx) != value {
            #[expect(clippy::cast_precision_loss, reason = "settings are small numbers")]
            let value = value as f32;
            self.state
                .update(cx, |s, cx| s.set_value(value, window, cx));
        }
    }

    /// Calls `f` with each new value while the user moves the thumb.
    pub fn subscribe<T: 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<T>,
        f: impl Fn(&mut T, i64, &mut Window, &mut Context<T>) + 'static,
    ) -> Subscription {
        cx.subscribe_in(
            &self.state,
            window,
            move |this, _, ev: &SliderEvent, w, cx| {
                if let SliderEvent::Change(v) = ev {
                    f(this, whole(v.end()), w, cx);
                }
            },
        )
    }

    /// Calls `f` once with the value the user let go of the thumb at, and
    /// after each step from the keyboard.
    pub fn subscribe_released<T: 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<T>,
        f: impl Fn(&mut T, i64, &mut Window, &mut Context<T>) + 'static,
    ) -> Subscription {
        cx.subscribe_in(
            &self.state,
            window,
            move |this, _, ev: &SliderEvent, w, cx| match ev {
                SliderEvent::Release(v) => f(this, whole(v.end()), w, cx),
                SliderEvent::Change(_) => cx.notify(),
            },
        )
    }

    /// The element; it fills the width it is given.
    pub fn render(&self) -> impl IntoElement + use<> {
        slider_line::Lined(Slider::new(&self.state))
    }

    /// The thumb without a bar, for a slider over a drawn one.
    pub(crate) fn render_bare(&self) -> impl IntoElement + use<> {
        Slider::new(&self.state).bg(gpui::transparent_black())
    }
}

/// A small button that shows `face` and opens `content` under it; Escape or
/// a click outside closes it.
pub(crate) fn swatch_popover<E: IntoElement>(
    id: impl Into<ElementId>,
    face: impl IntoElement,
    label: Text,
    content: impl Fn(&App) -> E + 'static,
) -> impl IntoElement {
    let id = id.into();
    let button = KitButton::new(id.clone())
        .tooltip(label.resolve())
        .child(face);
    let button = Button::styled(button, ButtonKind::Ghost).tiny();
    button.inside(move |button| {
        Popover::new(ElementId::Name(format!("{id}-popover").into()))
            .trigger(button)
            .content(move |_, _, cx| content(cx))
    })
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "settings are small numbers"
)]
fn whole(v: f32) -> i64 {
    v.round() as i64
}

/// Reduces motion always, or as the computer asks (`follow_system`), or
/// never. The kit reads the computer's own switch (G-580).
pub fn set_motion(reduce: bool, follow_system: bool, cx: &mut App) {
    use gpui_kit::base::{ReduceMotionPreference, set_reduce_motion_preference};
    let preference = match (reduce, follow_system) {
        (true, _) => ReduceMotionPreference::Reduce,
        (false, true) => ReduceMotionPreference::System,
        (false, false) => ReduceMotionPreference::Allow,
    };
    set_reduce_motion_preference(preference, cx);
}

/// How a button looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    /// The accent fill.
    Primary,
    /// A neutral fill.
    Secondary,
    /// Destructive.
    Danger,
    /// Picking up a call.
    Success,
    /// No fill until hovered (icon buttons).
    Ghost,
}

/// A button with a label or an icon.
#[derive(IntoElement)]
pub struct Button {
    inner: KitButton,
    kind: ButtonKind,
}

impl Button {
    /// A labelled button.
    pub fn new(id: impl Into<ElementId>, kind: ButtonKind, label: Text) -> Self {
        Self::styled(KitButton::new(id).label(label.resolve()), kind)
    }

    /// A button labelled with user content (a device name).
    pub fn user(id: impl Into<ElementId>, kind: ButtonKind, label: UserText) -> Self {
        Self::styled(KitButton::new(id).label(label.0), kind)
    }

    /// A button whose label was resolved already (a toast's).
    pub(crate) fn resolved(
        id: impl Into<ElementId>,
        kind: ButtonKind,
        label: SharedString,
    ) -> Self {
        Self::styled(KitButton::new(id).label(label), kind)
    }

    /// An icon-only button; `label` names it for tooltips.
    pub fn icon(id: impl Into<ElementId>, icon: IconName, label: Text) -> Self {
        Self::styled(
            KitButton::new(id)
                .icon(KitIcon::new(icon))
                .tooltip(label.resolve()),
            ButtonKind::Ghost,
        )
    }

    /// A quiet button as wide as its parent and `height` high, its top
    /// corners rounded by `top`, that shows `content` (the server's name over
    /// the channels).
    pub fn filled_by(
        id: impl Into<ElementId>,
        height: gpui::Pixels,
        top: gpui::Pixels,
        content: impl IntoElement,
    ) -> Self {
        Self::styled(
            KitButton::new(id)
                .w_full()
                .h(height)
                .rounded(gpui::px(0.))
                .rounded_t(top)
                .child(gpui::div().w_full().child(content)),
            ButtonKind::Ghost,
        )
    }

    fn styled(b: KitButton, kind: ButtonKind) -> Self {
        let inner = match kind {
            ButtonKind::Primary => b.primary(),
            ButtonKind::Secondary => b.secondary(),
            ButtonKind::Danger => b.danger(),
            ButtonKind::Success => b.success(),
            ButtonKind::Ghost => b.ghost(),
        };
        let inner = inner.tab_stop(crate::row_focus::stops());
        Self { inner, kind }
    }

    /// Puts `icon` before the label.
    #[must_use]
    pub fn leading_icon(mut self, icon: IconName) -> Self {
        self.inner = self.inner.icon(KitIcon::new(icon));
        self
    }

    /// Shows the arrow of a button that opens a list of choices.
    #[must_use]
    pub fn caret(mut self) -> Self {
        self.inner = self.inner.dropdown_caret(true);
        self
    }

    /// Shows a busy spinner and ignores clicks.
    #[must_use]
    pub fn loading(mut self, loading: bool) -> Self {
        self.inner = self.inner.loading(loading);
        self
    }

    /// Ignores clicks.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.inner = gpui_kit::component::Disableable::disabled(self.inner, disabled);
        self
    }

    /// Stays lit while what it opens is open.
    #[must_use]
    pub fn selected(mut self, selected: bool) -> Self {
        self.inner = gpui_kit::component::Selectable::selected(self.inner, selected);
        self
    }

    /// The small size (a message's hover bar).
    #[must_use]
    pub fn small(mut self) -> Self {
        self.inner = self.inner.small();
        self
    }

    /// The smallest size (the arrow on a larger button).
    #[must_use]
    pub fn tiny(mut self) -> Self {
        self.inner = self.inner.xsmall();
        self
    }

    /// Fills the parent's width.
    #[must_use]
    pub fn full_width(mut self) -> Self {
        self.inner = self.inner.w_full();
        self
    }

    /// The large size (sign-in form).
    #[must_use]
    pub fn large(mut self) -> Self {
        self.inner = self.inner.large();
        self
    }

    /// Focuses through `handle`, so a dialog can give this button the
    /// initial focus (Enter and Space then press it).
    #[must_use]
    pub fn track_focus(mut self, handle: &FocusHandle) -> Self {
        self.inner = self.inner.track_focus(handle);
        self
    }

    /// Whether Tab stops at it, as it does by default.
    #[must_use]
    pub fn tab_stop(mut self, stop: bool) -> Self {
        self.inner = self.inner.tab_stop(stop);
        self
    }

    /// Writes the label in `color` (a quiet button that ends something).
    #[must_use]
    pub fn label_color(mut self, color: gpui::Hsla) -> Self {
        self.inner = self.inner.text_color(color);
        self
    }

    /// The handler for a click or Enter/Space while focused.
    #[must_use]
    pub fn on_click(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.inner = self.inner.on_click(move |_, w, cx| f(w, cx));
        self
    }
}

/// A menu entry's handler.
pub type MenuHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// One entry of a menu.
#[derive(Clone)]
pub struct MenuItem {
    label: SharedString,
    kind: EntryKind,
    icon: Option<IconName>,
    key: Option<MenuKey>,
    /// A radio entry: whether it is the one picked.
    picked: Option<bool>,
    /// A choice of its own: whether it is on.
    checked: Option<bool>,
    detail: Option<SharedString>,
    danger: bool,
    disabled: bool,
    browser: bool,
    server: Option<ServerRow>,
}

/// A server in a menu.
#[derive(Clone)]
struct ServerRow {
    key: SharedString,
    unread: bool,
    mentions: u32,
    away: Option<AwaySign>,
}

/// What an entry is, with what a click does.
#[derive(Clone)]
enum EntryKind {
    Action(MenuHandler),
    Submenu(Vec<MenuItem>),
    /// What the menu is about, above the entries: its kind ("CHANNEL"), with
    /// the name in the label.
    Header(SharedString),
    /// Whose thing the menu is for: a note after the name in the label.
    About(SharedString),
    /// A row of buttons.
    Tiles(Rc<[MenuTile]>),
    Separator,
}

impl MenuItem {
    /// An entry labelled `label`.
    pub fn new(label: Text, on_click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self::labelled(label.resolve(), EntryKind::Action(Rc::new(on_click)))
    }

    /// An entry showing user content (a server or channel name).
    pub fn user(label: UserText, on_click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self::labelled(label.0, EntryKind::Action(Rc::new(on_click)))
    }

    /// An entry that opens `items` beside the menu.
    pub fn submenu(label: Text, items: Vec<Self>) -> Self {
        Self::labelled(label.resolve(), EntryKind::Submenu(items))
    }

    /// The menu's heading: what it is about, as "CHANNEL #games".
    pub fn header(kind: Text, name: UserText) -> Self {
        let kind = kind.resolve().to_uppercase().into();
        Self::labelled(name.0, EntryKind::Header(kind))
    }

    /// The line at the top that says whose thing the menu is for, with a
    /// `note` after the `name` (when they wrote it).
    pub fn about(name: UserText, note: SharedString) -> Self {
        Self::labelled(name.0, EntryKind::About(note))
    }

    /// A row of buttons, with a line under it.
    pub fn tiles(tiles: Vec<MenuTile>) -> Self {
        Self::labelled(SharedString::default(), EntryKind::Tiles(tiles.into()))
    }

    fn labelled(label: SharedString, kind: EntryKind) -> Self {
        Self {
            label,
            kind,
            icon: None,
            key: None,
            picked: None,
            checked: None,
            detail: None,
            danger: false,
            disabled: false,
            browser: false,
            server: None,
        }
    }

    /// An entry for the server `key`, called `name`: its icon before the
    /// name, with a dot while it has `unread` messages, and at the end its
    /// unread mentions.
    pub fn server(
        key: impl Into<SharedString>,
        name: UserText,
        unread: bool,
        mentions: u32,
        on_click: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        let key = key.into();
        let server = Some(ServerRow {
            key,
            unread,
            mentions,
            away: None,
        });
        Self {
            server,
            ..Self::user(name, on_click)
        }
    }

    /// The entry's server is away: its icon says so and its name is faint.
    #[must_use]
    pub fn away(mut self, sign: Option<AwaySign>) -> Self {
        if let Some(server) = &mut self.server {
            server.away = sign;
        }
        self
    }

    /// An entry showing user content that opens `items` beside the menu.
    pub fn user_submenu(label: UserText, items: Vec<Self>) -> Self {
        Self::labelled(label.0, EntryKind::Submenu(items))
    }

    /// A line between groups of entries.
    pub fn separator() -> Self {
        Self::labelled(SharedString::default(), EntryKind::Separator)
    }

    /// Runs `first` before the entry's own action, and before those of the
    /// entries it opens.
    #[must_use]
    pub fn after(mut self, first: &MenuHandler) -> Self {
        self.kind = match self.kind {
            EntryKind::Action(run) => {
                let first = Rc::clone(first);
                EntryKind::Action(Rc::new(move |window, cx| {
                    first(window, cx);
                    run(window, cx);
                }))
            }
            EntryKind::Submenu(items) => {
                EntryKind::Submenu(items.into_iter().map(|i| i.after(first)).collect())
            }
            kind => kind,
        };
        self
    }

    /// Draws the entry in the danger colour (remove, delete).
    #[must_use]
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Shows whether the entry's choice, which stands on its own, is on.
    #[must_use]
    pub fn checked(mut self, on: bool) -> Self {
        self.checked = Some(on);
        self
    }

    /// Whether the entry's choice is on; `None` for one that is no choice.
    pub fn is_checked(&self) -> Option<bool> {
        self.checked
    }

    /// Draws `icon` before the label.
    #[must_use]
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Runs the entry when `key` is pressed in the open menu, and shows it.
    #[must_use]
    pub fn key(mut self, key: MenuKey) -> Self {
        self.key = Some(key);
        self
    }

    /// Makes it one of a group of which one is picked (a radio button).
    #[must_use]
    pub fn picked(mut self, picked: bool) -> Self {
        self.picked = Some(picked);
        self
    }

    /// A smaller line under the label.
    #[must_use]
    pub fn detail(mut self, detail: Option<SharedString>) -> Self {
        self.detail = detail;
        self
    }

    /// Marks the entry as one that opens the browser.
    #[must_use]
    pub fn opens_browser(mut self) -> Self {
        self.browser = true;
        self
    }

    /// Greys the entry out: it has nothing to do now.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Whether `k` is the key that runs the entry.
    pub fn has_key(&self, k: &gpui::Keystroke) -> bool {
        self.key.is_some_and(|key| key.matches(k))
    }

    /// The entry's label ("" for a separator).
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The line under the label.
    pub fn detail_text(&self) -> Option<&str> {
        self.detail.as_deref()
    }

    /// Whether the entry is a separator line.
    pub fn is_separator(&self) -> bool {
        matches!(self.kind, EntryKind::Separator)
    }

    /// Whether a click on it does something.
    pub fn is_enabled(&self) -> bool {
        !self.disabled && matches!(self.kind, EntryKind::Action(_) | EntryKind::Submenu(_))
    }

    /// Whether it is the picked one of its group.
    pub fn is_picked(&self) -> bool {
        self.picked == Some(true)
    }

    /// The entries it opens beside the menu.
    pub fn items(&self) -> &[Self] {
        match &self.kind {
            EntryKind::Submenu(items) => items,
            _ => &[],
        }
    }

    /// Runs the entry as a click on it does: for callers that drive a menu
    /// without a pointer (tests, keyboard shortcuts).
    pub fn activate(&self, window: &mut Window, cx: &mut App) {
        if let (EntryKind::Action(f), false) = (&self.kind, self.disabled) {
            f(window, cx);
        }
    }

    /// The icon the kit draws before the label.
    fn kit_icon(&self, cx: &App) -> Option<KitIcon> {
        let c = Theme::of(cx).colors;
        match self.picked {
            Some(true) => Some(icon(IconName::CircleDot).text_color(c.accent_text)),
            Some(false) => Some(icon(IconName::Circle)),
            None => self.icon.map(|name| {
                let glyph = icon(name);
                if self.is_red() {
                    glyph.text_color(c.text_danger)
                } else {
                    glyph
                }
            }),
        }
    }

    /// Whether the entry is written in the danger colour; one that cannot be
    /// used is grey like the others.
    fn is_red(&self) -> bool {
        self.danger && !self.disabled
    }
}

/// A key that runs a menu entry while its menu is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKey {
    /// A letter, upper case.
    Letter(char),
    /// Delete.
    Delete,
}

impl MenuKey {
    /// What the entry shows at its end.
    fn label(self) -> SharedString {
        match self {
            Self::Letter(c) => c.to_string().into(),
            Self::Delete => Text::new(Key::MenuKeyDelete).resolve(),
        }
    }

    /// Whether `k` is this key, pressed alone.
    fn matches(self, k: &gpui::Keystroke) -> bool {
        if k.modifiers.modified() {
            return false;
        }
        match self {
            Self::Letter(c) => k.key.chars().eq(c.to_lowercase()),
            Self::Delete => k.key == "delete",
        }
    }
}

/// An entry with its key at the end; the kit draws only keys that are
/// bound everywhere, and these work in the open menu alone.
fn keyed_entry(item: &MenuItem, key: MenuKey) -> PopupMenuItem {
    let (label, red) = (item.label.clone(), item.is_red());
    PopupMenuItem::element(move |_, cx| {
        let t = Theme::of(cx);
        let c = t.colors;
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_between()
            .gap(t.space.s4)
            .child(entry_label(&label, red, cx))
            .child(
                div()
                    .debug_selector(move || format!("menu-key-{}", key.label()))
                    .px(px(5.))
                    .rounded(t.radius.sm)
                    .border_1()
                    .border_color(c.border_strong)
                    .text_size(t.text.xs)
                    .text_color(c.text_muted)
                    .child(key.label()),
            )
    })
    .accessibility_label(item.label.clone())
}

/// The label of an entry. The kit writes a red entry in the colour it fills a
/// red button with, which is too dark for words, so red ones are drawn here.
fn entry_label(label: &SharedString, red: bool, cx: &App) -> gpui::Div {
    div()
        .when(red, |d| d.text_color(Theme::of(cx).colors.text_danger))
        .child(label.clone())
}

/// A red entry without a key.
fn red_entry(label: SharedString) -> PopupMenuItem {
    let name = label.clone();
    PopupMenuItem::element(move |_, cx| entry_label(&label, true, cx)).accessibility_label(name)
}

/// An entry with the mark of one that leaves the app at its end.
fn browser_entry(label: SharedString) -> PopupMenuItem {
    let name = label.clone();
    PopupMenuItem::element(move |_, cx| {
        let t = Theme::of(cx);
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_between()
            .gap(t.space.s4)
            .child(label.clone())
            .child(
                icon(IconName::ExternalLink)
                    .size(px(14.))
                    .text_color(t.colors.text_muted),
            )
    })
    .accessibility_label(name)
}

/// The entry of a server.
fn server_entry(name: SharedString, server: ServerRow) -> PopupMenuItem {
    let spoken = name.clone();
    PopupMenuItem::element(move |_, cx| {
        let t = Theme::of(cx);
        let face = ServerFace {
            key: server.key.clone(),
            name: name.clone(),
            size: 20.,
            unread: server.unread && server.mentions == 0,
            away: server.away,
        };
        div()
            .flex_1()
            .flex()
            .items_center()
            .gap(t.space.s2)
            .child(face.draw(&Ground::new(t.colors.bg_secondary), cx))
            .child(
                div()
                    .flex_1()
                    .max_w(px(260.))
                    .truncate()
                    .when(server.away.is_some(), |d| d.text_color(t.colors.text_muted))
                    .child(name.clone()),
            )
            .when(server.mentions > 0, |d| {
                d.child(mention_pill(server.mentions, cx))
            })
    })
    .accessibility_label(spoken)
}

/// The red count of unread mentions.
pub fn mention_pill(count: u32, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .flex_none()
        .min_w(px(16.))
        .h(px(16.))
        .px(px(4.))
        .rounded_full()
        .bg(t.colors.danger_fill)
        .flex()
        .items_center()
        .justify_center()
        .text_size(t.text.xxs)
        .font_weight(FontWeight::BOLD)
        .text_color(t.colors.on_fill)
        .child(if count > 99 {
            Text::new(Key::CountOver99).resolve()
        } else {
            SharedString::from(count.to_string())
        })
}

/// The room the kit keeps for icons, which a heading does not use.
const ICON_ROOM: f32 = 16.;

fn header_row(kind: SharedString, name: SharedString, icons: bool, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .flex()
        .items_center()
        .gap(t.space.s2)
        .max_w(px(260.))
        .when(icons, |d| d.ml(px(-ICON_ROOM)))
        .child(
            div()
                .flex_none()
                .text_size(t.text.xs)
                .font_weight(FontWeight::BOLD)
                .text_color(t.colors.text_muted)
                .child(kind),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.header_primary)
                .child(name),
        )
}

fn detailed_row(label: &SharedString, detail: SharedString, red: bool, cx: &App) -> gpui::Div {
    let t = Theme::of(cx);
    div()
        .flex()
        .flex_col()
        .child(entry_label(label, red, cx))
        .child(
            div()
                .text_size(t.text.xs)
                .text_color(t.colors.text_muted)
                .child(detail),
        )
}

/// The room a menu keeps to the top and the bottom of the window.
const MENU_EDGE: Pixels = px(8.);

fn fill_menu(
    mut menu: PopupMenu,
    items: &[MenuItem],
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    // A menu higher than the window scrolls; one that fits stays as it is.
    menu = menu
        .max_h(window.viewport_size().height - MENU_EDGE * 2.)
        .scrollable(true);
    let icons = items.iter().any(|i| i.icon.is_some() || i.picked.is_some());
    for item in items {
        let icon = item.kit_icon(cx);
        let label = item.label.clone();
        menu = match &item.kind {
            EntryKind::Separator => menu.separator(),
            EntryKind::Header(kind) => {
                let kind = kind.clone();
                let row = PopupMenuItem::element(move |_, cx| {
                    header_row(kind.clone(), label.clone(), icons, cx)
                });
                menu.item(row.disabled(true)).separator()
            }
            EntryKind::About(note) => menu.item(menu_head::about(label, note.clone(), icons)),
            EntryKind::Tiles(tiles) => {
                let row = menu_head::row(tiles, icons, window, cx);
                menu.item(row).separator()
            }
            EntryKind::Submenu(items) => {
                let items = items.clone();
                menu.submenu_with_icon(icon, label, window, cx, move |menu, window, cx| {
                    fill_menu(menu, &items, window, cx)
                })
            }
            EntryKind::Action(f) => {
                let red = item.is_red();
                let mut entry = match (item.key, item.detail.clone()) {
                    _ if let Some(server) = item.server.clone() => server_entry(label, server),
                    (Some(key), _) => keyed_entry(item, key),
                    (None, None) if item.browser => browser_entry(label),
                    (None, None) if red => red_entry(label),
                    (None, None) => PopupMenuItem::new(label),
                    (None, Some(detail)) => PopupMenuItem::element(move |_, cx| {
                        detailed_row(&label, detail.clone(), red, cx)
                    }),
                };
                if let Some(icon) = icon {
                    entry = entry.icon(icon);
                }
                if let Some(on) = item.checked {
                    entry = entry.checked(on);
                }
                let f = Rc::clone(f);
                menu.item(
                    entry
                        .disabled(item.disabled)
                        .on_click(move |_, w, cx| f(w, cx)),
                )
            }
        };
    }
    menu_keys(items, window, cx);
    remember_menu(cx);
    menu
}

/// The menus built and not yet dropped.
#[derive(Default)]
struct Menus(Vec<gpui::WeakEntity<PopupMenu>>);

impl gpui::Global for Menus {}

fn remember_menu(cx: &mut gpui::Context<PopupMenu>) {
    let menu = cx.entity().downgrade();
    let menus = &mut cx.default_global::<Menus>().0;
    menus.retain(|m| m.upgrade().is_some());
    menus.push(menu);
}

/// Whether a menu has the focus. A press then belongs to it, also where it
/// reaches past the surface it was opened on.
pub fn menu_focused(window: &Window, cx: &App) -> bool {
    use gpui::Focusable as _;
    cx.try_global::<Menus>().is_some_and(|menus| {
        (menus.0.iter())
            .filter_map(gpui::WeakEntity::upgrade)
            .any(|m| m.focus_handle(cx).contains_focused(window, cx))
    })
}

/// Closes every menu but the one that has the focus.
pub fn close_menus(window: &Window, cx: &mut App) {
    use gpui::Focusable as _;
    let menus = cx.try_global::<Menus>().map(|m| m.0.clone());
    let open = menus.unwrap_or_default().into_iter();
    for menu in open.filter_map(|m| m.upgrade()) {
        if !menu.focus_handle(cx).contains_focused(window, cx) {
            menu.update(cx, |_, cx| cx.emit(gpui::DismissEvent));
        }
    }
}

/// Runs the entry whose key is pressed while the menu has the focus, then
/// closes the menu as a click on the entry does.
fn menu_keys(items: &[MenuItem], window: &Window, cx: &mut gpui::Context<PopupMenu>) {
    use gpui::Focusable as _;
    let keyed: Vec<(MenuKey, MenuHandler)> = items
        .iter()
        .filter_map(|i| match &i.kind {
            EntryKind::Action(f) if !i.disabled => Some((i.key?, Rc::clone(f))),
            _ => None,
        })
        .collect();
    if keyed.is_empty() {
        return;
    }
    let (menu, opened_in) = (cx.entity().downgrade(), window.window_handle());
    let before = window.focused(cx);
    let keys = cx.intercept_keystrokes(move |ev, window, cx| {
        let Some(menu) = menu
            .upgrade()
            .filter(|_| window.window_handle() == opened_in)
        else {
            return;
        };
        let focus = menu.focus_handle(cx);
        if !focus.contains_focused(window, cx) {
            return;
        }
        let Some((_, run)) = keyed.iter().find(|(key, _)| key.matches(&ev.keystroke)) else {
            return;
        };
        cx.stop_propagation();
        run(window, cx);
        // An entry that moved the focus (a dialog, the composer) keeps it;
        // else closing gives it back, as Escape does.
        if let Some(before) = before
            .as_ref()
            .filter(|_| focus.contains_focused(window, cx))
        {
            window.focus(before, cx);
        }
        menu.update(cx, |_, cx| cx.emit(gpui::DismissEvent));
    });
    cx.on_release(move |_, _| drop(keys)).detach();
}

impl Button {
    /// Opens a menu of `items` under the button on click.
    pub fn with_menu(self, items: Vec<MenuItem>) -> impl IntoElement {
        self.inside(move |button| {
            button.dropdown_menu(move |menu, window, cx| fill_menu(menu, &items, window, cx))
        })
    }

    /// Opens the menu `items` builds when clicked (built at each opening,
    /// so it shows the state of that moment).
    pub fn with_menu_from(
        self,
        items: impl Fn(&App) -> Vec<MenuItem> + 'static,
    ) -> impl IntoElement {
        self.with_menu_from_tracked(items, None, |_| {})
    }

    /// [`Self::with_menu_from`]; `on_open` hears `true` when the menu opens
    /// and `false` when it closes, and `mark` has it for that long.
    pub(crate) fn with_menu_from_tracked(
        self,
        items: impl Fn(&App) -> Vec<MenuItem> + 'static,
        mark: Option<Entity<MenuMark>>,
        on_open: impl Fn(bool) + 'static,
    ) -> impl IntoElement {
        self.inside(move |button| {
            button
                .dropdown_menu(move |menu, window, cx| {
                    if let Some(mark) = &mark {
                        menu_mark::note(mark, cx);
                    }
                    fill_menu(menu, &items(cx), window, cx)
                })
                .on_open_change(move |open, _, _| on_open(*open))
        })
    }
}

/// Where a button's menu goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuSide {
    /// Under the button, from its left edge.
    Below,
    /// Under it, to its right edge.
    BelowEnd,
    /// Above it (a button at the bottom of the window).
    Above,
}

impl Button {
    /// As [`Self::with_menu_from`], on `side`, telling `on_open` when the
    /// menu opens and closes.
    pub fn with_menu_at(
        self,
        side: MenuSide,
        items: impl Fn(&App) -> Vec<MenuItem> + 'static,
        on_open: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let anchor = match side {
            MenuSide::Below => gpui::Anchor::TopLeft,
            MenuSide::BelowEnd => gpui::Anchor::TopRight,
            MenuSide::Above => gpui::Anchor::BottomLeft,
        };
        self.inside(move |button| {
            button
                .dropdown_menu_with_anchor(anchor, move |menu, w, cx| {
                    fill_menu(menu, &items(cx), w, cx)
                })
                .on_open_change(move |open, w, cx| on_open(*open, w, cx))
        })
    }
}

/// Opens the [`context_menu`] of what has the focus.
pub fn open_menu(window: &mut Window, cx: &mut App) {
    use gpui_kit::component::menu::ShowContextMenu;
    window.dispatch_action(Box::new(ShowContextMenu), cx);
}

/// Opens the menu `items` builds on a right click (or Shift+F10) on `el`.
pub fn context_menu(
    el: gpui::Stateful<gpui::Div>,
    items: impl Fn(&App) -> Vec<MenuItem> + 'static,
) -> impl IntoElement {
    context_menu_in(el, move |_, cx| items(cx))
}

/// A [`context_menu`] whose items follow something of the window, such as
/// the selected text.
pub fn context_menu_in(
    el: gpui::Stateful<gpui::Div>,
    items: impl Fn(&mut Window, &mut App) -> Vec<MenuItem> + 'static,
) -> impl IntoElement {
    use gpui_kit::component::menu::ContextMenuExt as _;
    el.context_menu(move |menu, window, cx| {
        let items = items(window, cx);
        fill_menu(menu, &items, window, cx)
    })
}

/// A [`context_menu_in`] that `mark` has while it is open.
pub fn context_menu_marked(
    el: gpui::Stateful<gpui::Div>,
    mark: Entity<MenuMark>,
    items: impl Fn(&mut Window, &mut App) -> Vec<MenuItem> + 'static,
) -> impl IntoElement {
    use gpui_kit::component::menu::ContextMenuExt as _;
    el.context_menu(move |menu, window, cx| {
        let items = items(window, cx);
        // An empty one never shows.
        if !items.is_empty() {
            menu_mark::note(&mark, cx);
        }
        fill_menu(menu, &items, window, cx)
    })
}

/// A tick box with a label.
pub struct CheckBox {
    inner: KitCheckbox,
}

impl CheckBox {
    /// A tick box labelled `label`.
    pub fn new(id: impl Into<ElementId>, label: Text) -> Self {
        Self {
            inner: KitCheckbox::new(id).label(label.resolve()),
        }
    }

    /// Whether it is ticked.
    #[must_use]
    pub fn checked(mut self, checked: bool) -> Self {
        self.inner = self.inner.checked(checked);
        self
    }

    /// Called with the new state on a click or Space.
    #[must_use]
    pub fn on_change(mut self, f: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.inner = self
            .inner
            .on_change(move |checked, w, cx| f(*checked, w, cx));
        self
    }
}

impl IntoElement for CheckBox {
    type Element = <KitCheckbox as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        self.inner.into_element()
    }
}

/// An on/off switch without a label of its own (the row beside it says
/// what it does).
pub struct Toggle {
    inner: KitSwitch,
}

impl Toggle {
    /// A switch.
    pub fn new(id: impl Into<ElementId>, on: bool) -> Self {
        Self {
            inner: KitSwitch::new(id).checked(on),
        }
    }

    /// Called with the new state on a click or Space.
    #[must_use]
    pub fn on_change(mut self, f: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.inner = self.inner.on_change(move |on, w, cx| f(*on, w, cx));
        self
    }
}

impl IntoElement for Toggle {
    type Element = <KitSwitch as IntoElement>::Element;

    fn into_element(self) -> Self::Element {
        self.inner.into_element()
    }
}

/// The start of `s` up to UTF-16 offset `end` (clamped, on a char edge).
fn utf16_prefix(s: &str, end: usize) -> &str {
    let mut units = 0;
    for (at, c) in s.char_indices() {
        if units >= end {
            return s.split_at(at).0;
        }
        units += c.len_utf16();
    }
    s
}

/// A tooltip builder for `.tooltip(...)` on an element: shows `text`.
pub fn tooltip(text: SharedString) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    use gpui_kit::component::tooltip::Tooltip;
    move |window, cx| {
        let text = text.clone();
        let shown = move |_: &mut Window, _: &mut App| {
            let shown = div().debug_selector(|| "tooltip".into());
            shown.child(text.clone())
        };
        Tooltip::element(shown).build(window, cx)
    }
}

/// A turning wheel for work in progress.
pub fn spinner() -> impl IntoElement {
    gpui_kit::component::spinner::Spinner::new()
}

/// A [`spinner`] of `size`.
pub fn spinner_of(size: gpui::Pixels) -> impl IntoElement {
    gpui_kit::component::spinner::Spinner::new().with_size(size)
}

/// An icon element.
pub fn icon(name: IconName) -> KitIcon {
    KitIcon::new(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kit's plain button reads fields of its own (G-572).
    #[gpui::test]
    fn a_neutral_button_has_the_theme_colours(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            init(cx);
            let c = Theme::of(cx).colors;
            let k = gpui_kit::component::Theme::global(cx);
            assert_eq!(k.tokens.button, c.bg_input.into());
            assert_eq!(k.tokens.button_hover, c.bg_active.into());
            assert_eq!(k.button_foreground, c.text_normal);
        });
    }

    /// Our copy of the kit takes the darkness of a field's system menu from
    /// the background. The mode stays light: a dark one would change how the
    /// kit fills fields and hovers (G-897).
    #[gpui::test]
    fn the_menu_of_a_field_is_as_dark_as_the_theme(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            init(cx);
            for name in ["dark", "neon-glow", "midnight", "gunmetal", "light"] {
                let t = ThemeTokens::by_name(name).unwrap();
                Theme::install(t, cx);
                let k = gpui_kit::component::Theme::global(cx);
                assert_eq!(k.background.l < 0.5, name != "light", "{name}");
                assert!(!k.mode.is_dark(), "{name}");
            }
        });
    }

    /// A red entry is written in the colour for words, not in the one that
    /// fills a button; one that cannot be used is grey like the others.
    #[gpui::test]
    fn a_red_entry_has_the_colour_for_words(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            init(cx);
            let entry = || MenuItem::new(Text::new(Key::MenuKeyDelete), |_, _| {}).danger();
            assert!(entry().is_red());
            assert!(!entry().disabled(true).is_red());
            let ink = |red| {
                let mut label = entry_label(&"Delete".into(), red, cx);
                label.style().text.color
            };
            assert_eq!(ink(true), Some(Theme::of(cx).colors.text_danger));
            assert_eq!(ink(false), None);
        });
    }

    /// A password shown with the eye is hidden again once the field empties.
    #[gpui::test]
    fn an_emptied_password_field_hides_what_comes_next(cx: &mut gpui::TestAppContext) {
        struct Empty;
        impl Render for Empty {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }
        cx.update(init);
        let window = cx.add_window(|_, _| Empty);
        window
            .update(cx, |_, window, cx| {
                let field = TextField::new(Text::new(Key::PasswordLabel), true, window, cx);
                field.set_value("secret", window, cx);
                (field.state).update(cx, |s, cx| s.set_masked(false, window, cx));
                assert!(!field.is_masked(cx));
                field.clear_password(window, cx);
                assert!(field.is_masked(cx) && field.value(cx).is_empty());
            })
            .unwrap();
    }
}
