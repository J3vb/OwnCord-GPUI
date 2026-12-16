//! `owncord-proto` (L0).
//!
//! Owns: Wire types for the OwnCord protocol: `PROTOCOL_EPOCH`, message type
//! enums and error codes generated from OwnCord's `protocol/schema.json`, id
//! newtypes, hand-written payload structs, the `Envelope` with a borrowed raw
//! payload, and vendored fixtures.
//!
//! Never: No I/O, no async, no logging of payloads.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.
