//! The order of the server tabs and their folders (UI-155).

use gpui::{Bounds, Modifiers, MouseButton, Pixels, Point, point};
use owncord_viewmodel::{TabSlot, arranged};

use super::*;

/// Three servers: the fixture's own at 0, "Book club" and "Work chat".
pub(super) fn open_three(
    cx: &mut TestAppContext,
    width: f32,
) -> (Entity<ServerShell>, VisualTestContext, Entity<ViewModels>) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(width), px(720.)));
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.signed_in("club:8443", "Book club", SessionId::new(100).unwrap());
            s.signed_in("work:8443", "Work chat", SessionId::new(101).unwrap());
            s.activate(session());
            cx.notify();
        });
    });
    vcx.run_until_parked();
    (shell, vcx, models)
}

/// The tabs as drawn: "0 [1 2]", by place among the open servers.
fn row(models: &Entity<ViewModels>, vcx: &mut VisualTestContext) -> String {
    vcx.read_entity(models, |m, cx| {
        let servers = m.servers.read(cx);
        let open: Vec<&str> = servers.entries().iter().map(|e| &*e.key).collect();
        let slots = arranged(m.layout.read(cx).tabs(), &open);
        let part = |s: &TabSlot| {
            let inside: Vec<String> = s.servers().iter().map(usize::to_string).collect();
            match s {
                TabSlot::Server(_) => inside.concat(),
                TabSlot::Folder(_) => format!("[{}]", inside.join(" ")),
            }
        };
        slots.iter().map(part).collect::<Vec<_>>().join(" ")
    })
}

/// A place in `bounds`, `part` of the way from left to right.
fn within(b: Bounds<Pixels>, part: f32) -> Point<Pixels> {
    point(b.left() + b.size.width * part, b.center().y)
}

/// Drags the tab `from` to `part` of the way over the tab `to`.
pub(super) fn drag(vcx: &mut VisualTestContext, from: &'static str, to: &'static str, part: f32) {
    let start = bounds(vcx, from).center();
    let end = within(bounds(vcx, to), part);
    let (left, none) = (MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(start, None, none);
    vcx.simulate_mouse_down(start, left, none);
    vcx.simulate_mouse_move(start + point(px(8.), px(0.)), Some(left), none);
    vcx.simulate_mouse_move(end, Some(left), none);
    vcx.simulate_mouse_move(end, Some(left), none);
    vcx.simulate_mouse_up(end, left, none);
    vcx.run_until_parked();
}

fn keys(vcx: &mut VisualTestContext, keys: &str) {
    vcx.simulate_keystrokes(keys);
    vcx.run_until_parked();
}

fn right_click(vcx: &mut VisualTestContext, name: &'static str) {
    let at = bounds(vcx, name).center();
    vcx.simulate_mouse_down(at, MouseButton::Right, Modifiers::none());
    vcx.simulate_mouse_up(at, MouseButton::Right, Modifiers::none());
    vcx.run_until_parked();
}

/// A drop at the edge moves, one on the middle makes a folder; a drop beside
/// the tabs changes nothing.
#[gpui::test]
fn dragging_a_tab_moves_it_or_makes_a_folder(cx: &mut TestAppContext) {
    let (_, mut vcx, models) = open_three(cx, 1280.);
    assert_eq!(row(&models, &mut vcx), "0 1 2");
    drag(&mut vcx, "server-tab-2", "server-tab-0", 0.1);
    assert_eq!(row(&models, &mut vcx), "2 0 1");
    assert!(bounds(&mut vcx, "server-tab-2").left() < bounds(&mut vcx, "server-tab-0").left());

    drag(&mut vcx, "server-tab-2", "server-online", 0.5);
    assert_eq!(row(&models, &mut vcx), "2 0 1");

    drag(&mut vcx, "server-tab-2", "server-tab-1", 0.5);
    assert_eq!(row(&models, &mut vcx), "0 [1 2]");
    drag(&mut vcx, "server-tab-0", "server-folder-1", 0.5);
    assert_eq!(row(&models, &mut vcx), "[1 2 0]");
}

/// A folder's tab lists its servers, opens one, and is named and taken
/// apart from its menu.
#[gpui::test]
fn a_folder_lists_its_servers_and_has_a_menu(cx: &mut TestAppContext) {
    let (_, mut vcx, models) = open_three(cx, 1280.);
    // "Create folder with next server": left, right, group.
    right_click(&mut vcx, "server-tab-1");
    keys(&mut vcx, "down down down right down down enter");
    assert_eq!(row(&models, &mut vcx), "0 [1 2]");
    assert!(vcx.debug_bounds("server-tab-1").is_none());

    click(&mut vcx, "server-folder-1");
    keys(&mut vcx, "down down enter");
    let active = vcx.read_entity(&models, |m, cx| {
        let servers = m.servers.read(cx);
        servers.active().map(|e| e.name.to_string())
    });
    assert_eq!(
        active.as_deref(),
        Some("Work chat"),
        "the second one opened"
    );

    right_click(&mut vcx, "server-folder-1");
    keys(&mut vcx, "down enter");
    bounds(&mut vcx, "rename-folder-dialog");
    vcx.simulate_input(&"a".repeat(33));
    keys(&mut vcx, "enter");
    bounds(&mut vcx, "rename-folder-dialog");
    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input("Hobby");
    keys(&mut vcx, "enter");
    assert!(vcx.debug_bounds("rename-folder-dialog").is_none());
    let name = vcx.read_entity(&models, |m, cx| {
        let open = ["club:8443", "work:8443"];
        match arranged(m.layout.read(cx).tabs(), &open).as_slice() {
            [TabSlot::Folder(f)] => f.name.to_string(),
            other => panic!("{other:?}"),
        }
    });
    assert_eq!(name, "Hobby");

    // Rename, colour, move left, ungroup.
    right_click(&mut vcx, "server-folder-1");
    keys(&mut vcx, "down down down down enter");
    assert_eq!(row(&models, &mut vcx), "0 1 2");
}

/// Edge case: a folder that does not fit goes into the +N menu, and the
/// server that is open stays in the bar.
#[gpui::test]
fn a_folder_fits_a_narrow_bar(cx: &mut TestAppContext) {
    let (_, mut vcx, models) = open_three(cx, 1280.);
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            for n in 0..3 {
                let session = SessionId::new(102 + n).unwrap();
                s.signed_in(&format!("s{n}"), &format!("Server number {n}"), session);
            }
            s.activate(session());
            cx.notify();
        });
    });
    vcx.run_until_parked();
    drag(&mut vcx, "server-tab-5", "server-tab-4", 0.5);
    bounds(&mut vcx, "server-folder-1");
    vcx.simulate_resize(size(px(650.), px(720.)));
    vcx.run_until_parked();
    vcx.update(|window, _| window.refresh());
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("server-folder-1").is_none());
    let more = bounds(&mut vcx, "server-tabs-more");
    assert!(bounds(&mut vcx, "server-tab-0").right() < more.left());
}

