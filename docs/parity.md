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
| Connect page, saved server profiles | partial: saved server list with add, remove and pick (UI-01), online count and response time per server, Remember password and Auto connect |
| Login form (password) | partial: server address, username and password; saved servers and Remember password (UI-01). Not yet: Cancel while signing in, showing the password, own texts for every refusal |
| TOTP second step | partial: the six-digit code or a recovery code, Escape back to the form. Not yet: how many recovery codes are left |
| Register by invite | not started |
| Account recovery | not started |
| Auto-login / saved credentials | partial: Remember password (OS keychain) and Auto connect per saved server (UI-01); a keychain error is shown. Not yet: signing in with the saved session, the opt-in file for a computer without a keychain (KEY-4) |
| Certificate trust (TOFU) | partial: trust or refuse prompt for a new or changed certificate at sign-in; pins kept on disk and imported from the current client (UI-34). Not yet: the prompt from the server check and while signed in, and pins carried by an invite link |
| Reopen the last channel | done: each account's warm start keeps the channel tree, unread counters and last channel, shown at sign-in before the server answers (D-194) |
| Logout / session end | partial: Log out with its question (UI-17), and a "Signing out" wait while the previous sign-in tears down. Not yet: the screens for a session ended elsewhere |
| Session revalidation / ban / kick | partial: core knows why the server ended a session; no screen says it yet |
| Protocol compatibility check | partial: the client stops on a version it cannot speak; no screen says it yet |
| Connection banner / reconnect UX | partial: a lost connection shows the UI-07 banner with the retry countdown and Retry now (not during an announced restart or busy wait), dims the messages and words the composer "Message waits until you are back online"; the top bar shows Reconnecting. Not yet: the warning before a planned restart, own texts for "you are offline" and "can't reach this server" |
| Connection diagnostics | not started |
| Server rail + tabs | partial: server tabs in the merged top bar (option D) with a "+N" menu for those that do not fit. Not yet: server names and icons, a tab per saved server, a menu, folders and order |
| Server menu / header / banner | not started |
| Server icon sync | not started |
| Quick switcher (Ctrl+K) | partial: opens over the app and finds channels. Not yet: DMs and forums, the list before typing, unread marks and category |
| Import from the current client | done: servers, certificate pins and settings, offered on the connect page (UI-34) |
| Add a server while signed in | not started |
| Server folders and order | not started |
| Waiting for a server that is down | not started |
| Notice of a new sign-in | not started |
| Feedback card | not started |

## Messaging (text channels)

