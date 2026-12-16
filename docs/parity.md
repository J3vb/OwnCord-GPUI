# Feature parity

Every feature of the current OwnCord desktop client and its status in this
client. Kept current by every PR that adds or changes a feature
(`docs/architecture.md` section 12, definition of done). Phase exits are
gated on this file (section 14).

Status values: `not started`, `in progress`, `done`, `partial: <what is
missing>`, `deferred: <decision>`, `out: <reason>` (decided exclusions,
section 1 non-goals and section 15).

Settings rows are the settings tabs of the current client.

## Sign-in and servers

| Feature | Status |
| --- | --- |
| Connect page, saved server profiles | not started |
| Login form (password) | not started |
| TOTP second step | not started |
| Register by invite | not started |
| Account recovery | not started |
| Auto-login / saved credentials | not started |
| Certificate trust (TOFU) | not started |
| Logout / session end | in progress |
| Session revalidation / ban / kick | not started |
| Protocol compatibility check | not started |
| Connection banner / reconnect UX | not started |
| Connection diagnostics | not started |
| Server rail + tabs | not started |
| Server menu / header / banner | not started |
| Server icon sync | not started |
| Quick switcher (Ctrl+K) | not started |

## Messaging (text channels)

| Feature | Status |
| --- | --- |
| Channel list / sidebar | not started |
| Message list | not started |
| History fetch, windows, gap fill | not started |
| Composer | not started |
| Optimistic send + retry | not started |
| Edit / delete | not started |
| Reactions | not started |
| Replies, forward, pin | not started |
| Polls | not started |
| Mentions | not started |
| Slash commands (plugins) | not started |
| Typing indicator | not started |
| Read state and unread | not started |
| Message context menu / action bar | not started |
| Jump to message / permalinks | not started |
| Media gallery | not started |
| NSFW / content consent gate | not started |

## Rich content and rendering

| Feature | Status |
| --- | --- |
| Markdown parse + render | not started |
| Custom emoji and stickers | not started |
| Image attachments, lightbox | not started |
| Video / audio attachments | not started; video as poster plus open externally until phase 4 (O-05) |
| Voice message playback | not started |
| Generic file chips / download | not started |
| Link previews (server-built cards) | not started |
| Link previews (legacy broker path) | not started |
| YouTube embed | not started; thumbnail card that opens the browser (O-06) |
| GIF picker | not started |
| Link-chip / trusted domains | not started |
| Syntax of timestamps, durations | not started |

## Direct messages and groups

| Feature | Status |
| --- | --- |
| 1:1 DMs | not started |
| Group DMs | not started |
| Message requests | not started |
| DM privacy | not started |
| Blocking | not started |
| DM calls (ring) | not started |
| People home | not started |
| User notes | not started |

## Threads and forums

| Feature | Status |
| --- | --- |
| Threads | not started |
| Forums | not started |
| Voice-channel status line | not started |

## Members, roles, moderation

| Feature | Status |
| --- | --- |
| Member list | not started |
| Profile popup / card | not started |
| Own profile edit | not started |
| Permissions (client-side) | not started |
| Moderation menus | not started |
| Moderation queue (reports, appeals) | not started |
| Reports (user side) | not started |
| Safety (user side) | not started |
| Channel create/edit/delete | not started |
| Invites manager | not started |

## Presence and activity

| Feature | Status |
| --- | --- |
| Own status | not started |
| Auto-idle | not started |
| Game activity | not started |
| Music / listening activity | not started |
| Typing, latency | not started |
| Streamer mode | not started |

## Notifications and unread

| Feature | Status |
| --- | --- |
| Desktop notifications | not started |
| Unread badge | not started |
| Taskbar flash / attention | not started |
| Per-channel notification settings | not started |
| Server default notification level | not started |
| Sounds | not started |
| Web push (phone) | out: Android-only (non-goal) |

## Voice (text-less audio rooms)

| Feature | Status |
| --- | --- |
| Join/leave voice channel | not started |
| LiveKit transport | not started |
| Mute / deafen | not started |
| Roster, speaking rings | not started |
| Input processing | not started |
| Output processing | not started |
| Device selection | not started |
| Push-to-talk, global mute/deafen keys | not started |
| Voice E2EE | not started |
| Token refresh and reconnect (media) | not started |
| Connection stats / diagnostics | not started |
| Voice widget / dock | not started |
| Voice channel moderation | not started |
| Listen-only / watch subscriptions | not started |

## Video / camera

| Feature | Status |
| --- | --- |
| Camera publish | not started |
| Remote video grid | not started |
| Auto-play cameras, camera flip, stall watchdog | not started |
| Decode capability announce | not started |

## Screen share and app audio

| Feature | Status |
| --- | --- |
| Start/stop screen share | not started |
| Screen-share audio (app audio) | not started |
| Share music (second audio track) | not started |
| Viewer controls | not started |
| Screen share window hiding (Windows) | not started |
| Share sender stats / delivery | not started |

## Settings

| Feature | Status |
| --- | --- |
| Settings tab: Account | not started |
| Settings tab: Safety | not started |
| Settings tab: My uploads | not started |
| Settings tab: Appearance | not started |
| Settings tab: Accessibility | not started |
| Settings tab: Voice & Video | not started |
| Settings tab: Text & Images | not started |
| Settings tab: Notifications | not started |
| Settings tab: Keybinds | not started |
| Settings tab: Streamer mode | not started |
| Settings tab: Advanced | not started |
| Settings tab: Logs | not started |
| Settings tab: About | not started |
| Settings overlay chrome | not started |

## Admin panel

| Feature | Status |
| --- | --- |
| Full admin panel | out: opens in the browser (non-goal) |
| Inline admin-lite | not started |
| Developer mode | not started |

## Uploads and files

| Feature | Status |
| --- | --- |
| Upload | not started |
| Attachment TTL | not started |
| Download / save | not started |
| Voice-message recording | not started |

## Search

| Feature | Status |
| --- | --- |
| Message search | not started |
| Quick switcher | not started |
| Emoji / member / channel autocomplete | not started |

## Themes, i18n

| Feature | Status |
| --- | --- |
| Themes | not started |
| i18n | not started |
| Fonts and emoji assets | not started |

## Updates, diagnostics, crash reporting

| Feature | Status |
| --- | --- |
| Self-hosted updater | not started |
| What's new | not started |
| Client logs | not started |
| Diagnostic event log | not started |
| Crash capture | not started |
| Support bundle | not started |
| Metered network | out: Android-only (non-goal) |
| Launch env hygiene | not started |

## OS integration

| Feature | Status |
| --- | --- |
| System tray | not started |
| Autostart | not started |
| Global shortcuts | not started |
| Deep links | not started |
| Window state | not started |
| Pop-out windows | not started |
| Clipboard | not started |
| External open | not started |
| Spell check | deferred: after parity (O-07) |
| Share into app | out: Android-only (non-goal) |
| Webview workarounds | out: no web view (non-goal) |
| Game detection | not started |
| Windows media (SMTC) / Linux MPRIS | not started |
| Mobile-only code | out: Android-only (non-goal) |
