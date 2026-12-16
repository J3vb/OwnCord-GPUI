//! Throwaway IME probe (spike week 1). Question: do Chinese and Japanese IMEs
//! compose and commit in a gpui-kit text input on Windows, Linux X11 (IBus,
//! Fcitx5) and Linux Wayland?
//!
//! One window: a single-line input, a multi-line input, a live preedit line per
//! input, and a log of every sent string (also printed to stdout).

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::*;
use unicode_segmentation::UnicodeSegmentation;

/// Pinned in `Cargo.toml`; shown in the window so pasted logs name the build.
const GPUI_VERSION: &str = "0.3.0";
const GPUI_KIT_VERSION: &str = "1.0.0";

/// Which of the two inputs an event belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Single,
    Multi,
}

impl Which {
    fn label(self) -> &'static str {
        match self {
            Which::Single => "single",
            Which::Multi => "multi",
        }
    }
}

/// What the input reports about an in-progress composition.
#[derive(Clone, Default, PartialEq, Eq)]
struct Preedit {
    /// Marked text, or `None` when no composition is active.
    text: Option<String>,
    /// Marked range in UTF-16 units, as the platform IME sees it.
    range_utf16: Option<(usize, usize)>,
    /// Selection (caret) in UTF-16 units.
    selection_utf16: Option<(usize, usize)>,
}

impl Preedit {
    fn describe(&self) -> String {
        match (&self.text, self.range_utf16) {
            (Some(text), Some((s, e))) => format!(
                "composing {text:?} marked utf16 {s}..{e}, selection {}",
                fmt_range(self.selection_utf16)
            ),
            _ => format!(
                "not composing, selection {}",
                fmt_range(self.selection_utf16)
            ),
        }
    }
}

fn fmt_range(range: Option<(usize, usize)>) -> String {
    match range {
        Some((s, e)) => format!("{s}..{e}"),
        None => "n/a".to_string(),
    }
}

struct Probe {
    single: Entity<InputState>,
    multi: Entity<TextareaState>,
    preedit_single: Preedit,
    preedit_multi: Preedit,
    log: Vec<String>,
    env_lines: Vec<String>,
    count: usize,
    _subscriptions: Vec<Subscription>,
}

impl Probe {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let single = cx.new(|cx| InputState::new(window, cx).placeholder("single-line input"));
        let multi = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(4)
                .placeholder("multi-line input (Ctrl+Enter or Send button sends)")
        });

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe_in(&single, window, |this, _, window, cx| {
            this.refresh(Which::Single, window, cx)
        }));
        subscriptions.push(cx.observe_in(&multi, window, |this, _, window, cx| {
            this.refresh(Which::Multi, window, cx)
        }));
        subscriptions.push(cx.subscribe_in(
            &single,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.send(Which::Single, window, cx);
                }
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &multi,
            window,
            |this, _, event: &InputEvent, window, cx| {
                // Plain Enter inserts a newline in the multi-line input; only the
                // secondary (Ctrl/Cmd) variant sends.
                if let InputEvent::PressEnter {
                    secondary: true, ..
                } = event
                {
                    this.send(Which::Multi, window, cx);
                }
            },
        ));

        let env_lines = environment_lines(cx);
        for line in &env_lines {
            println!("[env] {line}");
        }

        single.update(cx, |state, cx| state.focus(window, cx));

        Self {
            single,
            multi,
            preedit_single: Preedit::default(),
            preedit_multi: Preedit::default(),
            log: Vec::new(),
            env_lines,
            count: 0,
            _subscriptions: subscriptions,
        }
    }

    /// Read marked text and selection through the platform input-handler trait
    /// (`EntityInputHandler`), the same calls the IME makes.
    fn read_preedit(which: Which, this: &Self, window: &mut Window, cx: &mut App) -> Preedit {
        macro_rules! read {
            ($entity:expr) => {
                $entity.update(cx, |state, cx| {
                    let range = state.marked_text_range(window, cx);
                    let text = range.clone().and_then(|r| {
                        let mut adjusted = None;
                        state.text_for_range(r, &mut adjusted, window, cx)
                    });
                    let selection = state
                        .selected_text_range(false, window, cx)
                        .map(|s| (s.range.start, s.range.end));
                    Preedit {
                        text,
                        range_utf16: range.map(|r| (r.start, r.end)),
                        selection_utf16: selection,
                    }
                })
            };
        }
        match which {
            Which::Single => read!(this.single),
            Which::Multi => read!(this.multi),
        }
    }

    fn refresh(&mut self, which: Which, window: &mut Window, cx: &mut Context<Self>) {
        let now = Self::read_preedit(which, self, window, cx);
        let slot = match which {
            Which::Single => &mut self.preedit_single,
            Which::Multi => &mut self.preedit_multi,
        };
        if *slot != now {
            let was_composing = slot.text.is_some();
            let is_composing = now.text.is_some();
            let value = match which {
                Which::Single => self.single.read(cx).value(),
                Which::Multi => self.multi.read(cx).value(),
            };
            let tag = if was_composing && !is_composing {
                "composition-end"
            } else if !was_composing && is_composing {
                "composition-start"
            } else {
                "preedit"
            };
            println!(
                "[ime:{}] {tag}: {} | value now {:?}",
                which.label(),
                now.describe(),
                value.as_ref()
            );
            *slot = now;
        }
        cx.notify();
    }

    fn send(&mut self, which: Which, window: &mut Window, cx: &mut Context<Self>) {
        let value = match which {
            Which::Single => self.single.read(cx).value().to_string(),
            Which::Multi => self.multi.read(cx).value().to_string(),
        };
        if value.is_empty() {
            return;
        }
        self.count += 1;
        let line = format_commit(self.count, which, &value);
        println!("{line}");
        self.log.push(line);
        match which {
            Which::Single => self.single.update(cx, |s, cx| s.set_value("", window, cx)),
            Which::Multi => self.multi.update(cx, |s, cx| s.set_value("", window, cx)),
        }
        cx.notify();
    }
}

