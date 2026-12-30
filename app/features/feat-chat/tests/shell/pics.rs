//! A server and sites that serve pictures, and a message with pictures.

use super::*;

/// A 1 x 1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// A 1 x 1 GIF of two frames that show for a second each.
fn moving_gif() -> Vec<u8> {
    let mut b = b"GIF89a".to_vec();
    b.extend([1, 0, 1, 0, 0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
    for code in [0x44, 0x4c] {
        b.extend([0x21, 0xf9, 4, 0, 100, 0, 0, 0]);
        b.extend([0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, code, 1, 0]);
    }
    b.push(0x3b);
    b
}

/// A server that serves every picture as [`PNG`], failing each fetch from
/// the `fail_from`-th on (0: never), and sites that serve a 64 x 48 one.
#[derive(Default)]
pub(super) struct Pics {
    pub(super) fetches: std::sync::atomic::AtomicUsize,
    pub(super) fail_from: std::sync::atomic::AtomicUsize,
    /// The paths asked for, in order.
    pub(super) paths: std::sync::Mutex<Vec<String>>,
    /// Serve [`moving_gif`] in place of [`PNG`].
    pub(super) gif: std::sync::atomic::AtomicBool,
    /// Serve a large photo in place of [`PNG`].
    pub(super) big: std::sync::atomic::AtomicBool,
    /// Serve bytes that are no picture in place of [`PNG`].
    pub(super) broken: std::sync::atomic::AtomicBool,
    /// Stickers answer 404.
    pub(super) no_stickers: std::sync::atomic::AtomicBool,
    /// Pictures of other sites may load.
    pub(super) outside: std::sync::atomic::AtomicBool,
}

impl Pics {
    pub(super) fn fetched(&self) -> usize {
        self.fetches.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl owncord_client::images::MediaFetch for Pics {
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
        use std::sync::atomic::Ordering;
        self.paths.lock().unwrap().push(path.clone());
        let n = self.fetches.fetch_add(1, Ordering::SeqCst) + 1;
        let from = self.fail_from.load(Ordering::SeqCst);
        let fail = from != 0 && n >= from;
        let bytes = if self.big.load(Ordering::SeqCst) {
            owncord_client::images::encode_png(2500, 1800, &vec![128; 2500 * 1800 * 4]).unwrap()
        } else if self.gif.load(Ordering::SeqCst) {
            moving_gif()
        } else if self.broken.load(Ordering::SeqCst) {
            b"not a picture".to_vec()
        } else {
            PNG.to_vec()
        };
        // The server says so of a still only.
        let animated = self.gif.load(Ordering::SeqCst) && path.contains("/thumb");
        let gone = path.starts_with("/api/v1/stickers/") && self.no_stickers.load(Ordering::SeqCst);
        Box::pin(async move {
            if gone {
                return Err(owncord_client::images::TransportError::Http {
                    status: 404,
                    api_code: None,
                });
            }
            if fail {
                return Err(owncord_client::images::TransportError::Closed);
            }
            Ok(owncord_client::images::MediaReply {
                bytes,
                content_type: None,
                animated,
            })
        })
    }

    fn external_allowed(&self, session: SessionId, _: &str) -> bool {
        assert_eq!(session, super::session());
        self.outside.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn external(
        &self,
        session: SessionId,
        _: Arc<str>,
    ) -> owncord_client::images::BoxFuture<
        '_,
        Result<Arc<Vec<u8>>, owncord_client::images::ExternalFailure>,
    > {
        assert_eq!(session, super::session());
        let png = owncord_client::images::encode_png(64, 48, &[128; 64 * 48 * 4]).unwrap();
        Box::pin(async move { Ok(Arc::new(png)) })
    }
}

/// A picture `{id}.png`, or the file `id` names when it has an ending.
pub(super) fn picture(id: &str) -> owncord_client::types::Attachment {
    let mime = match id.rsplit_once('.') {
        Some((_, "mp4")) => "video/mp4",
        Some((_, "heic")) => "image/heic",
        Some((_, "rs")) => "text/plain; charset=utf-8",
        Some(_) => "application/zip",
        None => "image/png",
    };
    owncord_client::types::Attachment {
        id: id.replace('.', "-"),
        filename: if id.contains('.') {
            id.into()
        } else {
            format!("{id}.png")
        },
        size: 2_400_000,
        mime_type: Some(mime.into()),
        url: None,
        width: Some(4032),
        height: Some(3024),
        duration_ms: None,
        waveform: None,
    }
}

/// Opens the shell with the [`Pics`] fake behind the image store and row
/// 12 holding `text` and the pictures `ids`; content from other sites
/// loads automatically on the server.
pub(super) fn with_pictures(
    cx: &mut TestAppContext,
    text: &str,
    ids: &[&str],
    fail_from: usize,
) -> (
    Entity<ServerShell>,
    VisualTestContext,
    Entity<ViewModels>,
    Arc<Pics>,
    Arc<owncord_client::types::MessageRow>,
) {
    use owncord_bridge::{RuntimeSlot, Tokio};
    use owncord_client::types::{DeltaGroup, DeltaKind, Rev};

    let pics = Arc::new(Pics::default());
    pics.fail_from
        .store(fail_from, std::sync::atomic::Ordering::SeqCst);
    // A picture named "gif…" makes the server serve one.
    let gif = ids.iter().any(|id| id.starts_with("gif"));
    pics.gif.store(gif, std::sync::atomic::Ordering::SeqCst);
    let big = ids.iter().any(|id| id.starts_with("big"));
    pics.big.store(big, std::sync::atomic::Ordering::SeqCst);
    let broken = ids.iter().any(|id| id.starts_with("broken"));
    pics.broken
        .store(broken, std::sync::atomic::Ordering::SeqCst);
    let fetch = Arc::clone(&pics) as Arc<dyn owncord_client::images::MediaFetch>;
    cx.executor().allow_parking();
    cx.update(|cx| {
        Tokio::init(cx, RuntimeSlot::build().unwrap());
        owncord_services::init_pictures(fetch, cx);
    });
    let (shell, _, mut vcx, models) = open_with_models(cx, size(px(1280.), px(720.)));
    let profiles = Arc::new(owncord_client::ProfileStore::new(None));
    profiles
        .remember("chat.example:8443", "chat.example:8443", "me", None, 0)
        .unwrap();
    profiles
        .set_external_content(
            "chat.example:8443",
            Some(owncord_client::ExternalChoice::Auto),
        )
        .unwrap();
    vcx.update(|_, cx| {
        owncord_services::init_external_content(owncord_client::Consent::over(profiles), cx)
    });
    let mut texts = vec!["hello"; 12];
    texts.push(text);
    let rows = fixtures::messages_with(fixtures::GENERAL, &texts);
    let mut row = (*rows[12]).clone();
    row.attachments = Arc::from(ids.iter().map(|id| picture(id)).collect::<Vec<_>>());
    let row = Arc::new(row);
    vcx.update(|_, cx| {
        models.update(cx, |m, cx| {
            m.apply_group(
                DeltaGroup::new(
                    session(),
                    Rev(2),
                    vec![DeltaKind::MessagesAppended {
                        window: WindowKey(ch(fixtures::GENERAL)),
                        rows: vec![Arc::clone(&row)],
                    }],
                ),
                cx,
            );
        });
    });
    vcx.run_until_parked();
    (shell, vcx, models, pics, row)
}