fn active(models: &Entity<ViewModels>, vcx: &mut VisualTestContext) -> Option<SessionId> {
    vcx.read_entity(models, |m, cx| {
        m.servers.read(cx).active().and_then(|e| e.session)
    })
}

/// Edge case: servers that each say the highest number of mentions, in one
/// folder and behind "+N".
#[gpui::test]
fn mentions_of_several_servers_have_no_end(cx: &mut TestAppContext) {
    let (_, mut vcx, models) = open_three(cx, 1280.);
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            for id in [100, 101] {
                s.set_unread(SessionId::new(id).unwrap(), true, u32::MAX);
            }
            cx.notify();
        });
    });
    drag(&mut vcx, "server-tab-2", "server-tab-1", 0.5);
    assert_eq!(row(&models, &mut vcx), "0 [1 2]");
    for width in [1280., 650.] {
        vcx.simulate_resize(size(px(width), px(720.)));
        vcx.run_until_parked();
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        bounds(&mut vcx, "server-tab-0");
    }
}

/// A folder is one of the tabs for the arrow keys (D-496); Enter opens its
/// list, and Tab stops at it once its server is the open one.
#[gpui::test]
fn a_folder_opens_with_the_keyboard(cx: &mut TestAppContext) {
    let (shell, mut vcx, models) = open_three(cx, 1280.);
    drag(&mut vcx, "server-tab-1", "server-tab-0", 0.5);
    assert_eq!(row(&models, &mut vcx), "[0 1] 2");
    row_keys::tab_to(&shell, &mut vcx, "servers");
    row_keys::press(&mut vcx, "right enter");
    assert_eq!(active(&models, &mut vcx), SessionId::new(101));
    row_keys::tab_to(&shell, &mut vcx, "servers");
    row_keys::press(&mut vcx, "left enter down down enter");
    assert_eq!(active(&models, &mut vcx), SessionId::new(100));
    row_keys::tab_to(&shell, &mut vcx, "servers");
    row_keys::press(&mut vcx, "enter down enter");
    assert_eq!(active(&models, &mut vcx), Some(session()));
}

