//! The question where the key of the user's calls is kept (UI-185).

use owncord_viewmodel::{IdentityAsk, JoinBy, VoiceCall};

use super::*;

/// Yes is asked once and shows that it runs; a file that could not be made
/// is said in place, and the dialog closes when the join goes on.
#[gpui::test]
fn a_join_without_a_key_asks_where_to_keep_it(cx: &mut TestAppContext) {
    let (_shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let lounge = ch(fixtures::LOUNGE);
    let change = |vcx: &mut VisualTestContext, f: &dyn Fn(&mut VoiceCall)| -> Option<IdentityAsk> {
        let ask = vcx.update(|_, cx| {
            (models.read(cx).voice.clone()).update(cx, |v, cx| {
                cx.notify();
                f(v);
                v.identity_ask()
            })
        });
        vcx.run_until_parked();
        ask
    };
    let ask = |v: &mut VoiceCall| v.ask_identity(session(), lounge, JoinBy::Channel);
    assert!(change(&mut vcx, &ask).is_some());
    assert!(vcx.debug_bounds("call-key").is_some());
    assert!(vcx.debug_bounds("call-key-error").is_none());

    // The keyboard reaches both buttons.
    row_keys::press(&mut vcx, "tab tab enter");
    assert_eq!(sent.keys_kept.get(), 1);
    change(&mut vcx, &|v| assert!(v.identity_chosen().is_some()));
    click(&mut vcx, "call-key-confirm");
    assert_eq!(sent.keys_kept.get(), 1, "while it runs");
    change(&mut vcx, &|v| {
        assert_eq!(v.identity_answered(session(), false), None);
    });
    assert!(vcx.debug_bounds("call-key-error").is_some());
    click(&mut vcx, "call-key-confirm");
    assert_eq!(sent.keys_kept.get(), 2);
    change(&mut vcx, &|v| {
        let _ = v.identity_chosen();
        assert!(v.identity_answered(session(), true).is_some());
    });
    assert!(vcx.debug_bounds("call-key").is_none(), "the join goes on");

    // No, in three ways: nothing is kept, and the next join asks again.
    for no in ["cancel", "escape", "session"] {
        assert!(change(&mut vcx, &ask).is_some());
        assert!(vcx.debug_bounds("call-key").is_some(), "{no}");
        match no {
            "cancel" => click(&mut vcx, "call-key-cancel"),
            "escape" => vcx.simulate_keystrokes("escape"),
            _ => assert_eq!(change(&mut vcx, &|v| v.session_ended(session())), None),
        }
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("call-key").is_none(), "{no}");
        assert_eq!(change(&mut vcx, &|_| {}), None, "{no}");
    }
    assert_eq!(sent.keys_kept.get(), 2);
}
