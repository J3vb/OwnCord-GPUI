// Modified for OwnCord-GPUI (see patches/README.md): a file of ours.
//! Contents too large for one X11 request are handed over in pieces (ICCCM 2.7.2,
//! `INCR`): the next one is written each time the program takes the last.

use std::time::{Duration, Instant};

use x11rb::{
    connection::{Connection as _, RequestConnection},
    errors::ConnectionError,
    protocol::xproto::{
        Atom, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, PropMode, Window,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

/// The most bytes written at once.
const MOST_AT_ONCE: usize = 1024 * 1024;
/// How long a program may leave a piece before its transfer is forgotten.
const IDLE: Duration = Duration::from_secs(30);
/// Most transfers kept; past it the oldest goes.
const MOST_TRANSFERS: usize = 8;

/// The bytes one request can carry to a property.
pub(super) fn piece(conn: &RustConnection) -> usize {
    conn.maximum_request_bytes()
        .saturating_sub(64)
        .min(MOST_AT_ONCE)
}

struct Transfer {
    requestor: Window,
    property: Atom,
    target: Atom,
    bytes: Vec<u8>,
    sent: usize,
    moved: Instant,
}

/// The transfers under way.
#[derive(Default)]
pub(super) struct Transfers(Vec<Transfer>);

impl Transfers {
    /// A program that asks again with `property` has given up what was coming
    /// there; so has one that left its piece too long.
    pub(super) fn forget(&mut self, requestor: Window, property: Atom) {
        self.0.retain(|t| {
            (t.requestor, t.property) != (requestor, property) && t.moved.elapsed() < IDLE
        });
    }

    /// Says in `property` of `requestor` that `bytes` follow in pieces.
    pub(super) fn start(
        &mut self,
        conn: &RustConnection,
        incr: Atom,
        (requestor, property, target): (Window, Atom, Atom),
        bytes: &[u8],
    ) -> Result<(), ConnectionError> {
        let watch = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        conn.change_window_attributes(requestor, &watch)?;
        let size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        conn.change_property32(PropMode::REPLACE, requestor, property, incr, &[size])?;
        if self.0.len() >= MOST_TRANSFERS {
            self.0.remove(0);
        }
        self.0.push(Transfer {
            requestor,
            property,
            target,
            bytes: bytes.to_vec(),
            sent: 0,
            moved: Instant::now(),
        });
        Ok(())
    }

    /// The program took what was in `property`: writes the next piece, the empty
    /// one that ends the transfer last. True when the end was written.
    pub(super) fn taken(
        &mut self,
        conn: &RustConnection,
        requestor: Window,
        property: Atom,
    ) -> Result<bool, ConnectionError> {
        let Some(at) = self.0.iter().position(|t| {
            (t.requestor, t.property) == (requestor, property) && t.moved.elapsed() < IDLE
        }) else {
            return Ok(false);
        };
        let t = &mut self.0[at];
        let end = t.bytes.len().min(t.sent + piece(conn));
        let next = &t.bytes[t.sent..end];
        let last = next.is_empty();
        conn.change_property8(PropMode::REPLACE, requestor, property, t.target, next)?;
        t.sent = end;
        t.moved = Instant::now();
        if last {
            self.0.remove(at);
            if !self.0.iter().any(|t| t.requestor == requestor) {
                let quiet = ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT);
                conn.change_window_attributes(requestor, &quiet)?;
            }
        }
        conn.flush()?;
        Ok(last)
    }
}
