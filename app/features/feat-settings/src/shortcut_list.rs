//! The list of keyboard shortcuts that Ctrl+/ opens over the server's screen
//! (UI-142), and Ctrl+, that opens the settings. The rows are the ones of
//! the Keybinds page ([`crate::keybinds::GROUPS`]), with the keys as they
//! are set now. After J3vb/OwnCord (AGPL-3.0)
//! `Client/src/features/navigation/ShortcutsOverlay.ts`.

use std::rc::Rc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, px,
};
use owncord_ui::dialog::{card, present};
use owncord_ui::kit::IconName;
use owncord_ui::scroll_bar::{Bar, WithBar as _};
use owncord_ui::{Button, Key, OverlayHost, Text, Theme};
use owncord_viewmodel::ViewModels;

use crate::SettingsActions;
use crate::actions::{OpenSettings, SHORTCUTS_CONTEXT, ShowShortcuts};
use crate::keybinds::{GROUPS, Keys as Source, chips, joined};
use crate::pages::key_chip;
use crate::voice_keys::{self, Slot, named};

/// How far an arrow key scrolls.
const LINE: f32 = 40.;

/// Draws the list over every screen, and nothing while it is closed.
pub struct Shortcuts {
    host: Entity<OverlayHost>,
    actions: Rc<dyn SettingsActions>,
    /// The window it was drawn in last.
    window: Option<AnyWindowHandle>,
}

impl Shortcuts {
    /// Starts both shortcuts, for the app to draw.
    pub fn start(
        models: &Entity<ViewModels>,
        actions: Rc<dyn SettingsActions>,
        cx: &mut App,
    ) -> Entity<Self> {
        let navigator = models.read(cx).navigator.clone();
        cx.on_action(move |_: &OpenSettings, cx| {
            navigator.update(cx, |n, cx| {
                if n.reopen_settings() {
                    cx.notify();
                }
            });
        });
        let this = cx.new(|cx| Self {
            host: cx.new(OverlayHost::new),
            actions,
            window: None,
        });
        let list = this.downgrade();
        cx.on_action(move |_: &ShowShortcuts, cx| {
            let list = list.clone();
            // The window is busy with the key press.
            cx.defer(move |cx| {
                let found = list.read_with(cx, |l, _| {
                    Some((l.host.clone(), Rc::clone(&l.actions), l.window?))
                });
                if let Ok(Some((host, actions, window))) = found {
                    window
                        .update(cx, |_, window, cx| {
                            open(&host, actions.as_ref(), window, cx);
                        })
                        .ok();
                }
            });
        });
        // A closed window takes the list along; it comes back without it.
        let host = this.read(cx).host.downgrade();
        cx.on_window_closed(move |cx, _| {
            host.update(cx, OverlayHost::clear).ok();
        })
        .detach();
        this
    }
}

impl Render for Shortcuts {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.window = Some(window.window_handle());
        self.host.clone()
    }
}

fn open(
    host: &Entity<OverlayHost>,
    actions: &dyn SettingsActions,
    window: &mut Window,
    cx: &mut App,
) {
    if host.read(cx).depth() > 0 {
        return;
    }
    let list = cx.new(|cx| ShortcutList {
        host: host.downgrade(),
        groups: groups(actions, cx),
        focus: cx.focus_handle(),
        scroll: ScrollHandle::new(),
        key_up: false,
    });
    present(host, &list, window, cx);
    let focus = list.read(cx).focus.clone();
    window.focus(&focus, cx);
}

struct Row {
    label: SharedString,
    note: Option<SharedString>,
    keys: Vec<SharedString>,
}

