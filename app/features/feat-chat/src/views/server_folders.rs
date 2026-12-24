//! The order of the server tabs and the folders that hold several servers
//! under one tab (`docs/design.md` UI-155): dragging a tab, a folder's tab
//! with its list, and the menus that do the same without dragging. Which
//! rows there are follows J3vb/OwnCord
//! `Client/src/features/server-rail/serverRailMenus.ts` (AGPL-3.0).

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, DragMoveEvent, ElementId,
    Entity, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use owncord_client::layout::MAX_FOLDER_NAME_CHARS;
use owncord_client::types::SessionId;
use owncord_ui::chrome::TopBarControl as _;
use owncord_ui::dialog::{buttons, close_later, frame, present};
use owncord_ui::kit::{IconName, context_menu, icon, mention_pill};
use owncord_ui::theme::folder_color;
use owncord_ui::{
    AwaySign, Button, FieldEvent, Ground, Key, MenuItem, OverlayHost, ServerFace, ServerIcon, Text,
    TextField, Theme, UserText, away_mark, dimmed, name_tooltip, unread_mark,
};
use owncord_viewmodel::{
    FOLDER_COLORS, FolderSlot, ServerEntry, Side, TabEdit, TabItem, TabSlot, ViewModels, arranged,
};

use super::channel_fields::label;
use super::chrome::open_server;
use super::refused::keep_changed;
use super::server_away;
use super::server_menu::tab_items;
use super::shell::ServerShell;
use super::tabs::TabMode;
use crate::ChatActions;

/// The icons of a folder's tab: how many show, and how large.
const FOLDER_ICONS: usize = 2;
const FOLDER_ICON: f32 = 16.;
const FOLDER_ICON_GAP: f32 = 2.;
/// The gap after an icon with a sign on its corner.
const FOLDER_SIGN_GAP: f32 = 6.;
/// The arrow at the end of a folder's tab, with the gap before it.
const FOLDER_ARROW: f32 = 14. + 8.;

/// The gap between the icons of `folder`: wider where the sign on the first
/// needs room. `shown` is the server on screen.
fn icon_gap(folder: &FolderSlot, entries: &[ServerEntry], shown: Option<&Arc<str>>) -> f32 {
    let first = folder.servers.first().and_then(|i| entries.get(*i));
    if first.is_some_and(|e| server_away::sign(e, shown).is_some()) {
        FOLDER_SIGN_GAP
    } else {
        FOLDER_ICON_GAP
    }
}

/// How much wider the tab of `folder` is than its name and count, without the
/// padding a tab has.
pub(super) fn folder_extra(
    folder: &FolderSlot,
    entries: &[ServerEntry],
    shown: Option<&Arc<str>>,
) -> f32 {
    let icons = if folder.servers.len() > 1 {
        2. * FOLDER_ICON + icon_gap(folder, entries, shown)
    } else {
        FOLDER_ICON
    };
    icons + FOLDER_ARROW
}

/// The tabs of the open servers in the order the user gave them.
pub(super) fn tab_slots(models: &ViewModels, cx: &App) -> Vec<TabSlot> {
    let servers = models.servers.read(cx);
    let open: Vec<&str> = servers.entries().iter().map(|e| &*e.key).collect();
    arranged(models.layout.read(cx).tabs(), &open)
}

/// A folder's name as shown.
pub(super) fn folder_name(folder: &FolderSlot) -> SharedString {
    if folder.name.is_empty() {
        Text::new(Key::FolderUnnamed).resolve()
    } else {
        folder.name.to_string().into()
    }
}

/// What a slot is to the edits.
pub(super) fn item_of(slot: &TabSlot, entries: &[ServerEntry]) -> Option<TabItem> {
    match slot {
        TabSlot::Server(at) => Some(TabItem::Server(Arc::clone(&entries.get(*at)?.key))),
        TabSlot::Folder(folder) => Some(TabItem::Folder(folder.id)),
    }
}

