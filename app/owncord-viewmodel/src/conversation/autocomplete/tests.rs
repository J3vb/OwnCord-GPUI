use super::*;
use crate::people::members::Member;
use owncord_client::types::{ChannelKind, NotificationLevel, PresenceRow, UserStatus};

fn uid(n: i64) -> UserId {
    UserId::new(n).unwrap()
}

fn rid(n: i64) -> RoleId {
    RoleId::new(n).unwrap()
}

fn member(id: i64, username: &str, display: Option<&str>) -> Member {
    let row = Arc::new(MemberRow::new(uid(id), username).with_display_name(display));
    Member::new(&row, Arc::new(PresenceRow::new(UserStatus::Offline)))
}

fn role(id: i64, name: &str, permissions: u64, mentionable: bool) -> Arc<RoleRow> {
    let mut r = RoleRow::new(rid(id), name, id);
    r.permissions = permissions;
    r.mentionable = mentionable;
    Arc::new(r)
}

fn none(_: &str) -> bool {
    false
}

#[test]
fn tokens_open_only_at_the_boundaries_the_server_reads() {
    let t = active_token("hi @al", none).unwrap();
    assert_eq!(
        (t.trigger, t.query.as_str(), t.start),
        (Trigger::Mention, "al", 3)
    );
    assert!(active_token("mail@dom", none).is_none());
    assert_eq!(active_token("@", none).unwrap().query, "");
    // A spaced name counts only while it still finds someone.
    assert!(active_token("@bob how are", none).is_none());
    let t = active_token("@John D", |q| q == "John D").unwrap();
    assert_eq!(t.query, "John D");

    let t = active_token("see #gen", none).unwrap();
    assert_eq!(
        (t.trigger, t.query.as_str(), t.start),
        (Trigger::Channel, "gen", 4)
    );
    assert!(active_token("C#", none).is_none());
    assert!(active_token("issue#12", none).is_none());
    assert!(active_token("# heading", none).is_none());

    let t = active_token("nice :th", none).unwrap();
    assert_eq!(
        (t.trigger, t.query.as_str(), t.start),
        (Trigger::Emoji, "th", 5)
    );
    assert!(active_token(":t", none).is_none(), "one character is prose");
    assert!(active_token("at 10:30", none).is_none());
    assert!(active_token("http://x", none).is_none());
    assert!(active_token("é @ü", none).is_some_and(|t| t.start == 3));
}

#[test]
fn mentions_rank_broadcasts_then_prefix_then_substring_with_recent_authors_first() {
    let members = [
        member(1, "me", None),
        member(2, "alice", None),
        member(3, "albert", None),
        member(4, "bob", Some("Alfred")),
        member(5, "kalani", None),
    ];
    let roles = [
        role(10, "Admins", Right::MENTION_EVERYONE.bits(), false),
        role(11, "alpha-team", 0, true),
        role(12, "hidden", 0, false),
        role(13, "here", 0, true),
    ];
    let recent = [uid(1), uid(4), uid(3), uid(4)];
    let mut src = MentionSource {
        members: &members,
        roles: &roles,
        my_roles: &[],
        recent_authors: &recent,
        me: Some(uid(1)),
    };
    let tokens = |src: &MentionSource<'_>, q: &str| -> Vec<String> {
        mention_suggestions(q, src)
            .iter()
            .map(|s| s.token().to_owned())
            .collect()
    };
    // Bob (shown as Alfred) spoke last, then Albert; Alice never did;
    // Kalani matches inside the name only. No broadcast without the bit,
    // and only the mentionable role.
    assert_eq!(
        tokens(&src, "Al"),
        vec!["bob", "albert", "alice", "kalani", "alpha-team"]
    );
    // With the bit: broadcasts first and every role but one named like a
    // broadcast.
    let mine = [rid(10)];
    src.my_roles = &mine;
    assert_eq!(tokens(&src, "h"), vec!["here", "hidden", "alpha-team"]);
    assert_eq!(&tokens(&src, "")[..2], &["everyone", "here"]);
    // The viewer keeps an alphabetical place.
    assert_eq!(
        tokens(&src, "")[2..7].to_vec(),
        vec!["bob", "albert", "alice", "kalani", "me"]
    );
}

#[test]
fn channels_skip_unlinkable_and_repeated_names_and_keep_sidebar_order() {
    let ch = |id: i64, name: &str, position: i64| {
        Arc::new(ChannelRow {
            id: ChannelId::new(id).unwrap(),
            name: Arc::from(name),
            kind: ChannelKind::Text,
            category_id: None,
            category: None,
            category_position: 0,
            position,
            topic: None,
            can_send: None,
            can_attach: None,
            can_bypass_slow_mode: None,
            slow_mode: 0,
            text_chat: None,
            can_delete_others: None,
            can_pin: None,
            can_react: None,
            voice: owncord_client::types::VoiceRules::default(),
            nsfw: false,
            nsfw_acknowledged: false,
            private: false,
            notification_default: NotificationLevel::Unset,
            forum: None,
        })
    };
    let channels = [
        ch(1, "general", 2),
        ch(2, "gaming", 1),
        ch(3, "General", 0),
        ch(4, "big plans", 3),
        ch(5, "lounge-g", 4),
    ];
    let ids: Vec<i64> = channel_suggestions("g", &channels)
        .iter()
        .map(|c| c.get())
        .collect();
    assert_eq!(ids, vec![2, 1, 5]);
}