fn format_commit(n: usize, which: Which, value: &str) -> String {
    let bytes: Vec<String> = value.bytes().map(|b| format!("{b:02X}")).collect();
    let graphemes = value.graphemes(true).count();
    let chars = value.chars().count();
    format!(
        "[commit #{n} {}] {value:?} | utf8 {} bytes: {} | {graphemes} graphemes, {chars} chars",
        which.label(),
        value.len(),
        bytes.join(" ")
    )
}

fn environment_lines(cx: &App) -> Vec<String> {
    let backend = match cx.compositor_name() {
        "" => "unknown".to_string(),
        name => name.to_string(),
    };
    let mut lines = vec![
        format!("OS: {} ({})", std::env::consts::OS, std::env::consts::ARCH),
        format!("windowing backend (gpui compositor_name): {backend}"),
        format!("gpui {GPUI_VERSION}, gpui-kit {GPUI_KIT_VERSION}"),
    ];
    if cfg!(target_os = "linux") {
        let vars = [
            "XDG_SESSION_TYPE",
            "XDG_CURRENT_DESKTOP",
            "WAYLAND_DISPLAY",
            "DISPLAY",
            "GTK_IM_MODULE",
            "QT_IM_MODULE",
            "XMODIFIERS",
            "INPUT_METHOD",
        ];
        let rendered: Vec<String> = vars
            .iter()
            .map(|v| {
                format!(
                    "{v}={}",
                    std::env::var(v).unwrap_or_else(|_| "(unset)".into())
                )
            })
            .collect();
        lines.push(rendered.join("  "));
    }
    lines
}

impl Render for Probe {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let single_line = format!("single  {}", self.preedit_single.describe());
        let multi_line = format!("multi   {}", self.preedit_multi.describe());

        let env = div()
            .flex()
            .flex_col()
            .text_xs()
            .children(self.env_lines.iter().map(|l| div().child(l.clone())));

        let log = div()
            .flex()
            .flex_col()
            .gap_1()
            .text_xs()
            .children(self.log.iter().rev().map(|l| div().child(l.clone())));

        div()
            .id("probe-root")
            .size_full()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .overflow_y_scroll()
            .child(div().text_lg().child("OwnCord IME probe (throwaway)"))
            .child(env)
            .child(div().text_sm().child("Single-line (Enter sends)"))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.single)))
                    .child(Button::new("send-single").primary().label("Send").on_click(
                        cx.listener(|this, _, window, cx| this.send(Which::Single, window, cx)),
                    )),
            )
            .child(div().text_sm().child("Multi-line (Ctrl+Enter or Send)"))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().child(Textarea::new(&self.multi).h(px(110.))))
                    .child(Button::new("send-multi").primary().label("Send").on_click(
                        cx.listener(|this, _, window, cx| this.send(Which::Multi, window, cx)),
                    )),
            )
            .child(div().text_sm().child("Live preedit / marked text"))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .text_xs()
                    .child(single_line)
                    .child(multi_line),
            )
            .child(
                div()
                    .text_sm()
                    .child("Committed text log (newest first, also on stdout)"),
            )
            .child(log)
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                        None,
                        size(px(820.), px(680.)),
                        cx,
                    ))),
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| Probe::new(window, cx)),
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}