impl ServerShell {
    /// Changes the row of server tabs.
    pub(crate) fn edit_tabs(&mut self, edit: &TabEdit, cx: &mut Context<Self>) {
        let saved = self.chat.saved_servers();
        let m = self.models.read(cx);
        let layout = m.layout.clone();
        let entries = m.servers.read(cx).entries().to_vec();
        let mut known: Vec<&str> = entries.iter().map(|e| &*e.key).collect();
        for server in &saved {
            if !known.contains(&server.key.as_str()) {
                known.push(&server.key);
            }
        }
        layout.update(cx, |l, cx| {
            if l.edit_tabs(&known, edit) {
                cx.notify();
            }
        });
        cx.notify();
    }
}

/// A tab under the pointer.
#[derive(Clone)]
struct DraggedTab {
    item: TabItem,
    key: SharedString,
    name: SharedString,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::of(cx);
        div()
            .debug_selector(|| "server-tab-drag".into())
            .px(t.space.s2)
            .py(px(3.))
            .flex()
            .items_center()
            .gap(t.space.s2)
            .rounded(t.radius.sm)
            .bg(t.colors.bg_active)
            .border_1()
            .border_color(t.colors.border_strong)
            .shadow_md()
            .text_size(t.text.md)
            .text_color(t.colors.text_normal)
            .child(ServerIcon::new(
                self.key.clone(),
                self.name.clone(),
                px(20.),
            ))
            .child(self.name.clone())
    }
}

/// Where a tab dropped at `x` lands beside a tab at `bounds`: a server goes
/// in with it on the middle half, a folder only stands beside.
fn side_at(x: Pixels, bounds: Bounds<Pixels>, server: bool) -> Side {
    let part = (x - bounds.left()) / bounds.size.width.max(px(1.));
    let edge = if server { 0.25 } else { 0.5 };
    if part < edge {
        Side::Before
    } else if part >= 1. - edge {
        Side::After
    } else {
        Side::Into
    }
}

/// Lets the user drag `tab`, and drop another one on it.
pub(super) fn movable(
    tab: Stateful<gpui::Div>,
    item: TabItem,
    key: SharedString,
    name: SharedString,
    shell: &ServerShell,
    cx: &mut Context<ServerShell>,
) -> Stateful<gpui::Div> {
    let c = Theme::of(cx).colors;
    let over = shell.tab_over.as_ref().filter(|(to, _)| *to == item);
    let side = over.map(|(_, side)| *side).filter(|_| cx.has_active_drag());
    let me = cx.entity().downgrade();
    let (here, target) = (item.clone(), item.clone());
    let dragged = DraggedTab { item, key, name };
    tab.on_drag(dragged, |d, _, _, cx| {
        let d = d.clone();
        cx.new(|_| d)
    })
    .on_drag_move::<DraggedTab>(
        cx.listener(move |this, ev: &DragMoveEvent<DraggedTab>, _, cx| {
            let from = ev.drag(cx).item.clone();
            let mine = this.tab_over.as_ref().is_some_and(|(to, _)| *to == here);
            let over = (ev.bounds.contains(&ev.event.position) && from != here).then(|| {
                let server = matches!(from, TabItem::Server(_));
                let side = side_at(ev.event.position.x, ev.bounds, server);
                (here.clone(), side)
            });
            if (over.is_some() || mine) && this.tab_over != over {
                this.tab_over = over;
                cx.notify();
            }
        }),
    )
    .on_drop(move |d: &DraggedTab, _, cx| {
        let (from, to) = (d.item.clone(), target.clone());
        me.update(cx, |this, cx| {
            let over = this.tab_over.take();
            if let Some((_, side)) = over.filter(|(at, _)| *at == to) {
                this.edit_tabs(&TabEdit::Move(from, to, side), cx);
            }
            cx.notify();
        })
        .ok();
    })
    .when_some(side, |d, side| {
        let mark = div().absolute().top_0().bottom_0();
        d.child(match side {
            Side::Before => mark.left_0().w(px(2.)).bg(c.accent),
            Side::After => mark.right_0().w(px(2.)).bg(c.accent),
            Side::Into => (mark.left_0().right_0().border_2())
                .border_color(c.accent)
                .rounded(px(4.)),
        })
    })
}

