//! Server emoji.

use super::*;

/// A server whose emoji 3 has a picture and whose emoji 4 does not arrive.
struct EmojiServer;

impl owncord_client::images::MediaFetch for EmojiServer {
    fn fetch(
        &self,
        session: SessionId,
        path: String,
        _: u64,
    ) -> owncord_client::images::BoxFuture<
        '_,
        Result<owncord_client::images::MediaReply, owncord_client::images::TransportError>,
    > {
        assert_eq!(session, super::session());
        // A 1 x 1 GIF.
        const GIF: &[u8] = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff!\xf9\x04\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
        Box::pin(async move {
            if path == "/api/v1/emoji/3/image" {
                Ok(owncord_client::images::MediaReply {
                    bytes: GIF.to_vec(),
                    content_type: None,
                    animated: false,
                })
            } else {
                Err(owncord_client::images::TransportError::Closed)
            }
        })
    }
}

/// `:shortcode:` in a message and in a reaction draws the server emoji's
/// picture; one whose picture does not arrive, and every one once the
/// server removes it, reads as its text again.
#[gpui::test]
fn server_emoji_draw_in_messages_and_reactions_until_removed(cx: &mut TestAppContext) {
    use owncord_bridge::{RuntimeSlot, Tokio};
    use owncord_client::types::Reaction;

    cx.executor().allow_parking();
    cx.update(|cx| {
        Tokio::init(cx, RuntimeSlot::build().unwrap());
        owncord_services::init_pictures(Arc::new(EmojiServer), cx);
    });
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let mut row = (*fixtures::messages_with(fixtures::GENERAL, &["x"; 13])[12]).clone();
    row.reactions = Arc::from(vec![Reaction {
        emoji: Arc::from(":wave:"),
        count: 2,
        me: false,
    }]);
    let texts = ["x"; 13].map(|_| "both :WAVE: and :lost: and :nosuch:");
    let with_text = fixtures::messages_with(fixtures::GENERAL, &texts);
    row.content = with_text[12].content.clone();
    row.rich = Arc::clone(&with_text[12].rich);
    append(&models, &mut vcx, 2, Arc::new(row));
    assert!(vcx.debug_bounds("emoji-layer").is_none(), "no emoji yet");
    assert!(vcx.debug_bounds("emoji-picture").is_none());

    set_emoji(&models, &mut vcx, 3, &[(3, "wave"), (4, "lost")]);
    assert!(drawn_soon(&mut vcx, "emoji-layer"), "in the message");
    assert!(drawn_soon(&mut vcx, "emoji-picture"), "in the reaction");

    set_emoji(&models, &mut vcx, 4, &[(4, "lost")]);
    assert!(vcx.debug_bounds("emoji-layer").is_none(), "text again");
    assert!(vcx.debug_bounds("emoji-picture").is_none());
    vcx.update(|_, cx| Tokio::shutdown(cx, std::time::Duration::from_secs(1)));
}

/// A moving server emoji plays in the window the user works in, and stands
/// still with "Animate emoji" off or while another window is in front.
#[gpui::test]
fn a_moving_emoji_plays_unless_it_is_turned_off(cx: &mut TestAppContext) {
    use owncord_client::types::Reaction;

    let (_, mut vcx, models, _, _) = with_pictures(cx, "look", &["gif0"], 0);
    let mut row = (*fixtures::messages_with(fixtures::GENERAL, &["x"; 14])[13]).clone();
    row.reactions = Arc::from(vec![Reaction {
        emoji: Arc::from(":wave:"),
        count: 2,
        me: false,
    }]);
    append(&models, &mut vcx, 3, Arc::new(row));
    set_emoji(&models, &mut vcx, 4, &[(3, "wave")]);
    assert!(drawn_soon(&mut vcx, "emoji-picture"));
    vcx.deactivate_window();
    super::avatars::settle(&mut vcx);
    assert!(vcx.debug_bounds("emoji-moving").is_none(), "nobody looks");
    vcx.update(|window, _| window.activate_window());
    assert!(drawn_soon(&mut vcx, "emoji-moving"));
    vcx.update(|_, cx| owncord_services::set_animate_emoji(false, cx));
    super::avatars::settle(&mut vcx);
    assert!(vcx.debug_bounds("emoji-moving").is_none(), "turned off");
    assert!(vcx.debug_bounds("emoji-picture").is_some(), "its still");
}

