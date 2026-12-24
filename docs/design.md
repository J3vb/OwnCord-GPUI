# Screen design decisions

Picks by @J3vb on 2026-12-17, made from drawn mockup options (three per pick).
Each section names the decision and the details a builder needs. The picture
next to each one is the chosen mockup, drawn in the Gunmetal theme at 1x; it
shows layout and content, not exact pixels. Where a picture and this text
differ, the text wins. New screens are files of their own, `design/UI-NN.md`.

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
  count and response time, an "Auto connect" marker, a row menu (Auto connect,
  edit, remove). Warnings ("Server update needed") use yellow text. Add server at
  the bottom.
- Right: the OC gradient monogram (the current client's logo), OwnCord, the
  tagline, then server address, username, password, Remember password, Auto
  connect, Sign in (accent), the register and account-recovery links. At a new
  server Auto connect is ticked and Remember password is not (D-537).
- In a window under 800 px the list folds into a row over the form (UI-179).
- Picking a row fills the form; a row with a remembered password signs in at
  once. Removing a server confirms first and never touches the account on the
  server.
- A remembered account signs in with its running session, without its password
  or a two-factor code, until the server ends that session.
- Add server opens a dialog for a name and an address, as the current client
  does. A server is also saved when a sign-in to it reaches a session.

## UI-02 Two-factor step

![UI-02](design/2A-totp-one-field.png)

- Replaces the form in the same place. One monospace field for a 6-digit code
  or an 11-character recovery code (`000000 or XXXXX-XXXXX`).
- A 6-digit code submits by itself 0.4 s after the last digit, as a recovery
  code typed without its dash can start with six digits; a recovery code
  submits with Enter or Verify. Spaces in a code do not count. Back to sign in
  returns to the form.
- The text names the server that asks. The server list stays in use: another
  server, or adding one, ends the step.
- A wrong code keeps the step. When the server dropped the sign-in the code
  belongs to (too late, or too many wrong codes), the form comes back and says
  so.
- After a recovery code is used, a toast says how many are left, until it is
  closed. Another says when a password that was to be remembered could not be
  saved.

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
- No posting here: the composer is read-only and its placeholder says why, as
  in the current client; text it still holds stays, with the reason on a
  muted line above it.

## UI-08 Server tabs

![UI-08](design/8A-tabs-shrink.png)

- Each tab: server icon and name; an accent dot for unread, a red count for
  mentions; the active tab has the panel background and an accent underline.
- When tabs do not fit, inactive tabs shrink to their icon (name in a
  tooltip); the active tab keeps its name. What still does not fit moves into a
  `+N` menu whose badge sums the hidden mentions.
- The tabs are the first thing in the bar. The server icon and name this
  picture shows before them are gone (UI-79).

## UI-09 Search field

![UI-09](design/9A-search-one-field.png)

- One field in the top bar. Typing lists JUMP TO results first (channels,
  people, voice channels across servers; Enter opens the first) and SEARCH
  MESSAGES below it (Ctrl+Enter searches; filter chips from:, in:, has:,
  before:, pinned).
- Ctrl+K focuses the field for jumping; Ctrl+F focuses it with message search
  selected. Both keep their current-client meaning. Message results open in
  the right panel.
- The row that searches the messages comes after the places, whatever they
  are. When no place matches it is the only one, so Enter searches.
- With nothing typed, the places shown before come first, then what is
  unread, so Ctrl+K and Enter goes back.

## UI-10 Narrow windows

![UI-10](design/10A-fold-overlay.png)

- 1280 px and wider: all panels.
- Below 1280 px: the member list leaves the layout; the top bar toggle opens it
  as an overlay over the chat's right edge.
- Below 900 px: the sidebar leaves the layout behind a menu button at the left
  of the top bar; a held call shrinks to a strip in the bottom bar (dot,
  channel, lock, timer, what is shared (UI-184), leave); search becomes an icon; DM tabs give way to the
  Direct button.

## UI-11 Voice panel

![UI-11](design/11A-voice-as-drawn.png)

As in layout D: row 1 Voice connected and the call timer; row 2 channel name,
Secured chip and ping; row 3 camera, screen share, music and leave (red).
Mic and deafen stay on the user bar. No participant tiles.
Signed in to more than one server, a small line under the channel name shows
the icon and name of the call's server, as drawn in UI-62; the narrow strip
says it in its tooltip.
The screen share button is there where the system can share a screen; it and
the music button are orange while something is shared (UI-157, UI-160).

## UI-12 DM tabs and Direct

![UI-12](design/12A-dm-popup.png)

A port of the current client's Deck bottom bar: DM tabs (avatar with
presence, name, last line or "typing…", unread count) left of the labelled
Direct button; a tab or a pick in the Direct panel opens the conversation in a
380 x 470 popup above the bottom bar with call, open in the main chat,
minimise and close. One popup expanded at a time.