/// How a folder's tab is drawn now.
pub(super) struct FolderLook {
    pub mode: TabMode,
    pub width: f32,
    pub active: Option<usize>,
    /// Its name does not show whole.
    pub cut: bool,
}

/// What the tab of the folder `id` is called among those of the keyboard.
pub(super) fn folder_row(id: u32) -> ElementId {
    ("server-folder-button", u64::from(id)).into()
}

/// The tab of a folder: a click lists its servers, a right click its menu.
pub(super) fn folder_tab(
    shell: &ServerShell,
    folder: &FolderSlot,
    look: &FolderLook,
    cx: &mut Context<ServerShell>,
) -> AnyElement {
    let t = *Theme::of(cx);
    let c = t.colors;
    let entries = shell.models.read(cx).servers.read(cx).entries().to_vec();
    let inside: Vec<&ServerEntry> = (folder.servers.iter())
        .filter_map(|i| entries.get(*i))
        .collect();
    let active = look.active.is_some_and(|a| folder.servers.contains(&a));
    let mentions: u32 = inside.iter().map(|e| e.mentions).sum();
    let unread = mentions == 0 && inside.iter().any(|e| e.unread);
    let name = folder_name(folder);
    let full = look.mode == TabMode::Full;
    let size = if full || inside.len() < 2 {
        FOLDER_ICON
    } else {
        // Two of them in the room of one icon.
        9.
    };
    let id = folder.id;
    let shown = look.active.and_then(|a| entries.get(a)).map(|e| &e.key);
    let group = SharedString::from(format!("server-folder-{id}"));
    let ground = Ground::new(if active { c.bg_primary } else { c.bg_tertiary });
    let ground = ground.hover(group.clone(), c.bg_hover);
    let small = size < FOLDER_ICON;
    let shows = (inside.iter().take(FOLDER_ICONS)).map(|e| (*e, server_away::sign(e, shown)));
    // Icons this small have one sign together; the key needs the user.
    let both = (shows.clone().filter_map(|(_, sign)| sign).filter(|_| small))
        .max_by_key(|s| *s == AwaySign::NeedsUser);
    let icons = shows.map(|(e, away)| {
        let (key, name) = (e.key.to_string(), e.name.to_string());
        if small {
            return dimmed(ServerIcon::new(key, name, px(size)), away.is_some());
        }
        let face = ServerFace {
            key: key.into(),
            name: name.into(),
            size,
            unread: false,
            away,
        };
        face.draw(&ground, cx)
    });
    let faces = div()
        .flex_none()
        .relative()
        .flex()
        .gap(px(icon_gap(folder, &entries, shown)))
        .children(icons)
        .when(unread, |d| d.child(unread_mark(&ground, cx)))
        .children(both.map(|sign| {
            away_mark(sign, FOLDER_ICON, &ground, cx)
                .debug_selector(move || format!("server-folder-{id}-away"))
        }));
    let content = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(t.text.md)
        .text_color(if active {
            c.header_primary
        } else {
            c.text_muted
        })
        .child(faces)
        .when(full, |d| {
            d.child(div().flex_1().min_w_0().truncate().child(name.clone()))
                .when(mentions > 0, |d| d.child(mention_pill(mentions, cx)))
                .child(
                    icon(IconName::ChevronDown)
                        .size(px(14.))
                        .text_color(c.text_muted),
                )
        });
    let (models, chat, me) = (
        shell.models.clone(),
        Rc::clone(&shell.chat),
        cx.entity().downgrade(),
    );
    let (list_models, list_me) = (models.clone(), me.clone());
    let button = Button::filled_by(folder_row(id), t.layout.top_bar_height, px(0.), content);
    let button = (shell.server_tabs.row(folder_row(id), cx).on_button(button))
        .with_menu_from(move |cx| folder_list(&list_models, &list_me, id, cx));
    let tab = div()
        .id(("server-folder", u64::from(id)))
        .debug_selector(move || format!("server-folder-{id}"))
        .top_bar_control()
        .group(group)
        .relative()
        .flex_none()
        .h_full()
        .w(px(look.width))
        .overflow_hidden()
        .when(active, |d| d.bg(c.bg_primary))
        .child(button)
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(2.))
                .bg(c.sign(folder_color(folder.color))),
        )
        .when(look.cut, |d| d.tooltip(name_tooltip(name.clone(), None)))
        .when(!full && mentions > 0, |d| {
            let pill = mention_pill(mentions, cx);
            d.child(div().absolute().top(px(4.)).right(px(2.)).child(pill))
        });
    let first = inside.first().map_or_else(SharedString::default, |e| {
        SharedString::from(e.key.to_string())
    });
    let tab = movable(tab, TabItem::Folder(id), first, name, shell, cx);
    context_menu(tab, move |cx| folder_menu(&models, &chat, &me, id, cx)).into_any_element()
}

