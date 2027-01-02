# 7. Security architecture

Requirements with stable IDs; PRs and tests cite them.

## 7.1 Transport and pinning

- **TLS-1** One connection factory: every connection (REST, WS, downloads,
  uploads, images, LiveKit signalling and its HTTP, update metadata, external
  content) is built by `owncord-transport`. The one other way out is YouTube's
  player, which fetches its video itself (D-456); it never talks to an OwnCord
  server. Section 2.4 names the checks.
- **TLS-2** First-use and changed certificates fail inside the handshake; no
  application byte reaches an unconfirmed server.
- **TLS-3** Pin = SHA-256 of the leaf DER, lowercase colon-hex; key from the
  shared `owncord-parse` normalisation (port, case, IPv6 brackets).
- **TLS-4** Only the user's confirmation of a certificate the client observed,
  the public-CA renewal rule for DNS names (never IP hosts), or an invite link
  the user opened or pasted that names the certificate of a server without a
  pin (D-488), writes a pin. Deciding never writes.
- **TLS-5** The confirmation API takes an opaque `PendingCert` from the failed
  handshake. First use shows host and full fingerprint; a change shows old and
  new, uses warning styling, defaults to Cancel and needs a deliberate second
  action.
- **TLS-6** TLS 1.2/1.3 with rustls safe defaults; one `CryptoProvider`
  (aws-lc-rs) installed once; no OpenSSL or native-tls. It asks for the
  X25519MLKEM768 key exchange first and takes a classical one from a server
  that does not know it.
- **TLS-7** LiveKit signalling uses the server pin (section 9.3); `direct_url`
  is used only when both the server host and `direct_url` are loopback
  (`owncord_parse::voice::validate_voice_url`).
- **TLS-8** The client builds file, avatar, banner, emoji and preview-image URLs
  itself from the server base and a validated relative path
  (`/api/v1/files/{id}`, ...). Absolute URLs from the server, or relative paths
  that resolve to another origin, are refused (`ForeignOrigin`). The bearer
  token is sent only to the pinned origin. Tested in `ImageStore` and the
  download API.
- **TLS-9** The server REST client must not follow redirects
  (`redirect::Policy::none()`) and must be HTTPS-only (except NET-2); a 3xx is
  an error.
- **TLS-10** All transports use one proxy policy: by default no proxy for the
  OwnCord server (`no_proxy()` on every reqwest builder), until a user setting
  applies one to REST, WS and LiveKit alike.
- **TLS-11** Pinned configs must disable TLS session resumption, and a
  connection is used again only while the trust it was made under still holds:
  clients are rebuilt when that host's pin is written or removed, and when any
  connection to it sees another certificate (D-580).
- **TLS-12** The pin file is written atomically, owner-only, one writer per
  process; a corrupt file is an error shown to the user, never replaced by an
  empty store; it is this client's own file.
- **TLS-13** The verifier does no I/O: memory first, disk write queued.

## 7.2 Network input

- **NET-1** `ServerAddr` accepts `host`, `host:port`, `https://host[:port][/]`;
  rejects userinfo, other schemes, empty host, any path other than `/`,
  control characters and whitespace. Hosts are keyed in punycode. What a user
  typed or pasted goes through `ServerAddr::parse_typed` first (D-268).
- **NET-2** Plain HTTP only to loopback IP literals, and only where a test asks
  for it (`AddrPolicy`): the app itself always speaks TLS.
- **NET-3** Byte caps: WS 2 MiB (`ready` and `auth_ok` 32 MiB); REST per route, read by streaming
  (`Content-Length` then a counting reader).
- **NET-4** Bounded queues everywhere (section 3.3).
- **NET-5** Checked or saturating arithmetic on every wire counter.
- **NET-6** Server strings are plain text: control characters stripped, length
  capped, bidi isolated.
- **NET-7** Timeouts on connect, handshake, auth reply, each REST call (a
  `GET` idle and total), each download (idle and total), LiveKit connect,
  keychain calls.

## 7.3 Secrets

- **KEY-1** OS keychain only, service `com.owncord.native`, via `keyring-core`
  with the store crate named per target; a build without a real backend does
  not compile; every write is read back.
- **KEY-2** Accounts `token:{userId}@{host}`, `password:...`, `identity:...`,
  `outboxkey:...`; never the current client's entries.
- **KEY-3** Never on disk in plain text: tokens, passwords, partial tokens,
  TOTP data, identity private keys, room and frame keys, LiveKit tokens,
  unsent message text.
- **KEY-4** No Secret Service available (D-486): default "do not remember" with an
  explanation; an opt-in sealed-file fallback with a visible warning, offered at
  the sign-in and at the join of a call (D-516).
