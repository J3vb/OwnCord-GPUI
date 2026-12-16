//! `owncord-crypto` (L0).
//!
//! Owns: Voice E2EE primitives: ECDSA P-256 identity (P1363 signatures), ECDH
//! P-256 with a reusable per-join key, HKDF, AES-256-GCM offer wrap v1..v3,
//! safety numbers, identity pin sets, sealing of local files, `Secret<T>` re-
//! exports.
//!
//! Never: No network, no keychain access, no LiveKit types.
//!
//! Layer rules: `docs/architecture.md` section 2.3 and 2.4.

// Layer edges from docs/architecture.md section 2.4, declared ahead of use
// so the layering compiles from day one; step 1 replaces these with real
// imports. `cargo xtask check-deps` keeps the edges inside the table.
use owncord_proto as _;
