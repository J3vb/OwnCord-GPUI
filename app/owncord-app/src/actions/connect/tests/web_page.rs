//! A web page where a server should be.

use super::*;

/// A web page at an address that never worked is a wrong address; in place
/// of a server that worked before it is a filter's.
#[gpui::test]
fn a_web_page_is_a_filter_only_where_a_server_was_before(cx: &mut TestAppContext) {
    let s = setup(
        cx,
        FakeSteps::new(
            vec![Password::WebPage, Password::SignedIn, Password::WebPage],
            vec![Connect::Ok],
        ),
    );
    s.backend.profiles.add("", "chat.example").unwrap();
    let sign_in = |cx: &mut TestAppContext| {
        let b = s.backend.clone();
        run(cx, |cx| b.sign_in(request(), cx))
    };
    assert_eq!(sign_in(cx), Err(FailureKind::NotOwnCord.into()));
    assert!(nothing_pending(&s.backend));
    assert!(matches!(sign_in(cx), Ok(BackendStep::Connected(_))));
    assert_eq!(
        sign_in(cx),
        Err(FailureKind::Unreachable(Unreached::Filtered).into())
    );
}
