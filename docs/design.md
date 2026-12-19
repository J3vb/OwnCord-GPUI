# Screen design decisions

Picks by @J3vb on 2026-12-17, made from drawn mockup options (three per pick).
Each section names the decision and the details a builder needs. The picture
next to each one is the chosen mockup, drawn in the Gunmetal theme at 1x; it
shows layout and content, not exact pixels. Where a picture and this text
differ, the text wins.

Colours are the Gunmetal tokens (section 10.4 of `architecture.md`):
background `0c0f13` / `12161b` / `181d24`, input `202731`, border `29313c`,
strong border `343e4b`, text `dbe1e8`, muted `96a2b1`, faint `7d8898`,
headings `f1f4f7`, accent `ff7a45` (black text on it), green `23a55a`,
red `f23f43`, yellow `f0b232`, link `6cc4ff`.

| ID | Screen | Decision |
| --- | --- | --- |
| UI-01 | Sign-in and saved servers | Saved servers on the left, sign-in form on the right |
| UI-02 | Two-factor step | One field takes a code or a recovery code |
| UI-03 | Certificate prompts | Grouped fingerprint, copy, optional paste-to-compare |
| UI-04 | Icons | Lucide |
| UI-05 | Fonts | Inter and JetBrains Mono, bundled |
| UI-06 | Times and dates | Follow the OS region, as the current client does |
| UI-07 | Loading, empty, offline | Placeholder rows, welcome line, offline banner |
| UI-08 | Server tabs | Shrink to icons, then a +N menu |
| UI-09 | Search field | One field for jumping (Ctrl+K) and message search (Ctrl+F) |
| UI-10 | Narrow windows | Member list overlay, then channels behind a menu button |
| UI-11 | Voice panel | Three rows, as drawn in layout D |
| UI-12 | DM tabs and Direct | The current client's tabs and popup |
| UI-13 | Member list | Role groups, then Online, then Offline |
| UI-14 | User bar | Mic, deafen, settings; the name opens the status menu |

## UI-01 Sign-in and saved servers

![UI-01](design/1A-servers-and-form.png)

- Left column (400 px, `12161b`): heading SERVERS, one row per saved server:
  square server icon with a status dot, name, address, a line with online
  count and response time, an Auto-login marker, a row menu (edit, auto-login,
  remove). Warnings ("Server update needed") use yellow text. Add server at
  the bottom.
