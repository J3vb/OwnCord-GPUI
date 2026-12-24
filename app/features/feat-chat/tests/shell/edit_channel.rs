//! The settings of a channel (UI-110).

use super::categories::{LIST, cat, categories};
use super::server_buttons::hold;
use super::*;
use feat_chat::{ContentParts, ForumSettings};
use owncord_client::ChannelError;
use owncord_client::types::{
    ChannelCategory, ChannelChanges, ChannelKind, ChannelOp, ChannelPassword, ChannelRow, DeltaKind,
};
use owncord_viewmodel::Right;

const GAMES: i64 = 2;
const LOUNGE: i64 = 10;

fn shown(vcx: &mut VisualTestContext, name: &'static str) -> bool {
    vcx.debug_bounds(name).is_some()
}

/// The sample's channels with one changed by the server.
fn told(
    models: &Entity<ViewModels>,
    vcx: &mut VisualTestContext,
    rev: u64,
    id: i64,
    change: impl Fn(&mut ChannelRow),
) {
    let mut channels = fixtures::channels().to_vec();
    let row = channels.iter_mut().find(|c| c.id == ch(id)).unwrap();
    change(Arc::make_mut(row));
    let channels = channels.into();
    apply(models, vcx, rev, DeltaKind::ChannelTreeChanged { channels });
}

fn edit(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext, id: i64) {
    let items = shell.read_with(vcx, |s, cx| s.channel_menu(ch(id), cx));
    choose(vcx, &items, &["Edit channel"]);
    assert!(shown(vcx, "edit-channel"));
}

fn asked(sent: &Sent, id: i64) -> Vec<ChannelChanges> {
    let ops = sent.managed.take().into_iter();
    ops.map(|op| match op {
        ChannelOp::EditChannel { channel, changes } if channel == ch(id) => *changes,
        other => panic!("{other:?}"),
    })
    .collect()
}

fn save(vcx: &mut VisualTestContext) {
    click(vcx, "edit-channel-confirm");
}

/// Only what the user touched is sent. What somebody else changes meanwhile
/// shows in the fields left alone and is not undone by Save.
#[gpui::test]
fn an_edit_sends_what_was_touched(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let items = shell.read_with(&vcx, |s, cx| s.channel_menu(ch(GAMES), cx));
    assert!(!labels(&items).contains(&"Edit channel".into()));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    categories(&models, &mut vcx, 71, LIST);

    edit(&shell, &mut vcx, GAMES);
    save(&mut vcx);
    assert!(!shown(&mut vcx, "edit-channel"), "nothing to save");
    assert!(sent.managed.borrow().is_empty());

    edit(&shell, &mut vcx, GAMES);
    assert!(!shown(&mut vcx, "edit-part-voice"));
    vcx.simulate_input("!");
    click(&mut vcx, "edit-part-chat");
    click(&mut vcx, "edit-nsfw");
    told(&models, &mut vcx, 72, GAMES, |c| {
        c.topic = Some("Set by fox".into());
        c.slow_mode = 45;
    });
    (sent.manage_answers.borrow_mut()).push_back(Err(ChannelError::NameTaken));
    save(&mut vcx);
    assert!(shown(&mut vcx, "edit-channel-error"));
    save(&mut vcx);
    assert!(!shown(&mut vcx, "edit-channel"));
    let name = fixtures::channels()
        .iter()
        .find(|c| c.id == ch(GAMES))
        .unwrap()
        .name
        .to_string();
    let want = ChannelChanges {
        name: Some(format!("{name}!")),
        nsfw: Some(true),
        ..ChannelChanges::default()
    };
    assert_eq!(asked(&sent, GAMES), [want.clone(), want]);
}

