//! The scanner opened by a view that waits for one kind of sign-in code.

use gpui::{Context, Entity, Subscription, WeakEntity, Window};
use owncord_client::device_codes::scan::{self, Scanned, ScannedCode};
use owncord_client::types::VideoViews;

use super::scanner::{Scan, Scanner, open_scanner};
use crate::Key;
use crate::overlay::OverlayHost;

/// What the view that opens the scanner waits for.
pub struct ScanFor<V> {
    /// The code, when this is the kind it wants.
    pub code: fn(Scanned) -> Option<ScannedCode>,
    /// What the scanner says about the other kind.
    pub other_kind: Key,
    /// The code came, or the user closed the scanner and there is none. The
    /// view closes the scanner here.
    pub done: fn(&mut V, Option<ScannedCode>, &mut Window, &mut Context<V>),
}

/// The scanner over a view. Whatever closes its layer lets it go.
pub struct OpenScanner {
    scanner: WeakEntity<Scanner>,
    _said: Subscription,
}

impl OpenScanner {
    /// Opens it on `host`.
    pub fn new<V: 'static>(
        views: &VideoViews,
        host: &Entity<OverlayHost>,
        wanted: ScanFor<V>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let scanner = open_scanner(views, host, window, cx);
        let said = cx.subscribe_in(&scanner, window, move |view, scanner, said, window, cx| {
            let wrong = match said {
                Scan::Closed => return (wanted.done)(view, None, window, cx),
                Scan::Read(text) => match scan::read(text) {
                    Scanned::Newer => Key::ScanNewer,
                    Scanned::Other => Key::ScanOther,
                    code => match (wanted.code)(code) {
                        Some(code) => return (wanted.done)(view, Some(code), window, cx),
                        None => wanted.other_kind,
                    },
                },
            };
            scanner.update(cx, |s, cx| s.wrong(wrong, cx));
        });
        Self {
            scanner: scanner.downgrade(),
            _said: said,
        }
    }

    /// The scanner, while it is open.
    pub fn scanner(&self) -> Option<Entity<Scanner>> {
        self.scanner.upgrade()
    }

    /// Takes it off `host`.
    pub fn close<V: 'static>(
        self,
        host: &Entity<OverlayHost>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) {
        if let Some(scanner) = self.scanner() {
            let id = scanner.entity_id();
            host.update(cx, |host, cx| host.close(id, window, cx));
        }
        cx.notify();
    }
}
