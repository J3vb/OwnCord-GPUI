//! What a message box says and keeps when nothing can go out: a lock, slow
//! mode, or a client that does not take the message.

use std::time::{Duration, Instant};

use owncord_client::types::{ChannelRow, DeltaKind};

use super::stickers::{open_stickers, set};
use super::*;

const NOT_ALLOWED: &str = "You don't have permission to send messages here.";

fn placeholder(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> String {
    vcx.read_entity(shell, |s, cx| s.composer().placeholder(cx).to_string())
}

/// The line over the main message box.
fn line(shell: &Entity<ServerShell>, vcx: &mut VisualTestContext) -> Option<String> {
    vcx.run_until_parked();
    let text = vcx.read_entity(shell, |s, cx| s.ring(cx).read(cx).refusal_text(cx));
    let drawn = vcx.debug_bounds("composer-refused").is_some();
    assert_eq!(text.is_some(), drawn);
    text
}

/// A locked box takes no file from anywhere and offers no "+", and the reason
/// stays in it while its files come and go.
#[gpui::test]
fn a_locked_box_takes_no_files_and_keeps_its_reason(cx: &mut TestAppContext) {
    let mut r = uploads::start(cx);
    let open = placeholder(&r.shell, &mut r.vcx);
    r.drop_on("composer", &["/tmp/a.png"]);
    let with_files = placeholder(&r.shell, &mut r.vcx);
    assert_ne!(with_files, open);
    posting(&r.models, &mut r.vcx, 2, (false, true), None);
    assert_eq!(placeholder(&r.shell, &mut r.vcx), NOT_ALLOWED);
    assert!(!r.drawn("plus"));

    r.vcx.simulate_keystrokes("ctrl-shift-u");
    assert!(!r.vcx.did_prompt_for_paths());
    let chat = bounds(&mut r.vcx, "main-pane").center();
    r.drag_over(chat, &["/tmp/b.png"]);
    assert!(!r.drawn("drop-zone"));
    r.drop_on("main-pane", &["/tmp/b.png"]);
    let picture = gpui::Image::from_bytes(gpui::ImageFormat::Png, vec![1]);
    r.vcx
        .update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_image(&picture)));
    r.vcx.simulate_keystrokes("ctrl-v");
    r.vcx.run_until_parked();
    assert_eq!(r.up.names(1), ["a.png"]);

    click(&mut r.vcx, "upload-remove-0");
    assert_eq!(placeholder(&r.shell, &mut r.vcx), NOT_ALLOWED);
    posting(&r.models, &mut r.vcx, 3, (true, true), None);
    assert_eq!(placeholder(&r.shell, &mut r.vcx), open);
    assert!(r.drawn("plus"));
}

/// The popup over a box goes when the box is locked: a pick would stand in it
/// and could not be deleted.
#[gpui::test]
fn the_popup_goes_when_its_box_is_locked(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    click(&mut vcx, "emoji-button");
    assert!(vcx.debug_bounds("expression-popup").is_some());
    posting(&models, &mut vcx, 2, (false, true), None);
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("expression-popup").is_none());
    assert_eq!(composer_text(&shell, &mut vcx), "");
}

/// A sticker that slow mode holds back is not kept anywhere, so the line over
/// the box says for how long; it goes when the wait is over.
#[gpui::test]
fn a_sticker_in_slow_mode_says_how_long_to_wait(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    set(&models, &mut vcx, 2, &[(1, "Cat", None)]);
    let channels = fixtures::channels()
        .iter()
        .map(|c| {
            let mut c = ChannelRow::clone(c);
            c.slow_mode = 600;
            c.can_bypass_slow_mode = Some(false);
            Arc::new(c)
        })
        .collect();
    let slow = DeltaKind::ChannelTreeChanged { channels };
    apply(&models, &mut vcx, 3, slow);
    let started = |ago: u64| DeltaKind::SlowModeStarted {
        channel: ch(1),
        at: Instant::now()
            .checked_sub(Duration::from_secs(ago))
            .unwrap(),
    };
    apply(&models, &mut vcx, 4, started(0));
    vcx.simulate_input("typed");
    open_stickers(&mut vcx);
    click(&mut vcx, "pick-sticker-0");
    let said = line(&shell, &mut vcx).expect("said");
    assert!(said.starts_with("Slow mode: wait "), "{said}");
    assert!(sent.stickers.borrow().is_empty());
    assert_eq!(composer_text(&shell, &mut vcx), "typed");

    apply(&models, &mut vcx, 5, started(601));
    assert_eq!(line(&shell, &mut vcx), None);
    open_stickers(&mut vcx);
    click(&mut vcx, "pick-sticker-0");
    assert_eq!(sent.stickers.borrow().len(), 1);
}