| Feature | Status |
| --- | --- |
| Channel list / sidebar | partial: categories, text and voice channels, voice participants, keyboard next/previous, unread channels bright with a pip and a red mention count (UI-13); no collapse or context menu |
| Message list | partial: rich text, grouped by author, day dividers ("Today", "Yesterday", full date), follow-up times on hover, the full date and time on hovering a time, placeholder rows while loading, a welcome line in an empty channel, 10,000-row scroll measured (B5); pictures, files, clips and link cards are drawn. Not yet: region-aware dates and times, name colours in chat, selecting text with the mouse |
| History fetch, windows, gap fill | partial: older and newer pages load while scrolling and a reconnect fills the gap. Not yet: Retry after a failed load |
| Composer | partial: a box of 1 to 10 lines with CJK input (Shift+Enter for a new line), the `@`, `#` and `:` lists (UI-30), the reply bar, a draft per conversation for the app run, the emoji button (the UI-27 picker: a pick is typed at the caret, Shift keeps it open), typed `:joy:` shortcodes sent as their emoji (not in code or links, and not one of the server's own), Ctrl+B, Ctrl+I and Ctrl+U put markdown markers around the selection or take them off; the emoji button and the keys work in the main, thread and DM boxes, shortcodes and the keys in the edit field too. Not yet: attachments, posting locks with a reason, slow mode, the length counter, drafts across restarts |
| Optimistic send + retry | partial: a sent message shows at once in grey, times out, and goes again after a reconnect without doubling. Not yet: the reason of a refusal, Retry and Delete on a failed message, waiting messages across restarts |
| Edit / delete | partial (UI-28): edit in place from the hover bar's Edit, the menu's Edit Message or Up in the empty composer (the newest own message); Enter or the save link saves the trimmed text, Escape or the cancel link closes it, blank text asks to delete instead, text over the limit stays with a note; the field shows mentions by name and saves them as ids; an edit the server refuses, or that was never sent, opens again with its text and a note; not offered where the viewer may not post; delete asks first with the message shown (Shift skips it); bulk deletes applied. An edited message ends with a muted "(edited)" (after its last plain line, else on a line of its own). Not yet: the "(edited)" mark's date tooltip, editing from a DM popup |
| Reactions | in progress: core keeps per-message totals (exact while history pages load), shows the user's own reaction at once and undoes it if refused; chips under the message (count, the user's own outlined in the accent; a click adds or takes off the user's reaction) built; the picker (UI-27: search, category bar, 8-column grid with headings, the hovered emoji's name; Shift keeps it open, Enter picks the first) from the + chip, the hover bar's React and the menu's Add Reaction; a new emoji past the server's 20 is not sent; hovering a chip names who reacted (UI-27: the viewer first as "(you)", up to four names, then three and "and N others" from the chip's count; read from the server once per count). The server's own emoji are in the picker after Recent. Not yet: the skin tone choice, and Recent kept across restarts (it lasts for the run) |
| Replies, forward, pin | in progress: core pins and unpins and reads a channel's pins; core sends replies (with or without a ping), keeps the replied-to snippet, redacts it when the parent is deleted and refreshes it when the parent is edited; the reply line above a reply (connector, author by the name of now, the text as plain words on one line with "Spoiler" for hidden text, "Original message was deleted"; a reply starts its own group) built, a click on it shows the original (in place in the DM popup and the thread panel too); the reply bar (UI-26) built: it closes when its message is deleted, has no @ toggle for the viewer's own, a webhook's or an imported message, and the message replied to is marked while it shows; the pins panel (UI-29): the top bar's pin button opens the channel's pins in place of the member list (an overlay in narrower windows), each card with author, date, text and Unpin where the viewer may pin; read again on every pin change in the channel and after a reconnect, closed by Escape, its close button or leaving the channel; Jump on a card shows the message (and closes the panel where it covers the chat); the "pinned a message" line in chat (pin icon, who pinned, "pinned messages" opens the panel in the main chat; plain text in the DM popup), its right-click menu holds Delete (asks first) where the viewer may delete it, as for the welcome row; its "a message" shows the pinned message; forward is not built |
| Polls | not started |
| Mentions | partial: parsed (`<@id>`, `<@&id>`, `@name`, `@everyone`, `@here`, `#channel`) and drawn as chips with names. Not yet: highlighting the row of a message that mentions the viewer, the profile on a click |
| Typing indicator | partial: core tracks who types per channel (5 s expiry, ends on their message, ban or channel delete); drawn as the line above the composer (one, two, three names, then "Several people"). The viewer's own typing goes out from the main message box, the DM popup and the thread panel, at most once per 3 s and channel (D-270) |
| Read state and unread | partial: core keeps unread and mention counters per channel from `ready`, `read_state`, `mention_count`, `channel_activity` and live messages, and marks the main channel read while the window is focused and at the bottom, and an open DM; Mark Unread in the message menu makes a message and every later one unread again, and the channel stays so while it is on screen, until the reader leaves it, sends in it, or comes back to it and a new message arrives; threads and the NEW line not yet; drawn in the sidebar and on the server tabs |
| Webhook, imported and server rows | partial: a webhook's or an import's name shows, group and pin events have their own lines. Not yet: BOT and Imported tags, the webhook's picture, the look of call, welcome and system lines |
| Message context menu / action bar | partial (UI-25): the hover bar (three quick reactions, React, Edit on own messages or Reply on others', Pin or Unpin, Delete, More) and the right-click menu (Add Reaction, Reply, Edit Message, Copy Text, Pin or Unpin Message, Mark Unread, Copy Message Link, Delete Message; icons, and R, T, P, U and Del run Reply, Create Thread, Pin, Mark Unread and Delete while the menu is open; a right click on a web link puts Copy Link and Open Link first), each shown only where the viewer may use it; Alt+click on a message marks it unread; Delete asks first with the message shown (Shift skips the ask, UI-28); the reply bar above the composer with the @ ON / OFF mention toggle, Escape or the close button drops it (UI-26). Create Thread (UI-31) where the server has threads, on a text channel's message that has none yet. Not yet: Forward, Report, Copy Message ID, the menu's quick reaction row; quick reactions are the newest picks padded with the fixed ones |
| Jump to message / permalinks | partial: `jump_to_message` opens a window around any message (`messages/around`), keeps the place across reconnects, scrolls to it and flashes it; the "message no longer exists" notice waits for in-app notices; reply quotes, pin cards, the pinned-message line and message links in chat use it (a link into a thread opens the thread beside its parent; a channel the viewer does not see is left alone); search results call it from their own screen |
| Media gallery | not started |
| NSFW / content consent gate | partial: the viewer's acknowledgement per channel is kept in core (`ready`, `nsfw_ack`); no gate UI yet |
| Drafts and unsent messages across restarts | not started |
| Posting locks with a reason, slow mode | not started |
| Long message as a text file | not started |
| Emoji button in the composer, `:name:` typed in full | not started |
| Unread marks in the list (NEW line, unread bar, jump to present, mark unread) | not started |
| Built-in commands (/shrug, /tableflip, /unflip, /spoiler, /me) | not started |

## Rich content and rendering

| Feature | Status |
| --- | --- |
| Markdown parse + render | partial: parser at parity with the current client on the shared corpus (`owncord-text`, lane E); rendering in lane B. Differences by design: a `:shortcode:` running into a pasted `owncord://` link gives way to the link (the client keeps the emoji when the server has one by that name); unicode emoji are left to the font (O-09), no jumbo emoji-only size yet; a spoiler nested in a spoiler is uncovered with its outer one (the client asks for a second click) |
| Custom emoji and stickers | partial: core reads both lists at each `ready` and keeps them from `emoji_update` / `sticker_update`, with a shortcode lookup; server emoji draw as pictures in messages, the pins panel and reaction chips (first frame only until GIF animation), a shortcode that names none or did not load stays text. they are in the picker ("Server", after Recent), the quick reactions and the `:` list. Not yet: the large size of an emoji-only message, the name on hover, stickers |
| Image attachments, lightbox | partial: pictures in messages as the UI-18 mosaic (one fits 420 x 320 keeping its shape, 2 to 10 in a grid, ten per block) in the main chat and the DM popup, a placeholder while loading, "Image unavailable" with Retry when one fails, a retry by itself after a reconnect; bytes kept on disk per account. Links to images show as a picture after consent (UI-21, D-210). A click on a picture or an admitted image link opens the viewer over the window (UI-22, D-212): the message's pictures with arrows, a thumbnail strip and "n of m", wheel and +/- zoom (50 to 1000%), drag to pan, arrow keys, Escape; a decode for the window size with the row's picture shown until it arrives and Retry when it fails; Save for attachments, Open original for image links, Copy image (Windows) or Copy link for image links (Linux, G-455); it closes when the message or its session goes. Not yet: small previews from the server, GIF play rules, the image right-click menu (Copy Image, Save Image, Copy Link), touch pinch and swipe, Save for images from other sites, pictures of link cards in the viewer |
| Video / audio attachments | partial: audio clips the current client plays inline (MP3, Ogg, Opus, WAV, WebM) get a player row on their file card (UI-19, D-156): play or pause, time, seek bar and a mute toggle; one clip plays at a time on the default output. Videos show as a 16:9 poster with a round play button that opens them in the system's player after a download into the account's cache, a name and size label and a save button (D-157); no frame or length on the poster until phase 4 (O-05) |
| Voice message playback | not started |
| Generic file chips / download | partial: a 420 px card per file (UI-19): type icon, name, size and a download button; the name or the button opens a save dialog in Downloads with a cleaned name, the file streams to a part file and replaces the chosen path only when complete, the card shows the percent while it runs and "Download failed" after a failure; one download per file at a time |
| Link previews (server-built cards) | partial: page cards and YouTube cards from the cards the server built (UI-20, D-158), in the main chat and the DM popup, at most five per message; not yet: the Text & images switches that hide them |
| Link previews (legacy broker path) | partial: the checked fetcher (D-159) and the per-server consent (UI-21, D-210): an item from another site shows only "Load external content from <host>" until the user lets it; the first press on a server asks Cancel (focused), Ask each time, or Load automatically on this server, kept on the saved server; items let one by one last for the run. Links to images load this way and show as a picture (UI-18 rules); on a server without cards (or for a card holding only an image) page links show the UI-20 card filled from the site and YouTube links the video card with the oEmbed title (D-211); a page that gives nothing draws nothing, and one that fails shows its host, "Preview unavailable" and, when the site could not be reached, "Retry preview". Not yet: changing a server's choice later (a settings screen, waiting for a mockup and an owner pick; the client already takes a choice back with `set_external_content(key, None)`) |
| YouTube embed | partial: from the server's card, a title and 16:9 still whose play button opens the browser (O-06, D-158); on a server without cards, after consent, the same card with YouTube's still and its oEmbed title through the broker (D-211) |
| GIF picker | not started |
| Link-chip / trusted domains | partial: links to a channel or message open in the app. Not yet: the "Leaving OwnCord" question, trusted domains, the invite chip |
| Syntax of timestamps, durations | partial: every timestamp style draws. Not yet: region formats, the tooltip, a relative time that keeps counting |
| Colours in code blocks | not started |
| Text and code file preview | not started |
| HEIC, HEIF and TIFF pictures | not started |
| Spoiler cover on pictures and videos | not started |
| Picture menu (Copy Image, Save Image) | not started |
| Link text hidden under its picture | not started |

## Direct messages and groups

| Feature | Status |
| --- | --- |
| 1:1 DMs | partial: core keeps the DM list (from `ready`, `dm_channel_open`/`dm_channel_close`, live messages) with unread counters, and opens or closes a DM over REST. Screens (UI-12): DM tabs left of a labelled Direct button in the bottom bar (avatar with presence, title, "typing…" or the last line, unread count, accent underline on the shown one, x on hover, "+N" menu for the tabs that do not fit with "Close these tabs"); the Direct panel (Chats list, newest first, time, unread, "No direct messages yet"); the popup (380 x 470 by default; open in the main chat, minimise, close, message list and composer, typing line; Esc or a click away minimises; resizable from its top edge, left edge or top-left corner or with the arrow keys, Home resets, the size is kept per server for the app run) that marks read at the bottom; the panel's People tab (members but you, Online and All chips with counts, name search, "Message" opens or creates the DM); below 800 px no tabs or popup and a pick or "Message" opens the DM in the main chat; a DM in the main pane is titled and placeholdered as a DM. The Requests tab (D-136): the waiting requests (sender, held message, time) with Accept, Ignore, Delete… and Block… (the last two confirm), a refusal in the row, the count on the tab and in the Direct button. Not yet: a call button, avatar pictures (letters only), a group's own avatar, an error toast when "Message" is refused, tabs and the popup size saved across restarts |
| Group DMs | partial: core has the routes (create, rename, add, remove, hand on, remove icon, leave) and the group rows' data. Screens (UI-12): the five group event rows as one line each with the current client's words; the member panel instead of the member list while the main pane shows a group (you first, a crown on the owner, presence, Add People, the owner's Remove From Group and Make Group Owner with their confirms); Rename Group and Leave Group (a confirm) and Close DM on a right click of a DM tab or Chats row; Add People picker (search, several picks, the group stays at 10); the new message picker (a "+" in the Direct panel: search, one pick opens the DM, up to eight create a group with an optional name, a refusal shows in the dialog and keeps the picks, D-134); a refusal shows in its dialog or as a notice. Not yet: removable chips for the picks, uploading or removing a group's icon in the UI, a member panel in the popup, a member's profile popup, mute, pin, call and block in the DM menu |
| Message requests | built: core has the data half (D-135): the inbox read at every connection, `dm_request` frames, accept, ignore, delete and block, `DmError::Stale` for a request that already left; the screen is the Direct panel's Requests tab (D-136): sender, held message as plain text, time, Accept, Ignore, Delete… and Block… (the last two confirm with the current client's words), Accept opens the DM, a refusal shows in the row, the tab and the Direct button show the count. Not yet: the inbox's help and Retry lines, the sender's "request pending" notice and call-button hint |
| DM privacy | done: Settings > Privacy & safety sets "Allow direct messages from server members" and "Message requests" on the server |
| Blocking | partial: the blocked users list in Settings > Privacy & safety, with Unblock, and Block on a message request. Not yet: blocking from a profile, folding a blocked user's messages |
| DM calls (ring) | not started |
| People home | partial: the Direct panel's People tab (Online, All, search, Message). Not yet: the full page with who is in voice or playing |
| User notes | not started |
| Profile side panel | not started |
| Pinned conversations | not started |
| Search in the Chats list | not started |

## Threads and forums

| Feature | Status |
| --- | --- |
| Threads | in progress: core knows threads from starter messages, `thread_changed`, the viewer's follows and the list route; creates, renames, archives, locks, deletes, follows and unfollows them, and links a starter message to its thread. Drawn (UI-31): the starter's chip (name, reply count, last reply), which opens the thread in the right panel in place of the members (header with Follow or Following and close, the starter and its reply count above the replies, the thread's own composer with its own draft); leaving the channel, Escape or the thread's deletion closes it. The Create Thread dialog (UI-31): the name starts as the message's first line, a refusal shows in the dialog and keeps the name, and the new thread (or the one someone else started on the same message first) opens in the panel once it arrives. The panel's "…" menu holds Rename, Archive or Unarchive for the thread's starter (not while it is locked), and Lock or Unlock and Delete (asks first) too for whoever may delete others' messages in the channel; the header names the channel and says Archived or Locked, a locked thread has a line in place of its composer for everyone else, an archived one says that sending reopens it, and a deleted starter message says so. Not yet: the idle-period choice (the server's default of a day applies), the thread list |
| Forums | not started |
| Voice-channel status line | not started |
| Followed threads in the sidebar | not started |

## Members, roles, moderation

| Feature | Status |
| --- | --- |
| Member list | partial: core keeps profiles, roles, timeouts and presence; the view model groups members as UI-13 (hoisted roles, then Online, then Offline, role name colours); drawn with group counts, presence dots, the custom status or game line, a speaker for members in voice and offline rows dimmed; no profile popup or folding groups; not yet: a search box, a width that can be dragged and is kept |
| Profile popup / card | not started |
| Own profile edit | partial: Settings > Account (UI-16) edits display name (32, counter), about me (300, counter) and banner colour (five swatches or none) with a live preview card and one Save profile; checks as you type, sends only what changed, says why a save failed, and asks before leaving with unsaved changes; opened from the status menu and the settings nav's Edit profile link; avatar and banner image upload not started |
| Permissions (client-side) | partial: message actions, Create Thread, `@everyone` and roles in the list follow the viewer's rights. Not yet: the locked composer, the rank check for member actions |
| Moderation menus | not started |
| Moderation queue (reports, appeals) | not started |
| Reports (user side) | not started |
| Safety (user side) | not started |
| Channel create/edit/delete | not started |
| Invites manager | not started |
| Profile pictures | not started: letters are drawn |
| Role changes from a profile | not started |
| Channel categories: create, rename, move, delete | not started |
| Channel order, pinned channels | not started |
| Purge messages | not started |
| Join alarm | not started |
| Ban list | not started |

## Presence and activity

| Feature | Status |
| --- | --- |
| Own status | partial: the user bar's status menu (UI-14) sets Online, Idle, Do Not Disturb or Invisible and the custom status line, copies the user ID and opens Edit profile, logs out (UI-17: asks first, then forgets this account's saved password and Auto connect on this PC); changes wait for the server's one-per-10-s budget and a rate-limited one goes again; status durations, "clear after", a message when the server refuses a change and keeping the chosen status across launches not started |
| Auto-idle | done: after ten minutes without input (system-wide on Windows, GNOME and KDE on X11; our own windows elsewhere) an Online becomes an automatic Idle, and the first keystroke, sent message or OS-seen input brings it back; Do Not Disturb, Invisible, a chosen Idle and a status another device set are never touched. Not yet: Wayland `ext-idle-notify-v1`, own speaking in a call as activity |
| Game activity | partial: core keeps game activity from `ready` and `presence`; the member list shows "Playing {game}" |
| Music / listening activity | partial: core keeps listening activity from `ready` and `presence`; not drawn yet |
| Typing, latency | partial: typing tracked and drawn (see Typing indicator); latency not started |
| Streamer mode | partial: the notification rule is built; no switch yet |

## Notifications and unread

| Feature | Status |
| --- | --- |
| Desktop notifications | partial: Linux adapter (replace per channel, click opens the channel) built and tested; Windows toasts (replace per channel by tag, click opens the channel through the `owncord-next://` link) built; the when-to-notify rules (a port of the current client's, D-44) built, tested and wired: live messages, activity and mention rises become popups, a webhook named by its byline and marked BOT; channels of a server that is not the one shown, DMs and threads are not known by name yet; flash and chime planned only; the Settings > Notifications switch turns popups off. Not yet: a silent Windows toast, notices for calls, the Suppress @everyone switch, the default of mentions only |
| Unread badge | partial: sidebar channel rows and server tabs; the count (unread mentions plus every unread direct message, over all signed-in servers) shows on the taskbar (Windows: an overlay with 1 to 9, then "9+"; Linux: the dock's launcher count on KDE Plasma and Ubuntu's dock) and on the tray (a red dot on the icon, the "9+" label beside it on GNOME, the count in the tooltip). The Settings > Notifications switch turns the taskbar badge off (the tray keeps its count). Not yet: a muted DM counting its mentions only, a channel set to "nothing" dropping its mentions, followed threads |
| Taskbar flash / attention | not started |
| Per-channel notification settings | not started |
| Server default notification level | not started |
| Sounds | not started |
| Web push (phone) | out: Android-only (non-goal) |

## Voice (text-less audio rooms)

| Feature | Status |
| --- | --- |
| Join/leave voice channel | partial: a voice channel's row joins it (another row moves the call, the current one does nothing), the voice panel's red button leaves |
| LiveKit transport | done: voice calls run over the LiveKit Rust SDK on Windows and Linux; checked every night against the current web client |
| Mute / deafen | partial: the user bar's mic and deafen buttons with the current client's rules (deafen also mutes, two presses a second), kept per process and sent to the server as `voice_mute` / `voice_deafen` during a call within its budget; a moderator's mute and deafen apply to the call and lock the buttons; keyboard shortcuts not started |
| Roster, speaking rings | partial: participants listed under their voice channel in arrival order, per session. Not yet: speaking rings, the participants' mute and deafen icons in the tree |
| Input processing | not started |
| Output processing | partial: the voices are mixed, with a level per person in the engine. Not yet: the controls for them, saved levels |
| Device selection | partial: microphone and speaker pickers in Settings > Voice & video, with a fallback when a device goes. Not yet: a change during a call, device notices |
| Push-to-talk, global mute/deafen keys | not started |
| Voice E2EE | partial: calls are end-to-end encrypted in the current clients' format, with the Secured chip in the voice panel. Not yet: safety numbers and the trusted keys screens |
| Media server on the client's own loopback (Windows) | open: this client's media stack (libwebrtc) gathers on network adapters only, so a media server that offers only a loopback address (`node_ip: 127.0.0.1`) is not reachable from Windows, where the web client connects; options: let libwebrtc gather on loopback through the SDK's network or port-allocator settings if it exposes them, or document the supported configuration (G-368) |
| Token refresh and reconnect (media) | partial: short retries, and a rejoin after a server restart. Not yet: the current client's five minutes of retries |
| Connection stats / diagnostics | not started |
| Voice widget / dock | partial: voice panel (UI-11) above the user bar: status, call timer, channel name, Secured chip, leave; camera, screen share and music shown dimmed until each feature lands. Not yet: the ping, the narrow-layout call strip |
| Voice channel moderation | not started |
| Listen-only / watch subscriptions | not started |
| Refused joins, moved and disconnected notices | not started |
| Volume and mute per person | not started |
| Voice channel password | not started |
| AFK channel | not started |
| Temporary rooms | not started |
| People count and call timer on a channel | not started |
| Call lines in chat | not started |
| Chat beside the call | not started |

## Video / camera

| Feature | Status |
| --- | --- |
| Camera publish | not started |
| Remote video grid | not started |
| Auto-play cameras, camera flip, stall watchdog | not started |
| Decode capability announce | partial: the client announces VP8. Not yet: the formats the computer can show |

## Screen share and app audio

| Feature | Status |
| --- | --- |
| Start/stop screen share | not started |
| Screen-share audio (app audio) | not started |
| Share music (second audio track) | not started |
| Viewer controls | not started |
| Screen share window hiding (Windows) | out: hides a browser bar that only a web view has; leaving our own windows out of the share picker belongs to Start/stop screen share |
| Share sender stats / delivery | not started |

## Settings

| Feature | Status |
| --- | --- |
| Settings tab: Account | partial: Profile section (UI-16, see Own profile edit); password, two-step sign-in, sessions and account deletion not started |
| Settings tab: Safety | partial: Privacy & safety with the two direct message switches (shown when the server has them; a refused change keeps the server's value) and the blocked users list with Unblock; reports, appeals and other safety panes not started |
| Settings tab: My uploads | not started |
| Settings tab: Appearance | partial: theme tiles (Dark, Neon glow, Midnight, Gunmetal, Light, Match my computer) that apply at once and follow the OS mode; font size, zoom, density, time format, custom themes and the rest not started |
| Settings tab: Accessibility | not started |
| Settings tab: Voice & Video | partial: input and output device pickers (a change applies from the next call); volumes, camera, noise suppression and the rest not started |
| Settings tab: Text & Images | not started |
| Settings tab: Notifications | partial: Desktop notifications and Unread badge switches (On / Off) that apply at once; sounds, taskbar flash and per-channel levels not started |
| Settings tab: Keybinds | partial: read-only list of the working shortcuts (Quick switcher, previous / next channel, close overlay, edit last message) read from the keymap; rebinding, push to talk and global mute and deafen keys not started |
| Settings tab: Streamer mode | not started |
| Settings tab: Advanced | not started |
| Settings tab: Logs | not started |
| Settings tab: About | partial: app version and licence; update check and links not started |
| Settings overlay chrome | partial: window over the app (UI-15) from the user bar's gear, breadcrumb, search over tab names and settings, Escape and X close, nav with the signed-in user, Edit profile link, Log out and version; only built tabs are listed |
| Accent color, zoom | not started |
| Username change, recovery kit, API tokens | not started |
| Sound choices | not started |
| Remembered panel sizes | not started |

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
| Download / save | partial: file cards, audio and video have a save button. Not yet: pictures |
| Voice-message recording | not started |

## Search

| Feature | Status |
| --- | --- |
| Message search | partial: Ctrl+F searches in the top field and opens the UI-32 results panel (scope, sort, filter chips with remove, count, groups by channel, Load more, Up/Down/Enter or a click jumps to the message, and the searching, no results, failed, rate limited, too broad and bad filter states); left: the filter suggestions list under the field (UI-33), the wait in seconds on the rate-limited state (the transport does not surface `Retry-After` yet), and a hit in a thread opens its parent channel without a jump until threads arrive |
| Emoji / member / channel autocomplete | in progress: view model finds the `@`, `#` and `:` token at the caret and ranks members (recent authors first), `@everyone`/`@here` and roles by permission, channels and server emoji as today; the Unicode emoji catalog is built (D-165); the list (UI-30) above the main composer: headed sections (members with avatar, presence and @handle; roles with their color and member count; `@everyone`/`@here` with a note; channels with their type; emoji with their name), Up/Down move, Tab or Enter picks, Escape closes until the token changes; a picked member or role is sent as its id token while its `@name` stays whole, and the picks are kept with the draft. Not yet: the list in the DM popup and the edit field, the edit field turning id tokens back into names |

## Themes, i18n

| Feature | Status |
| --- | --- |
| Themes | partial: the five built-in palettes and Match my computer, picked in Settings > Appearance (D-142); custom themes not started |
| i18n | partial: typed English text table (D-35); Fluent catalogs not started |
| Fonts and emoji assets | not started |

## Updates, diagnostics, crash reporting

| Feature | Status |
| --- | --- |
| Self-hosted updater | not started |
| What's new | not started |
| Client logs | partial: structured logs with a level filter, written to the terminal. Not yet: log files and the Logs tab |
| Diagnostic event log | not started |
| Crash capture | not started |
| Support bundle | not started |
| Metered network | out: Android-only (non-goal) |
| Launch env hygiene | not started |

## OS integration

| Feature | Status |
| --- | --- |
| System tray | partial: Linux (StatusNotifierItem): Show/Hide and Quit, close-to-tray with the window reopened on Show, a launch, a link or the tray host going away; Windows (tray-icon): the same Show/Hide and Quit, left click toggles the window; unread mention count in the tooltip; status and voice items not started, nor are Open Log Folder, the Close to tray switch and the one-time notice |
| Autostart | not started |
| Global shortcuts | not started |
| Deep links | partial: `owncord-next://` message and channel links open the channel (signed-in server, channel in the tree) and bring the window forward, also when the link started the app; jump to the message waits for the message list; invite links only bring the window forward until the registration screen exists; handler registered per user in release builds |
| Single instance | done: a second launch hands its link to the running app and exits (Windows, Linux) |
| Window state | partial: custom top bar with window buttons, minimum size 640x480 (narrow windows fold panels, UI-10); size and position not saved |
| Pop-out windows | not started |
| Clipboard | partial: text is copied and pasted. Not yet: pictures and files |
| External open | partial: links open in the browser and videos in the system's player. Not yet: opening a folder in the file manager |
| Spell check | deferred: after parity (O-07) |
| Share into app | out: Android-only (non-goal) |
| Webview workarounds | out: no web view (non-goal) |
| Game detection | not started |
| Windows media (SMTC) / Linux MPRIS | not started |
| Mobile-only code | out: Android-only (non-goal) |
| Close to tray and Start minimized switches | not started: closing hides to the tray |
| Window kept on a visible monitor | not started |
| Startup failure message | not started |
| Region date and time formats | not started |
| Graphics card choice (Windows) | not started |