/// The button for the tabs that do not fit is the last of them for the arrow
/// keys.
#[gpui::test]
fn the_tabs_that_do_not_fit_open_with_the_keyboard(cx: &mut TestAppContext) {
    let (shell, mut vcx, models) = open_three(cx, 1280.);
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            for n in 0..20 {
                let session = SessionId::new(200 + n).unwrap();
                s.signed_in(&format!("s{n}"), &format!("Server number {n}"), session);
            }
            s.activate(session());
            cx.notify();
        });
    });
    for _ in 0..2 {
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
    }
    bounds(&mut vcx, "server-tabs-more");
    row_keys::tab_to(&shell, &mut vcx, "servers");
    row_keys::press(&mut vcx, "end enter");
    // Its list starts with the first server without a tab.
    let hidden = (0..23).find(|i| {
        let tab = Box::leak(format!("server-tab-{i}").into_boxed_str());
        vcx.debug_bounds(tab).is_none()
    });
    row_keys::press(&mut vcx, "down enter");
    let opened = vcx.read_entity(&models, |m, cx| {
        let servers = m.servers.read(cx);
        let active = servers.active().map(|e| Arc::clone(&e.key));
        (servers.entries().iter()).position(|e| Some(&e.key) == active.as_ref())
    });
    assert!(
        hidden.is_some() && opened == hidden,
        "{opened:?} {hidden:?}"
    );
}

/// The list of a folder marks a server with unread messages; one with
/// mentions has their number instead.
#[gpui::test]
fn a_folders_list_marks_unread_servers(cx: &mut TestAppContext) {
    let (_, mut vcx, models) = open_three(cx, 1280.);
    drag(&mut vcx, "server-tab-2", "server-tab-1", 0.5);
    let marked = |vcx: &mut VisualTestContext, unread, mentions| {
        vcx.update(|_, cx| {
            let servers = models.read(cx).servers.clone();
            servers.update(cx, |s, cx| {
                s.set_unread(SessionId::new(101).unwrap(), unread, mentions);
                cx.notify();
            });
        });
        vcx.run_until_parked();
        click(vcx, "server-folder-1");
        let dot = vcx.debug_bounds("server-unread-work:8443").is_some();
        keys(vcx, "escape");
        dot
    };
    assert!(!marked(&mut vcx, false, 0));
    assert!(marked(&mut vcx, true, 0));
    assert!(!marked(&mut vcx, true, 2));
}

/// A server without a name goes by its address, which streamer mode covers in
/// the tabs and masks in the jump list. A server with a name keeps it.
#[gpui::test]
fn streamer_mode_masks_a_server_without_a_name(cx: &mut TestAppContext) {
    const ADDRESS: &str = "a-long-address.home.example:8443";
    // Wide enough for every name to be written out.
    let (_shell, mut vcx, models) = open_three(cx, 1920.);
    vcx.update(|_, cx| {
        let servers = models.read(cx).servers.clone();
        servers.update(cx, |s, cx| {
            s.signed_in(ADDRESS, ADDRESS, SessionId::new(102).unwrap());
            s.activate(session());
            // The header has no cover of its own then.
            let open = s.active().unwrap().key.to_string();
            s.rename(&open, "Friends");
            cx.notify();
        });
    });
    vcx.run_until_parked();
    let found = |vcx: &mut VisualTestContext| -> Vec<String> {
        vcx.read_entity(&models, |m, cx| {
            let all = feat_chat::views::switcher::jump_results("", m, cx);
            all.iter().map(|i| i.label.to_string()).collect()
        })
    };
    assert!(vcx.debug_bounds("server-name-cover").is_none());
    assert!(found(&mut vcx).iter().any(|l| l == ADDRESS));

    vcx.update(|_, cx| owncord_ui::streamer::set(true, cx));
    vcx.run_until_parked();
    let tab = bounds(&mut vcx, "server-tab-3");
    let cover = bounds(&mut vcx, "server-name-cover");
    assert!(tab.contains(&cover.center()), "{cover:?} in {tab:?}");
    let labels = found(&mut vcx);
    assert!(!labels.iter().any(|l| l.contains("home.example")));
    assert!(labels.iter().any(|l| l == "Book club"));
}
