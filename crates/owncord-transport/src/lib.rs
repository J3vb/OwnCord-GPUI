//! `owncord-transport` (L1).
//!
//! Owns: Every network connection: `ServerAddr`, the rustls `CryptoProvider`
//! install, the TOFU pin verifier and `PendingCert`, the connection factory
//! (REST with byte caps, split WebSocket reader/writer, file streams, image
//! fetch with origin checks, the process-global LiveKit WS/HTTP clients), the
//! external-content broker client and the update-manifest client. The only
//! crate that opens connections (TLS-1).
//!
//! Never: No domain logic, no UI, no disk writes (pin persistence goes through
//! an injected sink).
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

// Layer edges from docs/architecture.md section 2.4, declared ahead of use
// so the layering compiles from day one; step 1 replaces these with real
// imports. `cargo xtask check-deps` keeps the edges inside the table.
use owncord_proto as _;