/// The folder `id` as it is now, with the open servers.
fn folder_now(models: &ViewModels, id: u32, cx: &App) -> Option<(FolderSlot, Vec<ServerEntry>)> {
    let slots = tab_slots(models, cx).into_iter();
    let folder = slots.into_iter().find_map(|s| match s {
        TabSlot::Folder(f) if f.id == id => Some(f),
        _ => None,
    })?;
    let entries = models.servers.read(cx).entries();
    let inside = (folder.servers.iter())
        .filter_map(|i| entries.get(*i).cloned())
        .collect();
    Some((folder, inside))
}

/// One row per server with a session; a click opens it.
pub(super) fn server_rows<'a>(
    models: &Entity<ViewModels>,
    servers: impl IntoIterator<Item = &'a ServerEntry>,
    cx: &App,
) -> Vec<MenuItem> {
    let shown = models.read(cx).servers.read(cx).active().map(|e| &e.key);
    let row = |e: &ServerEntry| {
        let away = server_away::sign(e, shown);
        let (models, session) = (models.clone(), e.session?);
        let name = UserText::new(e.name.to_string());
        let row = MenuItem::server(
            e.key.to_string(),
            name,
            e.unread,
            e.mentions,
            move |_, cx| open_server(&models, session, cx),
        );
        Some(row.away(away))
    };
    servers.into_iter().filter_map(row).collect()
}

/// What a click on a folder's tab opens.
fn folder_list(
    models: &Entity<ViewModels>,
    shell: &WeakEntity<ServerShell>,
    id: u32,
    cx: &App,
) -> Vec<MenuItem> {
    let Some((folder, inside)) = folder_now(models.read(cx), id, cx) else {
        return Vec::new();
    };
    let mut items = server_rows(models, &inside, cx);
    items.push(MenuItem::separator());
    let options = folder_options(models, shell, &folder, cx);
    items.push(MenuItem::submenu(Text::new(Key::FolderOptions), options).icon(IconName::Settings2));
    items
}

/// What a right click on a folder's tab opens: its own rows, then each
/// server with the rows its tab would have.
fn folder_menu(
    models: &Entity<ViewModels>,
    chat: &Rc<dyn ChatActions>,
    shell: &WeakEntity<ServerShell>,
    id: u32,
    cx: &App,
) -> Vec<MenuItem> {
    let Some((folder, inside)) = folder_now(models.read(cx), id, cx) else {
        return Vec::new();
    };
    let mut items = folder_options(models, shell, &folder, cx);
    items.push(MenuItem::separator());
    let own = |e: &ServerEntry| {
        let session: SessionId = e.session?;
        let name = UserText::new(e.name.to_string());
        let rows = tab_items(models, chat, shell, session, cx);
        Some(MenuItem::user_submenu(name, rows))
    };
    items.extend(inside.iter().filter_map(own));
    items
}

/// A row that makes one change to the tabs.
fn edit_row(
    shell: &WeakEntity<ServerShell>,
    label: Text,
    glyph: IconName,
    edit: TabEdit,
) -> MenuItem {
    let shell = shell.clone();
    MenuItem::new(label, move |_, cx| {
        shell.update(cx, |s, cx| s.edit_tabs(&edit, cx)).ok();
    })
    .icon(glyph)
}

