//! `owncord-testserver` (dev).
//!
//! Owns: The scripted fake server used by session and integration tests, and
//! the same server over real TLS on loopback.
//!
//! Never: Never a normal dependency of a production crate (dev-dependencies
//! only).
//!
//! Layer rules: `docs/architecture/02-crates.md` section 2.3 and 2.4.
//!
//! The fake server ([`FakeServer`]) is reachable two ways: in memory
//! ([`MemConnector`]) for tests under paused tokio time, and over local TLS
//! with an rcgen certificate ([`TlsFake`]) for the real transport path.

pub mod clock;
pub mod mem;
pub mod same;
pub mod server;
pub mod shape;
mod tls_fake;

pub use clock::ManualClock;
pub use mem::{MemConnector, MemFrame, MemServerEnd};
pub use owncord_transport::test_support::{TcpRelay, pending_cert};
pub use server::{
    AROUND_PAGE, FakeSearch, FakeServer, HISTORY_PAGE, MOVED, Script, ServerConn, UploadFault,
    VirtualDevice,
};
pub use shape::Shapes;
pub use tls_fake::{FakeError, TlsFake};