- **KEY-5** `Secret<T>` (`secrecy` + `zeroize`) for every secret: redacted
  `Debug`, one `expose_secret()` site per use, zeroized on drop.
- **KEY-6** Sign-out and forget remove keychain entries, memory copies, the
  server session and caches for that (server, account). Sign-out keeps the
  identity key, so signing in again keeps the voice identity others have
  pinned; forget removes it too. What is to go is noted in `profiles.json`
  (`leftovers`: server key, account and which parts, at most 256, no secrets)
  in the same write that takes the account or the server off the list, and
  leaves that list only once the system keychain was asked and all of it is
  gone; it is tried again at each start and after each sign-in. A sign-in takes
  back what it uses.
- **KEY-7** Dropped: the Linux app stays visible to the crash recorder (D-500).
- **KEY-8** Keychain calls run on the blocking pool with a 10 s timeout, show a
  "waiting for keyring" state when slow, and are never on the B1 critical path
  (the token is read after the skeleton UI is painted).

## 7.4 Voice E2EE

Byte-compatible with the current client (section 9.4 has the protocol).

- **E2E-1** One crypto family: aws-lc-rs (ECDH with the reusable
  `agreement::PrivateKey`, ECDSA P-256 fixed signatures, HKDF, AES-GCM); the
  fallback is RustCrypto (`p256`, `hkdf`, `aes-gcm`, `sha2`), never ring,
  whose ECDH key is single-use.
- **E2E-2** Identity pin sets: up to 5 keys per `{host}:{userId}`, a new
  verified key is added and surfaced, never replaces; past 5 a new key is
  blocked.
- **E2E-3** This client is a new device with its own identity key, sent in
  `auth.identity_public_key` and every announce.
- **E2E-4** Key material is zeroized on leave, never logged, never in `Debug`.
- **E2E-5** Fail closed: no room key, no publish; no unencrypted fallback;
  unencrypted remote tracks are not subscribed; an unverified peer is never
  shown as verified.

## 7.5 Untrusted content

- **REN-1** Own bounded, linear-time markup parser (input cap, nesting depth
  6, quotes 2, depth counter); no backtracking regex on user text.
- **REN-2** HTML renders as text.
- **REN-3** Clickable links only for `http`/`https` and internal
  `owncord-next://` routes (the parser keeps any other link as its source
  text); masked links show the real host and ask unless the domain is
  trusted; mixed-script hosts shown in punycode.
- **REN-4** `<@id>` and `<@&id>` resolve by id; `@name` and `#name` by name
  against the member and channel stores, the way the current client does;
  `@everyone` and `@here` only when the server marked the message as
  mentioning everyone; nothing unresolved is drawn as a mention.
- **REN-5** Code highlighting off the UI thread, size cap 20 KB, backtrack
  limit and time budget, plain text above the cap.
- **REN-6** Bidi controls isolated; zero-width and combining-mark floods capped.
  Message text is drawn without the characters that force a direction and with
  at most six marks on a letter. Editing and copying use the text as sent.
  Where only the start of a message is known (the quote over a reply, the
  preview of a forum post), a spoiler that does not close hides what follows.
- **REN-7** No embedded web content but YouTube's player, in a web view that
  loads nothing else, keeps nothing and can ask the app for nothing (D-456).
- **REN-8** Notification text is plain; Linux escapes body markup when the
  server advertises it; Windows toasts are built through the API.
- **IMG-1** Decoders: PNG, JPEG, GIF, WebP only, each called through its
  format-specific decoder (`png`, `zune-jpeg`, `gif`, `image-webp`). GPUI's
  dependency enables many more `image` features, so feature flags cannot
  restrict formats; format choice is ours in code, and the generic entry points
  are disallowed by lint. No network SVG.
- **IMG-2** Format from magic bytes; Content-Type and extension are hints.
- **IMG-3** Header first: refuse side > 16,384, > 40 MP stills, > 16 MP per
  animation frame, > 1,000 frames, > 256 MiB decoded, > 16 MiB input; decoder
  limits set too, for PNG when it is built (32 MiB until the pixels). A GIF's
  frames are each held to the limits by the size they state, which may pass the
  canvas. A WebP whose bitstream has another size than its container declares,
  or whose metadata goes on after the end of the file, is refused, and so is a
  lossless one with more than 4,096 groups of Huffman codes or more of them
  than blocks (`patches/README.md`).
- **IMG-4** Decode on a bounded pool with a time budget and `catch_unwind`;
  failure is a placeholder.
- **IMG-5** A helper-process decode sandbox is required before any C decoder.
- **IMG-6** Video frame size ceilings checked before allocating: at most 4096
  by 2304 pixels. A video's own index is held against the size of its file
  before anything is made from it (D-700, D-701).