/// The rows that have a key now, group by group.
fn groups(actions: &dyn SettingsActions, cx: &mut App) -> Vec<(SharedString, Vec<Row>)> {
    let (keys, status) = voice_keys::current(actions, cx);
    let shown = |source: Source, cx: &App| -> Vec<SharedString> {
        let slot = match source {
            Source::Chosen(action) => Slot::Action(action),
            Source::Mute => Slot::Mute,
            Source::Deafen => Slot::Deafen,
            _ => {
                let chips = joined(chips(source, cx));
                return chips.into_iter().map(Into::into).collect();
            }
        };
        named(slot, &keys, &status).into_iter().collect()
    };
    GROUPS
        .iter()
        .filter_map(|group| {
            let rows = group.rows.iter().map(|r| Row {
                label: Text::new(r.label).resolve(),
                note: r.note.map(|n| Text::new(n).resolve()),
                keys: shown(r.keys, cx),
            });
            let rows: Vec<Row> = rows.filter(|r| !r.keys.is_empty()).collect();
            (!rows.is_empty()).then(|| (Text::new(group.title).resolve(), rows))
        })
        .collect()
}

struct ShortcutList {
    host: WeakEntity<OverlayHost>,
    groups: Vec<(SharedString, Vec<Row>)>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The keys that opened it are up again: a held Ctrl+/ does not close it.
    key_up: bool,
}

impl ShortcutList {
    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        self.host
            .update(cx, |host, cx| host.close(me, window, cx))
            .ok();
    }

    /// The arrow and page keys scroll; it has nothing else to move through.
    fn scroll_key(&self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let page = self.scroll.bounds().size.height - px(LINE);
        let end = self.scroll.max_offset().y;
        let mut offset = self.scroll.offset();
        let y = match ev.keystroke.key.as_str() {
            "up" => offset.y + px(LINE),
            "down" => offset.y - px(LINE),
            "pageup" => offset.y + page,
            "pagedown" => offset.y - page,
            "home" => px(0.),
            "end" => -end,
            _ => return,
        };
        offset.y = y.clamp(-end, px(0.));
        self.scroll.set_offset(offset);
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for ShortcutList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let c = t.colors;
        let row =
            |r: &Row| -> AnyElement {
                let name = r.label.clone();
                div()
                    .debug_selector(move || format!("shortcut-{name}"))
                    .min_h(px(32.))
                    .py(px(4.))
                    .flex()
                    .items_center()
                    .gap(t.space.s4)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(t.text.sm)
                            .text_color(c.text_normal)
                            .child(r.label.clone())
                            .children(r.note.clone().map(|n| {
                                div().text_size(t.text.xs).text_color(c.text_muted).child(n)
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .gap(px(4.))
                            .children(r.keys.iter().map(|k| key_chip(k.clone(), cx))),
                    )
                    .into_any_element()
            };
        let body = self.groups.iter().flat_map(|(title, rows)| {
            let heading = div()
                .mt(t.space.s4)
                .mb(t.space.s1)
                .text_size(t.text.xs)
                .font_weight(FontWeight::BOLD)
                .text_color(c.text_muted)
                .child(title.clone())
                .into_any_element();
            std::iter::once(heading).chain(rows.iter().map(row))
        });
        let body: Vec<AnyElement> = body.collect();
        let me = cx.entity().downgrade();
        card(&t)
            .debug_selector(|| "shortcut-list".into())
            .key_context(SHORTCUTS_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ShowShortcuts, window, cx| {
                if this.key_up {
                    this.close(window, cx);
                }
            }))
            .on_key_down(cx.listener(|this, ev, _, cx| this.scroll_key(ev, cx)))
            .on_key_up(cx.listener(|this, _, _, _| this.key_up = true))
            .max_h(owncord_ui::room(window).height * 0.8)
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_size(t.text.xl)
                            .font_weight(FontWeight::BOLD)
                            .text_color(c.header_primary)
                            .child(Text::new(Key::KeybindsShowShortcuts).resolve()),
                    )
                    .child(
                        div().debug_selector(|| "shortcut-list-close".into()).child(
                            Button::icon("shortcut-list-close", IconName::X, Text::new(Key::Close))
                                .on_click(move |window, cx| {
                                    me.update(cx, |list, cx| list.close(window, cx)).ok();
                                }),
                        ),
                    ),
            )
            .child(
                div()
                    .id("shortcut-list-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(body)
                    .with_bar_of(&self.scroll, Bar::List),
            )
    }
}
