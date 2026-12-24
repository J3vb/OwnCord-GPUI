# 6. Error model

## 6.1 Types per layer

Each crate has its own `thiserror` enum; errors are typed until the UI turns
them into text. No `String` errors across crate boundaries; no `anyhow` outside
`xtask` and tests.

| Layer | Errors | Where |
| --- | --- | --- |
| proto | `DecodeError` (no payload content) | `crates/owncord-proto/src/error.rs` |
| text | none (parsers are total: bad input becomes plain text) | |
| crypto | `CryptoError` | `crates/owncord-crypto/src/error.rs` |
| transport | `TransportError` | `crates/owncord-transport/src/error.rs` |
| persist | `PersistError` | `crates/owncord-persist/src/error.rs` |
| platform | `PlatformError` (the keychain's) | `crates/owncord-platform/src/keychain.rs` |
| core | `SessionError`, `ApiError` | `crates/owncord-core/src/error.rs` |
| voice-api | `VoiceError` | `crates/owncord-voice-api/src/types.rs` |
| client | `ClientError`, `DmError`, `PrivacyError`, `ProfileEditError`, ... | `crates/owncord-client/src/error.rs` |

`PinRejected` comes from the verifier as a typed rustls error that the
transport finds by walking `Error::source()`; there is no shared "last
handshake" state.

## 6.2 What reaches the user

- The UI turns a typed error into words from its text tables; a server's error
  code goes through `refusal()` (section 5.6). Raw server strings are shown only
  after sanitising (control and bidi characters removed, length capped) and
  only where the protocol defines them as user text (ban reasons, notices).
- Certificate, auth, epoch and ban outcomes have dedicated screens, not toasts.

## 6.3 Retry policy

| Operation | Retry |
| --- | --- |
| WS session | Automatic (section 4.5); never on terminal reasons |
| Idempotent GET | Up to 3 attempts, jittered backoff, on network errors, 5xx and 429 (honour `Retry-After`) |
| Non-idempotent REST | Never automatic; the user retries |
| Chat send and other `client_message_id` creates | One transport re-send per reconnect with the same id, three at most (4.6); otherwise user Retry with the same id |
| Uploads | User-resumed; 30 s stall guard |
| Image fetch | Negative cache 30 s with backoff; never per frame |
| Voice join | On user action, once for a held call the server dropped while the socket was away or restarting, and for a lost media room of a held call up to 5 min (9.2) |
| Voice token | Every 4 min during a call, and soon after a resumed socket; asked again after 61 s without an answer (9.2) |
| Keychain calls | 10 s timeout; read-back after write; no loop |

## 6.4 Panics

- Production code does not panic by policy (section 1). Release profile:
  `overflow-checks = true`, `panic = "unwind"` (needed to contain decoder
  panics with `catch_unwind` at the image pool boundary).
- The panic hook (installed first in `main`) records thread, location, message
  and backtrace to the crash log, flushes, then defers to the default hook.
  Secrets are `Secret<T>`, so a panic message cannot contain one.
- A panic in a tokio task surfaces as `JoinError`; its owner treats it as a
  failure of that subsystem (session reconnects, voice leaves with an error).
  A panic on the GPUI thread ends the process with a crash record.
- Native crashes: a signal-safe one-line record (Linux) and an unhandled
  exception filter (Windows); no full memory dumps.