Status: built as drawn: tabs, "+N" menu, Direct button, the panel with its
DMs and People tabs (People: the server's members but you; "Online", "All",
"In voice" and "Playing" chips with counts; a search by name or username; the
voice channel a person is in, in green, with a "Join" button where you can go
there; a click on the row or on "Message" opens or creates the DM), the popup, a click away or Esc minimises it, and it can be
resized (380 x 470 by default, from its top edge, left edge or top-left
corner, or with the arrow keys on a focused edge; Home or a double click resets; kept per server
across restarts). No call button until DM calls exist. The Requests tab (D-136, a port of the
current client's message requests inbox) is the panel's third tab: the waiting
requests with the sender, the held message as plain text and when, two lines on
what a request is and what the choices do, a line while the list is read, could
not be read (with Retry) or the server is away, a line on what the last decision
did, and Accept,
Ignore, Delete… and Block… (the last two ask first); Accept opens the new DM as
a pick does. Its count is on the tab, and the Direct button's number is the DM
mentions plus the waiting requests (unread messages alone stay a dot). Below 800 px wide there are no tabs or popup: a pick opens
the DM in the main chat.

Groups (D-133, also a port of the current client): a group's events are one-line
rows (icon, sentence, time); with a group in the main pane the right panel lists
its people (you first, a crown on the owner, Add people, the owner's "…" menu
per member); a click on one of them opens their profile and a right click their
menu. A right click on a tab or a DMs row offers Rename group and Leave group,
or for a 1:1 DM the partner's Profile, Call, Block and user ID and Close DM. The popup has no member panel. A "+" in the
Direct panel's header opens the new message picker (D-134): search, the
server's members but you, one pick opens the DM, two to nine create a group (UI-55)
(the name field and "Create group DM (n)" appear with the second pick); a
refusal shows in the dialog.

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
on the avatar or name opens the status menu: Online, Idle, Do not disturb,
Invisible (with their one-line notes), Set a custom status, Edit profile, Copy
user ID, Sign out.

Status: the settings button appears with the settings screens (phase 2).

# Phase 2 screens

Picks by @J3vb on 2026-12-19, made the same way (two or three drawn options
each). Option A copied the current client in every pick and was chosen every
time, so the current client is also the reference for any state not drawn.

| ID | Screen | Decision |
| --- | --- | --- |
| UI-15 | Settings window | A window over the app, as the current client |
| UI-16 | Edit profile | Profile section of Account with one Save button |
| UI-17 | Log out | Confirm first; logging out forgets the saved password |
| UI-18 | Image attachments | The current client's mosaic grid |
| UI-19 | Files, audio, video | File card, audio player row, video poster |
| UI-20 | Link previews | Accent bar card; YouTube card; image links as images |
| UI-21 | External content | Load button, then one choice per server |
| UI-22 | Image viewer | Fills the app window |
| UI-23 | Uploads | Tray above the message box, drop zone over the chat |
| UI-24 | GIFs | Play while on screen; setting shows a still |
| UI-25 | Message actions | Full hover bar and the current right-click menu |
| UI-26 | Replies | Connector line above the reply; Replying bar |
| UI-27 | Reactions | Chips under the message, picker with search |
| UI-28 | Edit and delete | Edit in place; delete confirm shows the message |
| UI-29 | Pins | A pop-out over the member list (UI-80) |
| UI-30 | Autocomplete | Wide list above the message box |
| UI-31 | Threads | A column beside the member list (UI-80) |
| UI-32 | Search results | Right panel, grouped by channel |
| UI-33 | Search filters | Typed in the field with suggestions |
| UI-34 | First-run import | A card in the sign-in server list |

## UI-15 Settings window

![UI-15](design/15A-settings-deck-window.png)

- A window over the app with a dimmed backdrop, at most 1280 x 960 px; below
  900 px wide or 600 px tall it fills the app. Esc, the close button or a
  click outside shuts it.
- 42 px title bar: `SETTINGS / User|App · <tab>` breadcrumb, settings search
  (Ctrl+F; marks its hits),
  an ESC key chip and close.
- 224 px nav: avatar, name and an Edit profile link; USER SETTINGS (Account,
  Privacy & safety, My uploads) then APP SETTINGS (Appearance, Accessibility,
  Voice & video, Text & images, Notifications, Keybinds, Streamer mode,
  Advanced, Diagnostics & logs, About); Log out and the version at the bottom.
  Active tab: active fill plus a 3 px accent bar.
- A page is a heading, then sections drawn as bordered panels with an 11 px
  caps heading strip. A row is label and optional description on the left, the
  control on the right, a hairline between rows, at least 42 px tall. A single
  choice is a squared segmented control. Changes apply at once.
- A tab ships only when its settings work (no dead UI).
- In a narrow window the nav folds into a row: UI-186.

## UI-16 Edit profile

![UI-16](design/16A-profile-as-today.png)

- Edit profile (nav link and status menu) opens Settings > Account.
- Profile section: display name (32 characters, counter), About me, banner
  colour swatches, Change or Remove avatar, Upload banner, and the profile card
  preview beside the fields. One Save profile button.
- Leaving the tab or closing settings with unsaved edits asks "Unsaved
  changes" with Keep editing focused.

## UI-17 Log out

![UI-17](design/17A-logout-confirm.png)

- Same from Settings and the status menu: a small confirm in the UI-03 modal
  look. Body names the server and says that this also forgets the saved
  password and turns off Auto connect for this account on this PC.
- Cancel has focus, so a stray Enter cancels. Log out is red.

## UI-18 Image attachments

![UI-18](design/18A-images-mosaic.png)

- One image fits the text column, at most 420 x 320 px, keeping its shape.
- 2 to 10 images use the mosaic: 2 side by side, 3 as one tall plus two, 4 as
  2 x 2, 5 as two over three, 6 and 9 in thirds, 7 and 10 with the first full
  width.
- The size is reserved while loading (a box with an image icon). A failed
  image is a dashed box with "Image unavailable" and Retry image.

## UI-19 Files, audio and video

![UI-19](design/19A-files-cards.png)

- File: a 420 px card with the type icon, the name as a link that opens it,
  the size and a download button.
- Audio: the same card with a player row (play, time, seek, volume).
- Video: the poster frame with a round play button and a name, size and length
  label.

## UI-20 Link previews

![UI-20](design/20A-links-accent-card.png)

- A card with a 4 px accent bar on the left, at most 420 px: host, title as a
  link, description, and an 80 px thumbnail on the right, or a large image
  under the text when the site offers a wide one.
- YouTube: title and a 16:9 thumbnail with a play button; playing opens the
  browser, and on Windows plays the video in the card (UI-81).
- A direct link to an image shows as an image (UI-18 rules).

## UI-21 External content

![UI-21](design/21A-consent-dialog.png)

- Content fetched from another site shows only a "Load external content from
  <host>" button until the user chooses.
- The first activation on a server asks "Load external content on this
  server?" with Cancel (focused), Ask each time, and Load automatically on this
  server. Previews built by the user's server never ask.

## UI-22 Image viewer

![UI-22](design/22A-viewer-overlay.png)

- Fills the app window over a dark backdrop.
- Top bar: author, file name, size and dimensions; zoom out, zoom level, zoom
  in, fit; copy, save, open original in the browser, close.
- Previous and next arrows, a thumbnail strip with "3 of 5" that scrolls where
  it does not fit and keeps the picture on show in view. Wheel or +/-
  zooms, drag pans, arrow keys step. Esc and a click beside the picture close
  it.

## UI-23 Uploads

![UI-23](design/23A-uploads-tray.png)

- Files are picked with the "+" at the left of the message box (UI-104).
- A tray above the message box with 96 px tiles: thumbnail or file icon, name,
  a round remove button, a spoiler toggle on images, a progress bar while
  uploading. Past two rows it scrolls, to a file that is added.
- An error bar above the tray: "<name> is too large. The limit on this server is <n> MB."
  with Remove and dismiss.
- Dragging files over the chat shows a dashed accent drop zone, "Drop to upload
  to #channel", with the server's limits. Pasting an image or copied file adds
  a tile.

## UI-24 GIFs

![UI-24](design/24A-gif-autoplay.png)

- GIFs play while on screen by default. Text & images > Animate GIFs off shows
  the first frame, which plays while hovered. Reduce motion turns it off.

## UI-25 Message actions

![UI-25](design/25A-actions-full-bar.png)

- Hover bar at the row's top right: three quick reactions, React, Edit (own) or
  Reply (others'), Pin, Delete, More; each shows only when allowed.
- Right-click or More opens the menu: Add reaction, Reply, Edit, Forward,
  Create thread; Copy text, Mark as unread, Pin message; Delete message, Report
  message (red); Copy message ID.

## UI-26 Replies

![UI-26](design/26A-reply-line.png)

- Above a reply: a curved connector, a 16 px avatar, the author and the first
  line of the original. A click jumps to it. A deleted original reads
  "Original message was deleted" in italics; one that is not loaded reads
  "Go to the original message", and a click still jumps to it.
- The message box shows "Replying to <name>" with an @ ping toggle and a cancel
  button (Esc).

## UI-27 Reactions

![UI-27](design/27A-reactions-chips.png)

- Chips under the message (emoji and count); the user's own reactions have an
  accent outline and tint. A + chip adds one. Hover lists who reacted.
- Picker: search, a category row (recent, people, nature, food, activities,
  flags, server emoji), an 8-column grid and a name preview line.

## UI-28 Edit and delete

![UI-28](design/28A-edit-inline.png)

- Edit in place: a field replaces the text, with "escape to cancel · enter to
  save". Up arrow in an empty message box edits the last own message.
- Delete asks in a dialog that shows the message, Cancel focused, Delete red,
  with a tip that Shift+click skips the question.

## UI-29 Pins

![UI-29](design/29A-pins-panel.png)

- The top bar's pin button opens "Pinned messages · N" in a pop-out (UI-80; the
  picture shows the older place). Each card: avatar, name, date, Jump, Unpin and
  the text.

## UI-30 Autocomplete

![UI-30](design/30A-autocomplete-wide.png)

- A list above the message box at its full width, with headed sections
  (members, roles, @everyone and @here with their notes), a highlighted row
  and a key hint footer (Tab or Enter picks, Up and Down move, Esc closes).
- The same list serves #channel (with the channel type) and :emoji: (with the
  server's own emoji).

## UI-31 Threads

![UI-31](design/31A-thread-panel.png)

- A thread opens in a column between the chat and the member list (UI-80; the
  picture shows the older place): name, Follow, close; the starter message, the
  reply count, the replies and its own message box.
- The starter message shows a chip: thread name, reply count and last
  activity. Create thread asks for a name (100 characters) in a small dialog.

## UI-32 Search results

![UI-32](design/32A-search-grouped-panel.png)

![UI-32 states](design/32S-search-states.png)

- Results open in the right panel (UI-09): scope (Whole server or the current
  channel), sort (Newest or Best), the filter chips and a result count.
- Grouped by channel with a count; each row has the avatar, name, time, a
  thread line when it is in a thread, and the text with matched words
  highlighted. Load more pages.
- Up and Down move, Enter or a click jumps to the message and flashes it.
- States: searching (placeholder rows), no results, failed with Retry, rate
  limited with the wait, too many matches, and an unfinished filter.

## UI-33 Search filters

![UI-33](design/33A-filters-typed.png)

- Filters are typed in the field: from:, in:, has:, mentions:, before:,
  after:, during:, pinned:. A list under the field suggests members or
  channels for the filter being typed, then the filter words with hints. A
  finished filter becomes a chip.

## UI-34 First-run import

![UI-34](design/34A-import-card.png)

![UI-34 done](design/34D-import-card-done.png)

- On first start with no saved servers, when the current client's data is
  found, a card tops the server list: the servers found (first five, then
  +N), a line that trusted certificates and voice keys come along, a line
  that passwords are not copied, and Not now or Import.
- Done: "N servers imported, M already here", each row marked, what came along
  and what did not, then Done.
- Not now hides the card; a link under Add server and an entry in Settings >
  Advanced offer the import again.
- In Settings > Advanced the entry is a row with an Import… button; pressing it
  swaps the row for the same card inside the tab, and Not now or Done brings
  the row back (picked 2026-12-22).

![UI-34 in Settings](design/34E-import-in-settings.png)
