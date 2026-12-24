//! Managing categories (UI-111).

use super::server_buttons::hold;
use super::*;
use owncord_client::ChannelError;
use owncord_client::types::{CategoryId, CategoryRow, ChannelOp, DeltaKind};
use owncord_ui::MenuItem;
use owncord_viewmodel::{GroupKey, Right};

pub(super) fn cat(id: i64) -> CategoryId {
    CategoryId::new(id).unwrap()
}

/// The server's categories, in this order.
pub(super) fn categories(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    list: &[(i64, &str)],
) {
    let rows = (list.iter().zip(0..)).map(|((id, name), position)| {
        Arc::new(CategoryRow {
            id: cat(*id),
            name: Arc::from(*name),
            position,
        })
    });
    let categories = rows.collect();
    apply(
        models,
        vcx,
        rev,
        DeltaKind::CategoriesChanged { categories },
    );
}

pub(super) const LIST: &[(i64, &str)] =
    &[(1, "Text Channels"), (9, "Empty"), (2, "Voice Channels")];

fn menu(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext, id: i64) -> Vec<MenuItem> {
    let key = GroupKey::Category(cat(id));
    shell.read_with(vcx, |s, cx| s.category_menu(&key, cx))
}

fn shown(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

/// Only who manages the channels sees the empty categories and the entries
/// that change one; losing the right takes both away.
#[gpui::test]
fn managing_shows_by_right(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    categories(&models, &mut vcx, 70, LIST);
    let plain = menu(&shell, &mut vcx, 1).len();
    assert!(!shown(&mut vcx, "category-cat:9"));

    hold(&models, &mut vcx, 71, &[Right::MANAGE_CHANNELS]);
    let tops = ["category-cat:1", "category-cat:9", "category-cat:2"]
        .map(|name| bounds(&mut vcx, name).top());
    assert!(tops.is_sorted(), "in the server's order: {tops:?}");
    assert!(shown(&mut vcx, "category-empty-cat:9"));
    assert!(!shown(&mut vcx, "category-empty-cat:1"));
    let items = menu(&shell, &mut vcx, 1);
    assert_eq!(
        labels(&items[plain..]),
        [
            "",
            "Create channel",
            "Create category",
            "Rename category",
            "Move category up",
            "Move category down",
            "Delete category"
        ]
    );
    let enabled =
        |items: &[MenuItem]| [&items[plain + 4], &items[plain + 5]].map(MenuItem::is_enabled);
    assert_eq!(enabled(&items), [false, true]);
    assert_eq!(enabled(&menu(&shell, &mut vcx, 9)), [true, true]);
    assert_eq!(enabled(&menu(&shell, &mut vcx, 2)), [true, false]);

    let pinned = shell.read_with(&vcx, |s, cx| s.category_menu(&GroupKey::Pinned, cx));
    assert_eq!(pinned.len(), plain, "the pinned channels are no category");

    click(&mut vcx, "category-cat:9");
    assert!(!shown(&mut vcx, "category-empty-cat:9"), "folded");
    hold(&models, &mut vcx, 72, &[]);
    assert!(!shown(&mut vcx, "category-cat:9"));
    assert_eq!(menu(&shell, &mut vcx, 1).len(), plain);
}

/// Someone who was just let to manage the channels has no list from the
/// server yet: a category their channels name can be renamed and deleted, and
/// moves once its place is known.
#[gpui::test]
fn a_category_is_managed_before_the_list_arrives(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    let items = menu(&shell, &mut vcx, 1);
    let entry = |items: &[MenuItem], name: &str| {
        let at = labels(items).iter().position(|label| label == name);
        items[at.unwrap_or_else(|| panic!("no {name}"))].is_enabled()
    };
    assert!(entry(&items, "Rename Category") && entry(&items, "Delete Category"));
    assert!(!entry(&items, "Move Category Up") && !entry(&items, "Move Category Down"));

    choose(&mut vcx, &items, &["Rename Category"]);
    vcx.simulate_input("!");
    vcx.simulate_keystrokes("enter");
    choose(&mut vcx, &items, &["Delete Category"]);
    click(&mut vcx, "delete-category-confirm");
    let (category, name) = (cat(1), "Text Channels!".to_owned());
    let asked = [
        ChannelOp::RenameCategory { category, name },
        ChannelOp::DeleteCategory { category },
    ];
    assert_eq!(sent.managed.take(), asked);

    categories(&models, &mut vcx, 71, LIST);
    let items = menu(&shell, &mut vcx, 1);
    assert!(entry(&items, "Move Category Down"));
}

/// A category is made and renamed in a dialog, which keeps what was typed
/// when the server refuses it, and asks for nothing when nothing changed.
#[gpui::test]
fn a_dialog_names_a_category(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    categories(&models, &mut vcx, 71, LIST);
    let items = menu(&shell, &mut vcx, 1);
    choose(&mut vcx, &items, &["Create category"]);
    vcx.simulate_keystrokes("enter");
    assert!(shown(&mut vcx, "category-name-error"), "no name");
    vcx.simulate_input("  Empty ");
    assert!(!shown(&mut vcx, "category-name-error"));
    (sent.manage_answers.borrow_mut()).push_back(Err(ChannelError::NameTaken));
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(shown(&mut vcx, "category-name-error"));
    vcx.simulate_input("2");
    click(&mut vcx, "category-name-confirm");
    assert!(!shown(&mut vcx, "category-name-confirm"), "done");
    let create = |name: &str| ChannelOp::CreateCategory { name: name.into() };
    let asked = sent.managed.take();
    assert_eq!(asked, [create("Empty"), create("Empty 2")]);

    choose(&mut vcx, &items, &["Rename category"]);
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(!shown(&mut vcx, "category-name-confirm"), "the same name");
    choose(&mut vcx, &items, &["Rename category"]);
    vcx.simulate_input("!");
    vcx.simulate_keystrokes("enter");
    let (category, name) = (cat(1), "Text Channels!".to_owned());
    let rename = ChannelOp::RenameCategory { category, name };
    assert_eq!(sent.managed.take(), [rename]);
}

/// A move sends the whole order as it is at the click, not as it was when the
/// menu opened; a delete asks first.
#[gpui::test]
fn categories_move_and_go(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    categories(&models, &mut vcx, 71, LIST);
    let items = menu(&shell, &mut vcx, 9);
    (sent.manage_answers.borrow_mut()).push_back(Err(ChannelError::Stale));
    choose(&mut vcx, &items, &["Move category up"]);
    choose(&mut vcx, &items, &["Move category down"]);
    let order = |ids: [i64; 3]| ChannelOp::OrderCategories {
        order: ids.map(cat).into(),
    };
    assert_eq!(sent.managed.take(), [order([9, 1, 2]), order([1, 2, 9])]);
    // The menu is still open when another manager's order arrives.
    let other = [LIST[2], LIST[0], LIST[1]];
    categories(&models, &mut vcx, 72, &other);
    choose(&mut vcx, &items, &["Move category up"]);
    assert_eq!(sent.managed.take(), [order([2, 9, 1])]);

    choose(&mut vcx, &items, &["Delete category"]);
    click(&mut vcx, "delete-category-cancel");
    assert!(sent.managed.borrow().is_empty());
    choose(&mut vcx, &items, &["Delete category"]);
    click(&mut vcx, "delete-category-confirm");
    let gone = ChannelOp::DeleteCategory { category: cat(9) };
    assert_eq!(sent.managed.take(), [gone]);
}