/// The line for a sticker does not speak of a text nobody typed.
#[gpui::test]
fn a_refused_sticker_does_not_speak_of_a_text(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    set(&models, &mut vcx, 2, &[(1, "Cat", None)]);
    sent.reject.set(Some(SendRejected::Refused));
    open_stickers(&mut vcx);
    click(&mut vcx, "pick-sticker-0");
    let sticker = line(&shell, &mut vcx).expect("said");
    assert!(!sticker.contains("text"), "{sticker}");
    vcx.simulate_input("hi");
    vcx.simulate_keystrokes("enter");
    let text = line(&shell, &mut vcx).expect("said");
    assert!(text.contains("Your text"), "{text}");
}

/// A message with files that is not taken comes back whole: the mention, the
/// reply and the reason. One that cannot be asked for at all stays, and says
/// why.
#[gpui::test]
fn a_message_with_files_comes_back_whole(cx: &mut TestAppContext) {
    let mut r = uploads::start(cx);
    hover(&mut r.vcx, "message-row-9");
    click(&mut r.vcx, "hover-reply-9");
    r.vcx.simulate_input("@fo");
    r.vcx.run_until_parked();
    r.vcx.simulate_keystrokes("tab");
    r.vcx.simulate_input("look");
    r.drop_on("composer", &["/tmp/a.png"]);

    r.up.with(|s| s.busy = true);
    r.vcx.simulate_keystrokes("enter");
    assert_eq!(r.text(), "@fox look");
    let busy = line(&r.shell, &mut r.vcx).expect("said");
    assert!(busy.starts_with("You're sending too fast"), "{busy}");

    r.up.with(|s| (s.busy, s.reject) = (false, true));
    r.vcx.simulate_keystrokes("enter");
    let full = line(&r.shell, &mut r.vcx).expect("said");
    assert!(full.starts_with("Too many unsent messages"), "{full}");
    assert_eq!(r.text(), "@fox look");
    assert!(r.drawn("reply-bar") && r.drawn("upload-tile-0"));

    r.up.with(|s| s.reject = false);
    r.vcx.simulate_keystrokes("enter");
    r.vcx.run_until_parked();
    assert_eq!(r.up.sent(), [(ch(1), "<@2> look".to_owned(), 1)]);
    assert!(!r.drawn("reply-bar"));
}

/// A reason that is too long for a narrow box takes a second line instead of
/// losing its end.
#[gpui::test]
fn a_long_reason_wraps_in_a_narrow_box(cx: &mut TestAppContext) {
    let (_, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    sent.reject.set(Some(SendRejected::Full));
    vcx.simulate_input("hi");
    vcx.simulate_keystrokes("enter");
    let wide = bounds(&mut vcx, "composer-refused").size.height;
    vcx.simulate_keystrokes("backspace backspace");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("composer-refused").is_none());

    thread_delta(&models, &mut vcx, 2, vec![map_vote(false)]);
    click(&mut vcx, "thread-chip-3");
    vcx.simulate_input("hi");
    vcx.simulate_keystrokes("enter");
    let narrow = bounds(&mut vcx, "composer-refused").size.height;
    assert!(narrow > wide, "{narrow} {wide}");
}