- Right: the OC gradient monogram (the current client's logo), OwnCord, the
  tagline, then server address, username, password, Remember password, Auto
  connect, Sign in (accent), the register and account-recovery links.
- Picking a row fills the form. Removing a server confirms first and never
  touches the account on the server.
- Add server opens a dialog for a name and an address, as the current client
  does. A server is also saved when a sign-in to it reaches a session.

## UI-02 Two-factor step

![UI-02](design/2A-totp-one-field.png)

- Replaces the form in the same place. One monospace field for a 6-digit code
  or an 11-character recovery code (`000000 or XXXXX-XXXXX`).
- A 6-digit code submits by itself after the sixth digit; a recovery code
  submits with Enter or Verify. Back to sign in returns to the form.
- After a recovery code is used, the remaining count shows as today.

## UI-03 Certificate prompts

![UI-03](design/3A-cert-grouped-compare.png)

- Modal dialogs. The fingerprint is SHA-256 in monospace, 16 groups of 4
  characters in 8 columns, with a copy button.
- An optional field takes the fingerprint the owner sent; it ignores spaces,
  colons and case and says "Matches, character for character" or "Does not
  match". It informs; it never accepts by itself.
- First use: host, fingerprint, Cancel (has focus) and Trust this certificate.
- Changed: warning styling (yellow top edge and icon), Previous and Current
  (Current boxed in yellow), the compare field, and a tick box "I checked the
  new fingerprint with the server owner" that must be ticked before Accept new
  certificate (red) is enabled. Disconnect has focus. This is the deliberate
  second action of TLS-5.
- Close, Escape and a click outside reject, as Cancel does.

## UI-04 Icons

![UI-04](design/4A-icons-lucide.png)

Lucide, the set the current client uses and gpui-kit ships (`IconName`).
Stroke icons in `currentColor`; 16 px in rows, 18 px on buttons, 24 px in
dialogs. An icon gpui-kit lacks is added from the Lucide source (ISC) under
`owncord-ui`, never drawn by hand.

## UI-05 Fonts

![UI-05](design/5A-fonts-inter.png)

Inter for all UI text and JetBrains Mono for code, fingerprints and codes,
bundled on Windows and Linux (both OFL). Emoji and CJK text fall back to the
system fonts (O-09). Same text on both OS keeps screenshot tests comparable.

## UI-06 Times and dates

![UI-06](design/6A-time-as-today.png)

As the current client: dates follow the OS region, the clock follows the
region's hour cycle unless the 12/24-hour setting overrides it, and the date
order setting offers automatic, month first, day first and year first. A group
header shows "Today at 18:14", "Yesterday at 21:14", or the full date; follow-up
lines show the time on hover; day dividers show the full date. Hovering a time
shows the full date and time.

## UI-07 Loading, empty and offline

![UI-07](design/7A-states-skeleton-banner.png)

- Loading: grey placeholder rows (`29313c`) shaped like the rows that will
  come (messages, channels, members). No spinner for lists.
- Empty channel: the channel icon in a circle, "Welcome to #name", "This is
  the start of the channel."
- Offline: a yellow banner under the top bar with the retry countdown and
  Retry now; content stays readable but dimmed; the composer says the message
  waits until the client is back online (the outbox, section 4.6).

## UI-08 Server tabs

![UI-08](design/8A-tabs-shrink.png)

- Each tab: server icon and name; an accent dot for unread, a red count for
  mentions; the active tab has the panel background and an accent underline.
- When tabs do not fit, inactive tabs shrink to their icon (name in a
  tooltip); the active tab keeps its name. What still does not fit moves into a
  `+N` menu whose badge sums the hidden mentions.

## UI-09 Search field

![UI-09](design/9A-search-one-field.png)

- One field in the top bar. Typing lists JUMP TO results first (channels,
  people, voice channels across servers; Enter opens the first) and SEARCH
  MESSAGES below it (Ctrl+Enter searches; filter chips from:, in:, has:,
  before:, pinned).
- Ctrl+K focuses the field for jumping; Ctrl+F focuses it with message search
  selected. Both keep their current-client meaning. Message results open in
  the right panel (`side_panel`).

## UI-10 Narrow windows

![UI-10](design/10A-fold-overlay.png)

- 1280 px and wider: all panels.
- Below 1280 px: the member list leaves the layout; the top bar toggle opens it
  as an overlay over the chat's right edge.
- Below 900 px: the sidebar leaves the layout behind a menu button at the left
  of the top bar; a held call shrinks to a strip in the bottom bar (dot,
  channel, lock, timer, leave); search becomes an icon; DM tabs give way to the
  Direct button.

## UI-11 Voice panel

![UI-11](design/11A-voice-as-drawn.png)

As in layout D: row 1 Voice connected and the call timer; row 2 channel name,
Secured chip and ping; row 3 camera, screen share, music and leave (red).
Mic and deafen stay on the user bar. No participant tiles.
Camera, screen share and music are shown dimmed with a "Not available yet"
tooltip until each feature lands (decided by @J3vb, 2026-12-17).

## UI-12 DM tabs and Direct

![UI-12](design/12A-dm-popup.png)

A port of the current client's Deck bottom bar: DM tabs (avatar with
presence, name, last line or "typing…", unread count) left of the labelled
Direct button; a tab or a pick in the Direct panel opens the conversation in a
380 x 470 popup above the bottom bar with call, open in the main chat,
minimise and close. One popup expanded at a time.

Status: picked, not drawn yet. The Direct button appears with the DM screens
(phase 2).

## UI-13 Member list

![UI-13](design/13A-members-roles.png)

As the current client: one group per hoisted role for online members
("OWNER — 1"), then ONLINE, then OFFLINE (dimmed, role colours kept). Presence
dot on the avatar (green online, yellow idle, red do not disturb, grey
offline); an activity or custom status line under the name; a speaker icon for
members in a voice channel.

## UI-14 User bar

![UI-14](design/14A-userbar-as-today.png)

Avatar with presence, name and status, then mic, deafen and settings. A click
on the avatar or name opens the status menu: Online, Idle, Do Not Disturb,
Invisible (with their one-line notes), Set a custom status, Edit profile, Copy
user ID, Sign out.

Status: the settings button appears with the settings screens (phase 2).