#[test]
fn emoji_list_custom_first_then_unicode_by_how_well_the_name_fits() {
    let custom: Vec<Arc<str>> = vec![Arc::from("thonk"), Arc::from("party_th")];
    let catalog = [
        CatalogEmoji {
            ch: "👍",
            names: &["thumbs_up", "+1"],
            keywords: &["thumbs_up", "+1", "hand", "yes"],
        },
        CatalogEmoji {
            ch: "🤔",
            names: &["thinking"],
            keywords: &["thinking", "hmm"],
        },
        CatalogEmoji {
            ch: "🧵",
            names: &["thread"],
            keywords: &["thread", "sewing"],
        },
    ];
    let got = emoji_suggestions("th", &custom, &catalog);
    assert_eq!(got[0], EmojiSuggestion::Custom(Arc::from("thonk")));
    assert_eq!(got[1], EmojiSuggestion::Custom(Arc::from("party_th")));
    assert_eq!(got.len(), 5);
    let got = emoji_suggestions("thumbsup", &custom, &catalog);
    assert_eq!(
        got,
        vec![EmojiSuggestion::Unicode {
            ch: Arc::from("👍"),
            name: Arc::from("thumbs_up"),
        }]
    );
    assert!(emoji_suggestions("t", &custom, &catalog).is_empty());
}

fn pick(text: &str, token: &str) -> PickedMention {
    PickedMention {
        text: text.to_owned(),
        token: token.to_owned(),
    }
}

#[test]
fn a_pick_names_its_id_token() {
    let user = MentionSuggestion::User {
        id: uid(7),
        token: Arc::from("alice"),
        label: Arc::from("Alice"),
        role: Arc::from(""),
    };
    assert_eq!(PickedMention::of(&user), Some(pick("@alice", "<@7>")));
    let role = MentionSuggestion::Role {
        id: rid(3),
        name: Arc::from("Night Owls"),
    };
    assert_eq!(PickedMention::of(&role), Some(pick("@Night Owls", "<@&3>")));
    assert_eq!(PickedMention::of(&MentionSuggestion::Everyone), None);
}

#[test]
fn whole_picked_spans_become_tokens() {
    let picks = [pick("@alice", "<@7>"), pick("@Night Owls", "<@&3>")];
    assert_eq!(
        apply_picked_mentions("hi @alice and @Night Owls!", &picks),
        "hi <@7> and <@&3>!"
    );
    // Edited, glued or carried on: left as typed.
    assert_eq!(
        apply_picked_mentions("@alicia mail@alice @alice_b @alice.x @alice.", &picks),
        "@alicia mail@alice @alice_b @alice.x <@7>."
    );
    assert_eq!(apply_picked_mentions("@alice-", &picks), "<@7>-");
}

#[test]
fn a_spelling_two_picks_share_stays_text() {
    let picks = [
        pick("@sam", "<@1>"),
        pick("@sam", "<@2>"),
        pick("@sam", "<@1>"),
    ];
    assert_eq!(apply_picked_mentions("hey @sam", &picks), "hey @sam");
    let same = [pick("@sam", "<@1>"), pick("@sam", "<@1>")];
    assert_eq!(apply_picked_mentions("hey @sam", &same), "hey <@1>");
}

#[test]
fn stored_tokens_read_as_names_and_turn_back() {
    let name = |token: &str| match token {
        "<@7>" => Some("Alice B".to_owned()),
        "<@8>" | "<@9>" => Some("Sam".to_owned()),
        "<@&3>" => Some("Night Owls".to_owned()),
        _ => None,
    };
    let text = "hi <@7> and <@&3>, not <@55>, <@ or <@x>";
    let (shown, picks) = readable_mentions(text, name);
    assert_eq!(shown, "hi @Alice B and @Night Owls, not <@55>, <@ or <@x>");
    assert_eq!(apply_picked_mentions(&shown, &picks), text);
    // Two people with one name, a name glued to a word, and a name typed
    // as text beside the mention: none can be told apart again.
    for text in ["<@8> <@9>", "<@7>s", "@Sam <@8>"] {
        assert_eq!(readable_mentions(text, name), (text.to_owned(), vec![]));
    }
}

#[test]
fn a_command_is_all_the_box_holds() {
    let query = |text: &str, caret: usize| {
        command_token(text, text.split_at(caret).0).map(|t| (t.query, t.start))
    };
    assert_eq!(query("/", 1), Some((String::new(), 0)));
    assert_eq!(query("/Sh", 3), Some(("Sh".into(), 0)));
    assert_eq!(query("/sh", 2), None, "the caret is inside it");
    for text in ["", "sh", " /sh", "/sh ", "/sh.", "/home/me", "//"] {
        assert_eq!(query(text, text.len()), None, "{text}");
    }
}
