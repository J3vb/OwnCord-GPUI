//! The built-in commands in the message box (UI-103).

use super::*;

fn sends(sent: &Sent) -> Vec<String> {
    sent.sends
        .borrow()
        .iter()
        .map(|(_, _, t)| t.clone())
        .collect()
}

/// `/` lists the commands while it is all there is; a pick leaves room for
/// the text, and the message goes out rewritten.
#[gpui::test]
fn the_list_completes_a_command_and_the_message_goes_out_rewritten(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.run_until_parked();
    vcx.simulate_input("/");
    vcx.run_until_parked();
    let all = ["/shrug", "/tableflip", "/unflip", "/spoiler", "/me"];
    assert_eq!(rows(&shell, &mut vcx), Some(all.map(String::from).into()));
    vcx.simulate_input("s");
    vcx.simulate_keystrokes("down enter");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), "/spoiler ");
    assert_eq!(rows(&shell, &mut vcx), None);
    vcx.simulate_input("it was | @fo");
    vcx.simulate_keystrokes("tab enter");
    vcx.run_until_parked();
    assert_eq!(sends(&sent), [r"||it was \| <@2>||"], "with its mention");

    vcx.simulate_input("see /me");
    vcx.run_until_parked();
    assert_eq!(rows(&shell, &mut vcx), None, "only at the start");
    vcx.simulate_keystrokes("enter");
    vcx.simulate_input("/home/me is mine");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(sends(&sent)[1..], ["see /me", "/home/me is mine"]);
}

/// Edge case (b): a command without the text it needs is not sent; the box
/// keeps it and says why until something is typed.
#[gpui::test]
fn a_command_without_its_text_stays_in_the_box(cx: &mut TestAppContext) {
    let (shell, sent, mut vcx) = open(cx, size(px(1280.), px(720.)));
    vcx.run_until_parked();
    vcx.simulate_input("/me ");
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert!(sends(&sent).is_empty());
    assert_eq!(composer_text(&shell, &mut vcx), "/me ");
    assert!(vcx.debug_bounds("composer-refused").is_some());
    vcx.simulate_input("waves");
    vcx.run_until_parked();
    assert!(vcx.debug_bounds("composer-refused").is_none());
    vcx.simulate_keystrokes("enter");
    vcx.run_until_parked();
    assert_eq!(sends(&sent), ["_waves_"]);
    assert_eq!(composer_text(&shell, &mut vcx), "");
}