/// Move left and Move right for `item` between its neighbours.
fn move_rows(
    shell: &WeakEntity<ServerShell>,
    item: &TabItem,
    left: Option<TabItem>,
    right: Option<TabItem>,
) -> Vec<MenuItem> {
    let row = |to: Option<TabItem>, key, glyph, side| {
        let edit = TabEdit::Move(item.clone(), to?, side);
        Some(edit_row(shell, Text::new(key), glyph, edit))
    };
    let rows = [
        row(left, Key::TabMoveLeft, IconName::ArrowLeft, Side::Before),
        row(right, Key::TabMoveRight, IconName::ArrowRight, Side::After),
    ];
    rows.into_iter().flatten().collect()
}

/// The two beside `at` in `row`.
fn neighbours<T>(row: &[T], at: usize) -> (Option<&T>, Option<&T>) {
    let left = at.checked_sub(1).and_then(|i| row.get(i));
    (left, row.get(at + 1))
}

fn folder_options(
    models: &Entity<ViewModels>,
    shell: &WeakEntity<ServerShell>,
    folder: &FolderSlot,
    cx: &App,
) -> Vec<MenuItem> {
    let m = models.read(cx);
    let entries = m.servers.read(cx).entries();
    let slots = tab_slots(m, cx);
    let id = folder.id;
    let (rename, name) = (shell.clone(), folder.name.to_string());
    let mut items = vec![
        MenuItem::new(Text::new(Key::FolderRename), move |window, cx| {
            let name = name.clone();
            rename
                .update(cx, |s, cx| {
                    RenameFolderDialog::open(s, id, name, window, cx);
                })
                .ok();
        })
        .icon(IconName::Pencil),
    ];
    let names = [
        Key::FolderBlue,
        Key::FolderGreen,
        Key::FolderYellow,
        Key::FolderRed,
        Key::FolderPink,
        Key::FolderGrey,
    ];
    let colors = (0..FOLDER_COLORS).zip(names).map(|(at, key)| {
        let edit = TabEdit::Color(id, at);
        let shell = shell.clone();
        MenuItem::new(Text::new(key), move |_, cx| {
            shell.update(cx, |s, cx| s.edit_tabs(&edit, cx)).ok();
        })
        .picked(folder.color == at)
    });
    let colors = MenuItem::submenu(Text::new(Key::FolderColor), colors.collect());
    items.push(colors.icon(IconName::Palette));
    let is_it = |s: &TabSlot| matches!(s, TabSlot::Folder(f) if f.id == id);
    if let Some(at) = slots.iter().position(is_it) {
        let (left, right) = neighbours(&slots, at);
        let item = |s: Option<&TabSlot>| item_of(s?, entries);
        items.extend(move_rows(
            shell,
            &TabItem::Folder(id),
            item(left),
            item(right),
        ));
    }
    let ungroup = TabEdit::Ungroup(id);
    let label = Text::new(Key::FolderUngroup);
    items.push(edit_row(shell, label, IconName::FolderMinus, ungroup));
    items
}

