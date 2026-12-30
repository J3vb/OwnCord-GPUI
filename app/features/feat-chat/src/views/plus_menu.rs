//! The "+" at the start of a message box (UI-104): what can go into a
//! message besides text. A feature adds its row in `plus_rows`. When
//! files are the only thing, a press runs it at once; otherwise it opens the
//! rows above the box.
//!
//! The rules are those of J3vb/OwnCord (AGPL-3.0):
//! `Client/src/features/messaging/attachSheet.ts`.

use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use owncord_services::uploads::UploadDesk;
use owncord_ui::kit::{IconName, MenuItem, MenuSide, MenuTile, TileInk, icon, tooltip};
use owncord_ui::{Button, Key, Text, Theme};

use super::chat_bar::ChatBar;
use super::create_poll::CreatePollDialog;
use super::expressions::PickerTab;
use super::upload_tray::{Gate, UploadTray};

impl UploadTray {
    /// The rows that can be used now, from the top.
    fn plus_rows(&self, gate: &Gate, cx: &Context<Self>) -> Vec<MenuTile> {
        if self.locked() {
            return Vec::new();
        }
        let me = cx.entity().downgrade();
        let upload = (UploadDesk::get(cx).is_some() && gate.refused.is_none()).then(|| {
            MenuTile::big(
                IconName::Upload,
                TileInk::Plain,
                Text::new(Key::PlusUpload),
                move |_, cx| {
                    drop(me.update(cx, |t, cx| t.pick(cx)));
                },
            )
        });
        let open = !self.composer.is_locked();
        let stickers = (ChatBar::get(cx).stickers && open).then(|| {
            MenuTile::big(
                IconName::Sticker,
                TileInk::Accent,
                Text::new(Key::PlusSticker),
                Self::open_tab(PickerTab::Stickers, cx),
            )
        });
        let polls = ChatBar::get(cx).polls && open;
        let poll = self.at.filter(|_| polls).map(|at| {
            let shell = self.shell.clone();
            MenuTile::big(
                IconName::ChartBar,
                TileInk::Yellow,
                Text::new(Key::PlusPoll),
                move |window, cx| {
                    drop(shell.update(cx, |s, cx| {
                        let weak = cx.entity().downgrade();
                        CreatePollDialog::open(s, weak, at, window, cx);
                    }));
                },
            )
        });
        upload.into_iter().chain(poll).chain(stickers).collect()
    }

    /// The button of this box, `None` where nothing can go into a message.
    pub(super) fn plus_button(&self, gate: &Gate, cx: &Context<Self>) -> Option<AnyElement> {
        let refused = (gate.refused).filter(|_| !self.locked() && UploadDesk::get(cx).is_some());
        button(self.name("plus"), self.plus_rows(gate, cx), refused, cx)
    }
}

/// The tiles of the menu beside each other.
const COLUMNS: usize = 2;

/// The side of the button, and of its icon.
const PLUS: (f32, f32) = (36., 15.);

/// The button over `rows`. Without any it is off, and its tooltip says why
/// files are refused. A single row that is not the upload stays behind a
/// menu, so nobody who wants a file gets something else. The menu shows the
/// rows as tiles, two beside each other.
fn button(name: String, rows: Vec<MenuTile>, refused: Option<Key>, cx: &App) -> Option<AnyElement> {
    let selector = name.clone();
    // A press leaves the focus in the message box.
    let el = div()
        .capture_any_mouse_down(|_, window, _| window.prevent_default())
        .debug_selector(move || selector.clone());
    let id = SharedString::from(name);
    let on = || {
        let label = Text::new(Key::PlusLabel);
        Button::tool(id.clone(), IconName::Plus, label, PLUS, cx)
    };
    let el = match (rows.as_slice(), refused) {
        ([], None) => return None,
        ([], Some(why)) => el.child(
            div()
                .id(id)
                .size(px(PLUS.0))
                .flex()
                .items_center()
                .justify_center()
                .text_color(Theme::of(cx).colors.interactive_muted)
                .tooltip(tooltip(Text::new(why).resolve()))
                .child(icon(IconName::Plus).size(px(PLUS.1))),
        ),
        ([only], None) => {
            let only = only.clone();
            el.child(on().on_click(move |window, cx| only.activate(window, cx)))
        }
        _ => {
            let menu = move |_: &App| {
                (rows.chunks(COLUMNS))
                    .map(|pair| MenuItem::tiles(pair.to_vec()))
                    .collect()
            };
            el.child(on().with_menu_at(MenuSide::Above, menu, |_, _, _| {}))
        }
    };
    Some(el.into_any_element())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui::{Modifiers, Render, TestAppContext, VisualTestContext, Window};

    use super::*;

    type Ran = Rc<RefCell<Vec<&'static str>>>;

    /// The button at the bottom of a window, over rows that can change.
    struct Host {
        refused: Option<Key>,
        rows: Vec<&'static str>,
        ran: Ran,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
            let rows = self.rows.iter().map(|name| {
                let (name, ran) = (*name, Rc::clone(&self.ran));
                let label = Text::new(Key::PlusPoll);
                MenuTile::big(IconName::Upload, TileInk::Plain, label, move |_, _| {
                    ran.borrow_mut().push(name);
                })
            });
            div().size_full().flex().items_end().children(button(
                "plus".into(),
                rows.collect(),
                self.refused,
                cx,
            ))
        }
    }

    fn press(vcx: &mut VisualTestContext) {
        let at = vcx.debug_bounds("plus").expect("the button").center();
        vcx.simulate_click(at, Modifiers::none());
        vcx.run_until_parked();
    }

    #[gpui::test]
    fn one_row_runs_at_once_and_more_open_a_menu(cx: &mut TestAppContext) {
        owncord_ui::testing::init(cx);
        let ran = Ran::default();
        let (host, vcx) = cx.add_window_view(|_, _| Host {
            refused: None,
            rows: vec!["upload"],
            ran: Rc::clone(&ran),
        });
        press(vcx);
        assert_eq!(*ran.borrow(), ["upload"], "no menu for one row");

        host.update(vcx, |h, cx| {
            h.rows.push("poll");
            cx.notify();
        });
        vcx.run_until_parked();
        press(vcx);
        assert_eq!(ran.borrow().len(), 1, "a menu first");
        vcx.simulate_keystrokes("down right enter");
        vcx.run_until_parked();
        assert_eq!(*ran.borrow(), ["upload", "poll"]);

        host.update(vcx, |h, cx| {
            h.refused = Some(Key::AttachNotAllowed);
            h.rows.remove(0);
            cx.notify();
        });
        vcx.run_until_parked();
        press(vcx);
        assert_eq!(ran.borrow().len(), 2, "a menu without the upload");
        vcx.simulate_keystrokes("down enter");
        vcx.run_until_parked();
        assert_eq!(ran.borrow().len(), 3);

        host.update(vcx, |h, cx| {
            h.rows.clear();
            cx.notify();
        });
        vcx.run_until_parked();
        press(vcx);
        assert_eq!(ran.borrow().len(), 3, "it is off");
    }
}