/// A voice channel's limits are numbers in range; what is wrong shows its
/// part. A password is typed, removed or left alone.
#[gpui::test]
fn a_voice_channel_has_limits_and_a_password(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    edit(&shell, &mut vcx, LOUNGE);
    click(&mut vcx, "edit-part-voice");
    click(&mut vcx, "edit-video-limit");
    vcx.simulate_keystrokes("ctrl-a");
    vcx.simulate_input("100");
    click(&mut vcx, "edit-part-general");
    save(&mut vcx);
    assert!(shown(&mut vcx, "edit-channel-error"));
    assert!(shown(&mut vcx, "edit-video-limit"), "where it is wrong");
    click(&mut vcx, "edit-video-limit");
    vcx.simulate_keystrokes("backspace");
    click(&mut vcx, "edit-password-type");
    vcx.simulate_input("sesame");
    click(&mut vcx, "edit-join-to-create");
    save(&mut vcx);
    let want = ChannelChanges {
        max_video: Some(10),
        password: Some(ChannelPassword::new("sesame".into())),
        join_to_create: Some(true),
        ..ChannelChanges::default()
    };
    assert_eq!(asked(&sent, LOUNGE), [want]);

    told(&models, &mut vcx, 71, LOUNGE, |c| c.voice.locked = true);
    edit(&shell, &mut vcx, LOUNGE);
    click(&mut vcx, "edit-part-voice");
    click(&mut vcx, "edit-password-remove");
    click(&mut vcx, "edit-password-keep");
    save(&mut vcx);
    assert!(sent.managed.borrow().is_empty(), "left alone");
    edit(&shell, &mut vcx, LOUNGE);
    click(&mut vcx, "edit-part-voice");
    click(&mut vcx, "edit-password-remove");
    save(&mut vcx);
    let password = Some(ChannelPassword::default());
    assert_eq!(asked(&sent, LOUNGE)[0].password, password);
}

