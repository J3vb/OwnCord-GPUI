//! GIFs and a channel's media window.

use owncord_transport::RestCalls;
use serde_json::json;

use crate::harness::raw::RawClient;
use crate::harness::{Server, password_sign_in};

/// The GIF calls against the real server: one without a provider key says
/// so, and saved GIFs are listed newest first until they are taken out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn gifs() {
    use owncord_client::gifs::{Gif, GifError, Gifs, GifsApi};

    let server = Server::start().await;
    server.seed().await;
    let t = server.transport(server.port).await;
    let token = password_sign_in(&t, "alice").await;
    let gifs = Gifs::new(RestCalls::new(t.clone(), token));

    for (query, pos) in [("", None), ("a&b=c #é", Some("x=/1".to_owned()))] {
        assert_eq!(
            gifs.page(query.into(), pos).await.unwrap_err(),
            GifError::Disabled
        );
    }
    let gif = |name: &str| {
        let url = format!("https://static.klipy.com/a&b/{name}.gif?x=1");
        let preview = format!("https://static.klipy.com/{name}-small.gif");
        Gif::new(&url, &preview, name).unwrap()
    };
    let (cat, dog) = (gif("cat"), gif("dog"));
    assert!(gifs.favorites().await.unwrap().is_empty());
    for saved in [&cat, &dog, &cat] {
        gifs.save(saved.clone()).await.unwrap();
    }
    assert_eq!(gifs.favorites().await.unwrap(), [dog.clone(), cat.clone()]);
    gifs.unsave(std::sync::Arc::clone(&dog.url)).await.unwrap();
    gifs.unsave(dog.url).await.unwrap();
    assert_eq!(gifs.favorites().await.unwrap(), [cat]);
}

/// The media window (UI-98): a channel's files by kind, name, sender, order
/// and month, a page at a time, against the server's answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs the pinned OwnCord server: scripts/realserver.sh test"]
async fn channel_media() {
    use owncord_client::channel_media::{
        ChannelMedia, ChannelMediaPage, MediaError, MediaKind, MediaOrder, MediaQuery,
    };

    let server = Server::start().await;
    let seeded = server.seed().await;
    let t = server.transport(server.port).await;
    let token = password_sign_in(&t, "alice").await;
    let media = ChannelMedia::new(RestCalls::new(t.clone(), token.clone()));
    let general = seeded.general;

    let query = MediaQuery::default();
    let page = media.page(general, &query).await.unwrap();
    assert!(page.items.is_empty());
    assert_eq!(page.next_cursor, "");

    let mut alice = RawClient::connect(&t, "alice").await;
    let png = owncord_client::images::encode_png(2, 2, &[90; 16]).unwrap();
    let mut pictures = Vec::new();
    for n in 0..3 {
        let name = format!("cat & dog {n}.png");
        let id = alice.upload(&name, "image/png", &png).await;
        alice
            .say(general.get(), "look", json!({"attachments": [id.clone()]}))
            .await;
        pictures.push(id);
    }
    let tone = alice.upload("tone.wav", "audio/wav", &silent_wav()).await;
    alice
        .say(general.get(), "listen", json!({"attachments": [tone]}))
        .await;

    let ids = |page: &ChannelMediaPage| -> Vec<String> {
        (page.items.iter())
            .map(|i| i.attachment.id.to_string())
            .collect()
    };
    let first = media.page(general, &query).await.unwrap();
    pictures.reverse();
    assert_eq!(ids(&first), pictures, "newest first, and no sound");
    // A cursor of the server, from a shorter page than the client asks for.
    let path = format!("/api/v1/channels/{general}/media?kind=media&order=newest&limit=1");
    let short = t.get(&path, Some(&token), None).await.unwrap();
    let short: serde_json::Value = serde_json::from_slice(&short).unwrap();
    let next = MediaQuery {
        cursor: Some(short["next_cursor"].as_str().unwrap().into()),
        ..query.clone()
    };
    let rest = media.page(general, &next).await.unwrap();
    assert_eq!(ids(&rest), pictures[1..]);
    assert_eq!(rest.next_cursor, "");

    let me = first.items[0].user.id;
    let one = MediaQuery {
        name: "& DOG 2.".into(),
        from: Some(me),
        order: MediaOrder::Oldest,
        tz: "Europe/Brussels".into(),
        ..MediaQuery::default()
    };
    assert_eq!(media.page(general, &one).await.unwrap().items.len(), 1);
    let files = MediaQuery {
        kind: MediaKind::Files,
        ..MediaQuery::default()
    };
    let sounds = media.page(general, &files).await.unwrap();
    assert_eq!(sounds.items.len(), 1);
    assert_eq!(&*sounds.items[0].attachment.filename, "tone.wav");

    let months = media.months(general, &query).await.unwrap().months;
    let count: u64 = months.iter().map(|m| m.count).sum();
    assert_eq!(count, 3);
    let jump = MediaQuery {
        month: Some(months[0].month.clone()),
        ..query.clone()
    };
    assert!(!media.page(general, &jump).await.unwrap().items.is_empty());

    let nowhere = owncord_client::types::ChannelId::new(999_999).unwrap();
    assert_eq!(media.page(nowhere, &query).await.unwrap_err(), MediaError);
}

/// A WAV file of eight silent samples.
pub(crate) fn silent_wav() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(b"RIFF");
    b.extend(44_u32.to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16_u32.to_le_bytes());
    b.extend(1_u16.to_le_bytes());
    b.extend(1_u16.to_le_bytes());
    b.extend(8_000_u32.to_le_bytes());
    b.extend(8_000_u32.to_le_bytes());
    b.extend(1_u16.to_le_bytes());
    b.extend(8_u16.to_le_bytes());
    b.extend(b"data");
    b.extend(8_u32.to_le_bytes());
    b.extend([128_u8; 8]);
    b
}