/// A message of nothing but emoji is large, the server's emoji included
/// while they have a picture; words, or more than 27, are not. An edited
/// one keeps "(edited)" small, on a line of its own.
#[gpui::test]
fn a_message_of_only_emoji_is_large(cx: &mut TestAppContext) {
    use owncord_bridge::{RuntimeSlot, Tokio};

    cx.executor().allow_parking();
    cx.update(|cx| {
        Tokio::init(cx, RuntimeSlot::build().unwrap());
        owncord_services::init_pictures(Arc::new(EmojiServer), cx);
    });
    let (_, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    set_emoji(&models, &mut vcx, 2, &[(3, "wave"), (4, "lost")]);
    let mut rev = 2;
    let mut send = |vcx: &mut VisualTestContext, text: &str, edited: bool| {
        rev += 1;
        let mut row = (*fixtures::messages_with(fixtures::GENERAL, &["x"; 13])[12]).clone();
        row.key = owncord_client::types::MessageKey::Server(MessageId::new(900 + rev).unwrap());
        row.content = Arc::from(text);
        row.rich = owncord_client::types::rich_of(text);
        row.edited_at = edited.then(|| Arc::from("2026-12-22T10:00:00Z"));
        append(&models, vcx, u64::try_from(rev).unwrap(), Arc::new(row));
        vcx.run_until_parked();
    };
    let many = "\u{1F602}".repeat(28);
    for text in ["\u{1F602} ok", &many, ":nosuch:"] {
        send(&mut vcx, text, false);
        assert!(vcx.debug_bounds("jumbo").is_none(), "{text}");
    }
    send(&mut vcx, "\u{1F602} :wave:", false);
    let plain = bounds(&mut vcx, "jumbo").size.height;
    assert!(plain > px(48.), "{plain:?}");
    assert!(drawn_soon(&mut vcx, "emoji-layer"));
    send(&mut vcx, "\u{1F602}", true);
    let edited = bounds(&mut vcx, "jumbo").size.height;
    assert_eq!(edited, plain, "the mark is not in the large line");
    vcx.update(|_, cx| Tokio::shutdown(cx, std::time::Duration::from_secs(1)));
}

/// The picker lists the server's emoji under "Server" and finds them by
/// shortcode; a pick reacts with `:shortcode:` and leads the quick
/// reactions, but only while the server has that emoji.
#[gpui::test]
fn the_picker_offers_server_emoji_and_forgets_removed_ones(cx: &mut TestAppContext) {
    use owncord_client::types::ReactionAction::Add;
    let (shell, sent, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    set_emoji(&models, &mut vcx, 2, &[(3, "blob"), (4, "wave")]);
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-react-9");
    let picker = vcx
        .read_entity(&shell, |s, _| s.reaction_picker().cloned())
        .unwrap();
    assert_eq!(vcx.read_entity(&picker, |p, _| p.headings())[0], "server");
    let shown = vcx.read_entity(&picker, |p, _| p.shown());
    assert_eq!((&*shown[0], &*shown[1]), (":blob:", ":wave:"));
    vcx.simulate_input("wav");
    vcx.run_until_parked();
    assert_eq!(&*vcx.read_entity(&picker, |p, _| p.shown())[0], ":wave:");
    click(&mut vcx, "emoji-0");
    assert_eq!(
        *sent.actions.borrow(),
        [(ch(fixtures::GENERAL), row_id(9), react(":wave:", Add))]
    );
    hover(&mut vcx, "message-row-7");
    click(&mut vcx, "hover-quick-0-7");
    assert_eq!(sent.actions.borrow()[1].2, react(":wave:", Add));

    set_emoji(&models, &mut vcx, 3, &[(3, "blob")]);
    hover(&mut vcx, "message-row-7");
    click(&mut vcx, "hover-quick-0-7");
    assert_eq!(
        sent.actions.borrow()[2].2,
        react("\u{1F44D}", Add),
        "the default"
    );
    hover(&mut vcx, "message-row-9");
    click(&mut vcx, "hover-react-9");
    let picker = vcx
        .read_entity(&shell, |s, _| s.reaction_picker().cloned())
        .unwrap();
    assert_eq!(
        vcx.read_entity(&picker, |p, _| p.headings())[0],
        "server",
        "no Recent row for an emoji the server dropped"
    );
}

/// `:` lists the server's emoji before the Unicode ones; a pick puts its
/// shortcode in.
#[gpui::test]
fn the_colon_list_puts_server_emoji_first(cx: &mut TestAppContext) {
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    set_emoji(&models, &mut vcx, 2, &[(4, "wavey")]);
    vcx.simulate_input(":wave");
    vcx.run_until_parked();
    let list = rows(&shell, &mut vcx).unwrap();
    assert_eq!(list[0], ":wavey:");
    assert!(list.len() > 1, "then the Unicode ones");
    vcx.simulate_keystrokes("tab");
    vcx.run_until_parked();
    assert_eq!(composer_text(&shell, &mut vcx), ":wavey: ");
}