/// Escape works also after the field that was typed in went away.
#[gpui::test]
fn escape_outlives_the_field_typed_in(cx: &mut TestAppContext) {
    let (shell, _sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    let ways: [&dyn Fn(&mut VisualTestContext); 3] = [
        &|vcx| {
            click(vcx, "edit-password-type");
            click(vcx, "edit-password-keep");
        },
        &|vcx| {
            click(vcx, "edit-password-type");
            told(&models, vcx, 71, LOUNGE, |c| c.voice.locked = true);
            assert!(!shown(vcx, "edit-password-field"));
        },
        &|vcx| {
            click(vcx, "edit-user-limit");
            vcx.simulate_keystrokes("enter");
            vcx.run_until_parked();
            assert!(shown(vcx, "edit-channel-error"), "no name");
        },
    ];
    for way in ways {
        edit(&shell, &mut vcx, LOUNGE);
        vcx.simulate_keystrokes("ctrl-a backspace");
        click(&mut vcx, "edit-part-voice");
        way(&mut vcx);
        vcx.simulate_keystrokes("escape");
        assert!(!shown(&mut vcx, "edit-channel"));
    }
}

/// A category that is deleted after it was picked is no longer picked.
#[gpui::test]
fn a_deleted_category_is_not_asked_for(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    categories(&models, &mut vcx, 71, LIST);
    edit(&shell, &mut vcx, GAMES);
    click(&mut vcx, "edit-channel-category");
    vcx.simulate_keystrokes("down down down enter");
    vcx.run_until_parked();
    click(&mut vcx, "edit-part-chat");
    click(&mut vcx, "edit-nsfw");
    (sent.manage_answers.borrow_mut()).push_back(Err(ChannelError::NameTaken));
    save(&mut vcx);
    categories(&models, &mut vcx, 72, &[LIST[0], LIST[2]]);
    save(&mut vcx);
    let want = |category| ChannelChanges {
        nsfw: Some(true),
        category,
        ..ChannelChanges::default()
    };
    let there = want(ChannelCategory::Is(cat(9)));
    assert_eq!(asked(&sent, GAMES), [there, want(ChannelCategory::Same)]);
}

/// The server sends its list of categories with the sign-in and after a
/// change of it, not to somebody who is let to manage the channels
/// meanwhile: the ones the channels are in are offered all the same.
#[gpui::test]
fn the_categories_of_the_channels_are_offered_without_a_list(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    edit(&shell, &mut vcx, GAMES);
    click(&mut vcx, "edit-channel-category");
    vcx.simulate_keystrokes("down down down enter");
    vcx.run_until_parked();
    save(&mut vcx);
    let voice = ChannelChanges {
        category: ChannelCategory::Is(cat(2)),
        ..ChannelChanges::default()
    };
    assert_eq!(asked(&sent, GAMES), [voice]);
}

/// The dialog goes with its channel. Delete Channel in it asks first.
#[gpui::test]
fn a_deleted_channel_closes_its_settings(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    edit(&shell, &mut vcx, GAMES);
    click(&mut vcx, "edit-delete-channel");
    click(&mut vcx, "delete-channel-confirm");
    let channel = ch(GAMES);
    assert_eq!(sent.managed.take(), [ChannelOp::DeleteChannel { channel }]);
    apply(&models, &mut vcx, 71, DeltaKind::ChannelRemoved { channel });
    assert!(!shown(&mut vcx, "edit-channel"));
}

/// A forum has the part another feature gives it. Changes left in there
/// hold the dialog open once, on every way out of it.
#[gpui::test]
fn a_forums_own_part_is_not_lost(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    let unsaved = Rc::new(Cell::new(None));
    let asked = Rc::new(RefCell::new(Vec::new()));
    let (dirty, built) = (Rc::clone(&unsaved), Rc::clone(&asked));
    vcx.update(|w, cx| {
        let parts = ContentParts::default().with_forum_settings(Rc::new(move |s, c, _, cx| {
            built.borrow_mut().push((s, c));
            let dirty = Rc::clone(&dirty);
            Some(ForumSettings {
                view: cx.new(|_| Tags).into(),
                unsaved: Rc::new(move |_| dirty.get()),
            })
        }));
        shell.update(cx, |s, cx| s.set_content(parts, w, cx));
    });
    edit(&shell, &mut vcx, GAMES);
    assert!(!shown(&mut vcx, "edit-part-forum"), "not a forum");
    click(&mut vcx, "edit-part-chat");
    vcx.simulate_keystrokes("escape");
    assert!(!shown(&mut vcx, "edit-channel"));
    told(&models, &mut vcx, 71, GAMES, |c| {
        c.kind = ChannelKind::Forum
    });
    let items = shell.read_with(&vcx, |s, cx| s.channel_menu(ch(GAMES), cx));
    assert!(
        !labels(&items).contains(&"Mark as read".into()),
        "its posts are read one by one"
    );
    edit(&shell, &mut vcx, GAMES);
    unsaved.set(Some(1));
    vcx.simulate_keystrokes("escape");
    assert!(!shown(&mut vcx, "edit-channel"), "it was never opened");

    let ways: [fn(&mut VisualTestContext); 4] = [
        |vcx| vcx.simulate_keystrokes("escape"),
        |vcx| click(vcx, "edit-channel-cancel"),
        save,
        |vcx| {
            vcx.simulate_click(point(px(5.), px(5.)), Modifiers::none());
            vcx.run_until_parked();
        },
    ];
    for leave in ways {
        unsaved.set(Some(1));
        edit(&shell, &mut vcx, GAMES);
        click(&mut vcx, "edit-part-forum");
        assert!(shown(&mut vcx, "the-tags"));
        click(&mut vcx, "edit-part-general");
        leave(&mut vcx);
        assert!(shown(&mut vcx, "edit-channel-error"));
        assert!(shown(&mut vcx, "the-tags"), "it shows what is not saved");
        unsaved.set(Some(2));
        leave(&mut vcx);
        assert!(shown(&mut vcx, "edit-channel"), "changed since");
        leave(&mut vcx);
        assert!(!shown(&mut vcx, "edit-channel"));
        edit(&shell, &mut vcx, GAMES);
        click(&mut vcx, "edit-part-forum");
        unsaved.set(None);
        leave(&mut vcx);
        assert!(!shown(&mut vcx, "edit-channel"), "nothing to lose");
    }
    assert!(sent.managed.borrow().is_empty());
    let one = (session(), ch(GAMES));
    assert_eq!(asked.take(), [one; 8]);
}

struct Tags;

impl gpui::Render for Tags {
    fn render(
        &mut self,
        _: &mut gpui::Window,
        _: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        use gpui::{InteractiveElement as _, Styled as _};
        gpui::div().h(px(40.)).debug_selector(|| "the-tags".into())
    }
}

/// Tab reaches the parts and Delete Channel, and Enter presses them.
#[gpui::test]
fn the_parts_open_with_the_keyboard(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    hold(&models, &mut vcx, 70, &[Right::MANAGE_CHANNELS]);
    categories(&models, &mut vcx, 71, LIST);
    edit(&shell, &mut vcx, GAMES);
    // The name has the keyboard; Delete Channel and the parts are before it.
    row_keys::press(&mut vcx, "shift-tab shift-tab enter");
    assert!(shown(&mut vcx, "edit-nsfw"), "the chat's part");
    row_keys::press(&mut vcx, "tab enter");
    assert!(shown(&mut vcx, "delete-channel-confirm"));
}