/// Where the server `key` can go among the tabs; empty when it is the only
/// one.
pub(super) fn place_rows(
    models: &Entity<ViewModels>,
    shell: &WeakEntity<ServerShell>,
    key: &Arc<str>,
    cx: &App,
) -> Vec<MenuItem> {
    let m = models.read(cx);
    let entries = m.servers.read(cx).entries();
    let slots = tab_slots(m, cx);
    let me = TabItem::Server(Arc::clone(key));
    let is_me = |i: &usize| entries.get(*i).is_some_and(|e| e.key == *key);
    let Some(at) = slots.iter().position(|s| s.servers().iter().any(is_me)) else {
        return Vec::new();
    };
    if let Some(TabSlot::Folder(folder)) = slots.get(at) {
        let Some(at) = folder.servers.iter().position(is_me) else {
            return Vec::new();
        };
        let (left, right) = neighbours(&folder.servers, at);
        let item = |i: Option<&usize>| Some(TabItem::Server(Arc::clone(&entries.get(*i?)?.key)));
        let mut items = move_rows(shell, &me, item(left), item(right));
        let out = TabEdit::TakeOut(Arc::clone(key));
        let label = Text::new(Key::TabRemoveFromFolder);
        items.push(edit_row(shell, label, IconName::FolderMinus, out));
        return items;
    }
    let (left, right) = neighbours(&slots, at);
    let item = |s: Option<&TabSlot>| item_of(s?, entries);
    let mut items = move_rows(shell, &me, item(left), item(right));
    if let Some(next @ TabItem::Server(_)) = item(right) {
        // The next one is where the folder comes; this one goes first in it.
        let edit = TabEdit::Move(next, me.clone(), Side::Into);
        let label = Text::new(Key::TabGroupNext);
        items.push(edit_row(shell, label, IconName::FolderPlus, edit));
    }
    for slot in &slots {
        if let TabSlot::Folder(folder) = slot {
            let name = UserText::new(folder_name(folder)).0;
            let label = Text::new(Key::TabMoveToFolder).arg("name", name);
            let edit = TabEdit::Move(me.clone(), TabItem::Folder(folder.id), Side::Into);
            items.push(edit_row(shell, label, IconName::FolderPlus, edit));
        }
    }
    items
}

/// "Rename folder" over the shell; an empty name takes the name away.
pub(crate) struct RenameFolderDialog {
    shell: WeakEntity<ServerShell>,
    host: WeakEntity<OverlayHost>,
    window: AnyWindowHandle,
    folder: u32,
    /// Its name as the dialog opened.
    was: String,
    field: TextField,
    _field_events: gpui::Subscription,
}

impl RenameFolderDialog {
    fn open(
        shell: &ServerShell,
        folder: u32,
        name: String,
        window: &mut Window,
        cx: &mut Context<ServerShell>,
    ) {
        let host = shell.overlay.clone();
        let me = cx.entity().downgrade();
        let field = TextField::new(Text::new(Key::FolderUnnamed), false, window, cx);
        field.set_value(name.clone(), window, cx);
        let handle = window.window_handle();
        let dialog = cx.new(|cx| {
            let sub = field.subscribe(window, cx, |this: &mut Self, ev, _, cx| match ev {
                FieldEvent::Submit => this.submit(cx),
                FieldEvent::Changed => {
                    let changed = *this.field.value(cx) != *this.was;
                    keep_changed(&this.host, changed, cx);
                    cx.notify();
                }
            });
            Self {
                shell: me,
                host: host.downgrade(),
                window: handle,
                folder,
                was: name,
                field,
                _field_events: sub,
            }
        });
        present(&host, &dialog, window, cx);
        dialog.update(cx, |d, cx| d.field.focus_all(window, cx));
    }

    /// How many characters the name has.
    fn length(&self, cx: &App) -> usize {
        self.field.value(cx).trim().chars().count()
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        // The counter is red.
        if self.length(cx) > MAX_FOLDER_NAME_CHARS {
            return;
        }
        let edit = TabEdit::Rename(self.folder, self.field.value(cx).to_string());
        close_later(&self.host, cx.entity_id(), self.window, cx);
        self.shell.update(cx, |s, cx| s.edit_tabs(&edit, cx)).ok();
    }
}

impl Render for RenameFolderDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *Theme::of(cx);
        let me = cx.entity().downgrade();
        let (host, window, view) = (self.host.clone(), self.window, cx.entity_id());
        let count = (self.length(cx), MAX_FOLDER_NAME_CHARS);
        frame(&t, Text::new(Key::FolderRename))
            .debug_selector(|| "rename-folder-dialog".into())
            .child(label(&t, Key::FolderNameLabel, Some(count)).mb(t.space.s2))
            .child(self.field.render("rename-folder-input".into()))
            .child(buttons(
                &t,
                "rename-folder",
                Text::new(Key::FolderRenameSave),
                true,
                false,
                move |_, cx| close_later(&host, view, window, cx),
                move |_, cx| drop(me.update(cx, |d, cx| d.submit(cx))),
            ))
    }
}