- **IMG-7** GPUI never fetches: `App::set_http_client` is not called, `img()`
  gets only `ImageStore` render images or bundled assets.

## 7.6 External content, files, links, deep links

- **EXT-1** Nothing fetched from third parties until the user opted in per
  server profile; consent is checked in the client data layer, not per view.
  The public server list belongs to no server; it is fetched when the user
  opens the Discover tab (D-720).
  Of the servers a media server names to help a call, only relays are used (D-507).
- **EXT-2** HTTPS on 443 only; resolve, vet every address against the shared
  block list, dial only vetted addresses, manual redirects (max 3, re-checked).
- **EXT-3** Streaming byte caps, sniffed content types, concurrency and total
  byte budgets, deadlines.
- **EXT-4** A separate web-PKI client: no cookies, no OwnCord token, no version
  in the User-Agent.
- **OPN-1** Open only `http`, `https`, `mailto`, `tel`, re-serialised by `url`.
- **OPN-2** Never through a shell; a URL starting with `-` is refused; AppImage
  environment cleaned for child processes.
- **OPN-3** Executable types warn and prefer "Show in folder".
- **FIL-1..6** Native save dialog; sanitised suggested names (reserved names,
  streams, bidi, length); `.part` then rename, no symlink following,
  Mark-of-the-Web on Windows, no exec bit on Linux; displayed type from sniffed
  bytes; uploads send base names only, respect `upload_policy` and leave a
  photo's place and camera data out (D-592); caches owner-only,
  capped, per (server, account), wiped on sign-out.
- **DL-1** Strict deep-link grammar (`invite`, `message`, `channel` routes,
  positive `i64` ids, `host` via `ServerAddr`, <= 2 KiB).
- **DL-2** A deep link only navigates or pre-fills; anything else asks.
- **DL-3** The URL is the single argument after `--`.
- Design of DL-1..DL-4, the tray and notifications:
  `docs/architecture/platform.md`.
- **DL-4** Single-instance IPC (tokio Unix socket / named pipe, D-41): Unix socket in
  `$XDG_RUNTIME_DIR` with mode 0600, or a named pipe restricted to the user SID
  and rejecting remote clients; messages length-prefixed, <= 4 KiB.

## 7.7 Diagnostics, logging, updates, supply chain

- **DIAG-1** No telemetry. **DIAG-2** Panic hook as in 6.4. **DIAG-3** No full
  memory dumps. **DIAG-4** Support bundles: redaction pass, preview before
  sharing, no content. **DIAG-5** Owner-only, rotated logs (5 x 5 MiB).
- **LOG-1** Never logged: passwords, tokens, partial tokens, TOTP data, LiveKit
  tokens or full signal URLs, full invite codes, keys, message content, search
  text, clipboard, other users' IP addresses.
- **LOG-2** Allowed: event kinds, ids, sizes, durations, error kinds, hosts,
  public fingerprints, type names, close codes, the system's version, the
  desktop, the graphics card, and offsets in a program's file.
- **LOG-3** Redaction by type: secret- and content-bearing types have
  hand-written `Debug`.
- **LOG-4** Peer strings logged escaped and truncated.
- **LOG-5** Release level `info`; one facade (`tracing`); the `log` output of
  LiveKit and libwebrtc is bridged into `tracing` with those targets capped at
  `warn` (the signal URL carries the access token).
- **LOG-6** A lost connection, a failed request and a reply that cannot be read
  are one line each, with the reason and without ids, names or text (D-557).
- **UPD-1..6** Section 13.
- **SUP-1..7** Committed lockfile and `--locked`; pinned toolchain;
  `cargo-deny` per PR; exact pins for GPUI, gpui-kit and LiveKit; libwebrtc
  archive verified by SHA-256; actions pinned by SHA; new-dependency checklist.
- **UNS-1..4** Section 2.4 item 3; Windows process mitigations (safe DLL search,
  image-load policy, Control Flow Guard); Linux PIE, RELRO, NX checked at
  release.

## 7.8 Security tests (per PR unless noted)

Zero bytes before trust; mismatch; renewal; stale-state; redirect; proxy env;
oversize bodies and frames; resumption after forget; wire counter extremes;
address vectors; egress inventory; canary secrets through sign-in with TOTP, a
WS session, a voice join on a local LiveKit server, a forced panic and a support
bundle (no sentinel in logs, panic output, bundle or files); redacted `Debug`;
real keychain read-back; file permissions; E2EE golden and negative vectors;
markup, image, file-name, deep-link and broker vectors; fuzz corpus replay.
