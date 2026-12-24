# Feature parity

Every feature of the current OwnCord desktop client and its status in this
client. A PR that adds or changes a feature gives the new row text in its
description (`docs/contributing.md`, definition of done), and this
file is updated from those in batches. Phase exits are
gated on this file (`docs/history/roadmap.md`).

Status values: `not started`, `in progress`, `done`, `partial: <what is
missing>`, `deferred: <decision>`, `out: <reason>` (decided exclusions,
section 1 non-goals and `docs/decisions/`).

Settings rows are the settings tabs of the current client.

## Sign-in and servers

| Feature | Status |
| --- | --- |
| Connect page, saved server profiles | partial: saved server list with add, edit (name and address), remove and pick (UI-01), online count and response time per server, Remember password and Auto connect. Several servers with Auto connect sign in at launch, each on its own; the certificate question comes before the password (UI-151, D-483) |
| Login form (password) | partial: server address, username and password; saved servers and Remember password (UI-01); Cancel while connecting, and an eye that shows the password. Not yet: own texts for every refusal |
| TOTP second step | done (UI-02): one field for a code or a recovery code, the count of recovery codes left after one is used |
| Register by invite | done: dialog over the sign-in screen (UI-44), opened by its link, by an invite link from outside or in a message, and by "Join with an invite link" (UI-47) |
| Account recovery | done (UI-45) |
| Auto-login / saved credentials | done: Remember password (OS keychain) and Auto connect per saved server (UI-01), signing in with the running session while the server accepts it; a toast says so when the password could not be saved. Without a password store the app offers a sealed file |
| Certificate trust (TOFU) | done: first use and change prompts at sign-in, and for a change while signed in (UI-03, D-243) |
| Reopen the last channel | done: each account's warm start keeps the channel tree, unread counters and last channel, shown at sign-in before the server answers (D-194) |
| Logout / session end | done: Log out with its question (UI-17), a "Signing out" wait while the previous sign-in tears down, and the screens for a session ended elsewhere (UI-46) |
| Session revalidation / ban / kick | done: the server's tab says why the session ended (signed out, banned, signed in elsewhere) with Use here or Sign in again (UI-46) |
| Protocol compatibility check | done: the saved server list and the page of a refused session say which side needs the update (UI-46) |
| Connection banner / reconnect UX | done: a lost connection shows the UI-07 banner with the retry countdown and Retry now (not during an announced restart or busy wait), an announced restart counts down while everything still works, a lost connection dims the messages and words the composer "Message waits until you are back online"; the top bar shows Reconnecting. The waiting text also shows in the message box of the DM popup and the thread panel. Own sentences for no network, no answer and a blocking filter |
| Connection diagnostics | done: Settings > Diagnostics & logs runs six steps (Server, Sign-in, Messages, Microphone, Voice, Media), each with its result and what a failure means; Copy diagnostics (D-227) |
| Server rail + tabs | done: server tabs in the merged top bar (option D) with icons and overflow, a + menu (UI-47), a right click menu (UI-49) and the server menu under the server's name (UI-48) with Mark as read and Notification settings; Hide Muted Channels, Create Category and Server Settings (opens the admin panel in the browser). Invite People and Create Channel; the tabs are ordered by dragging and grouped in folders with a name and colour |
| Server menu / header / banner | partial: the header with the server's icon and name (UI-79) and the menu under it (UI-48) with Hide Muted Channels, Invite People, Create Channel, Create Category and Server Settings; the Invite People, Audit Log and Moderation buttons; the server's welcome message as a bar until it is closed. Not yet: the banner |
| Server icon sync | done: kept on disk, shown before connecting, asked again when the server's hash changes (D-246) |
| Quick switcher (Ctrl+K) | done (UI-09, D-237): the search field's list holds the channels of the open server with their category, its DMs and the other servers, before the user types too, and people by name; unread dot and mention count (a muted one its mentions only); arrows, Enter and Escape; a voice channel is joined |
| Import from the current client | partial: servers, certificate pins, settings, and the volume and mute per person for each server, offered on the connect page (UI-34) and in Settings > Advanced. Not yet: emoji skin tone, member list open, thread panel width, the chat width beside a call and the graphics card choice |
| Add a server while signed in | done (UI-47) |
| Server folders and order | done: by dragging or the tab's menu, folders with a name and colour |
| Waiting for a server that is down | done: at launch each saved server is tried on its own and waited for (UI-151) |
| Notice of a new sign-in | done: Settings > Account names a sign-in that was not reviewed yet (D-223) |
| Feedback card | done (UI-133) |

## Messaging (text channels)

| Feature | Status |
| --- | --- |
| Channel list / sidebar | done: categories, text and voice channels, voice participants, keyboard next/previous, unread channels bright with a pip and a red mention count (UI-13); categories fold on a click and keep what needs the user in view, saved per server; right-click menus on channels (Mark as Read, Mute, Notification Settings, Copy Link) and categories (mark as read, fold, fold all) (UI-36, D-233). Pinned channels (D-239) and followed threads (UI-78). Categories are made, renamed, ordered and deleted, and channels moved, by menu or dragging (UI-111). Channels are made, edited and deleted (UI-109, UI-110). Rows, server tabs, conversations and threads work with the keyboard (D-496) |
| Message list | partial: rich text, grouped by author, day dividers ("Today", "Yesterday", full date), follow-up times on hover, the full date and time on hovering a time, placeholder rows while loading, a welcome line in an empty channel, 10,000-row scroll measured (B5); dates and times as the computer's region writes them (D-238); pictures, files, clips and link cards are drawn. A wheel while older history loads and "Couldn't load messages" with Retry (D-277); Page Up and Page Down scroll it, also from the message box (D-278); text can be selected with the mouse, also across messages, and copied (D-279); tooltips on named links, mentions, channels, times and authors; "in 5 minutes" counts on by itself; a rename shows on older rows too. Shift+Tab picks a message and the arrow keys move, with reply, edit and the menu on keys (UI-143) |
| History fetch, windows, gap fill | done: older and newer pages load while scrolling and a reconnect fills the gap. A failed load offers Retry (D-277) |
| Composer | done: a "+" for what goes into a message besides text (UI-104, today Upload a file), a box of 1 to 10 lines with CJK input (Shift+Enter for a new line), the `@`, `#` and `:` lists (UI-30), the reply bar, a draft per conversation, the emoji button (the UI-27 picker: a pick is typed at the caret, Shift keeps it open), typed `:joy:` shortcodes sent as their emoji (not in code or links, and not one of the server's own), Ctrl+B, Ctrl+I and Ctrl+U put markdown markers around the selection or take them off; the emoji button and the keys work in the main, thread and DM boxes, shortcodes and the keys in the edit field too. Attachments with their tray (UI-23), posting locks with a reason and drafts across restarts work in all three. Slow mode counts down and the characters left show in a ring in the box (UI-52, D-275); typing with nothing selected goes to it (D-278); a message the client did not take says why in a red line over the box. A Send button does what Enter does (UI-125); the emoji button and the sticker row can be hidden. A picked GIF waits over the text and is part of the draft (UI-125). A text over the limit, typed or pasted, goes as message.txt (UI-167). The keys that send stand under the box (UI-168). The microphone button records a voice message (UI-102); a switch in Text & images hides it |
| Optimistic send + retry | partial: a sent message shows at once, waits while offline and is sent again once after a reconnect; one that failed fades and says why, with Retry and Delete (UI-50, D-271); unsent messages are kept sealed on disk and come back after a restart as failed, sent only by Retry (D-272). Not yet: attachments |
| Edit / delete | partial (UI-28): edit in place from the hover bar's Edit, the menu's Edit Message or Up in the empty composer (the newest own message); Enter or the save link saves the trimmed text, Escape or the cancel link closes it, blank text asks to delete instead, text over the limit stays with a note; the field shows mentions by name and saves them as ids; an edit the server refuses, or that was never sent, opens again with its text and a note; not offered where the viewer may not post; delete asks first with the message shown (Shift skips it); bulk deletes applied. An edited message ends with a muted "(edited)" (after its last plain line, else on a line of its own). The mark shows the edit's date on hover. Failures show as toasts; Delete is greyed out with the reason when it can't be used |
| Reactions | done: core keeps per-message totals (exact while history pages load), shows the user's own reaction at once and undoes it if refused; chips under the message (count, the user's own outlined in the accent; a click adds or takes off the user's reaction) built; the picker (UI-27: search, category bar, 8-column grid with headings, the hovered emoji's name; Shift keeps it open, Enter picks the first) from the + chip, the hover bar's React and the menu's Add Reaction; a new emoji past the server's 20 is not sent; hovering a chip names who reacted (UI-27: the viewer first as "(you)", up to four names, then three and "and N others" from the chip's count; read from the server once per count). The server's own emoji are in the picker after Recent. The skin tone is chosen beside the search field (UI-77) and used by picks, the `:` list and typed shortcodes. The arrow keys move through the picker's grid, Enter picks the emoji they are on or else the first; greyed out with the reason when offline, timed out, locked by the channel or at the limit. Recent and the skin tone are kept across restarts |
| Replies, forward, pin | done: core pins and unpins and reads a channel's pins; core sends replies (with or without a ping), keeps the replied-to snippet, redacts it when the parent is deleted and refreshes it when the parent is edited; the reply line above a reply (connector, author by the name of now with its BOT or IMPORTED label, the text as plain words on one line with "Spoiler" for hidden text, "Original message was deleted"; a reply starts its own group) built, a click on it shows the original (in place in the DM popup and the thread panel too); the reply bar (UI-26) built: it closes when its message is deleted, has no @ toggle for the viewer's own, a webhook's or an imported message, and the message replied to is marked while it shows; the pins panel (UI-29): the top bar's pin button opens the channel's pins in a pop-out over the member list, each card with author, date, text and Unpin where the viewer may pin; read again on every pin change in the channel and after a reconnect, closed by Escape, its close button or leaving the channel; Jump on a card shows the message and closes the pop-out; the "pinned a message" line in chat (pin icon, who pinned, "pinned messages" opens the panel in the main chat; plain text in the DM popup), its right-click menu holds Delete (asks first) where the viewer may delete it, as for the welcome row; its "a message" shows the pinned message; a message is forwarded to up to five channels and DMs with a text (UI-101), and shows its place, time and a jump |
| Polls | done (UI-99, UI-100): create from the "+" menu, vote and take it back, live results, end early, time left; in channels, threads and DMs |
| Mentions | done: parsed (`<@id>`, `<@&id>`, `@name`, `@everyone`, `@here`, `#channel`) and drawn as chips with names. A message that mentions the viewer (them, a role they hold, or an honoured `@everyone` or `@here`) is tinted with a yellow bar at its left (D-276). A click opens the profile |
| Typing indicator | partial: core tracks who types per channel (5 s expiry, ends on their message, ban or channel delete); drawn as the line above the composer (one, two, three names, then "Several people"). The viewer's own typing goes out from the main message box, the DM popup and the thread panel, at most once per 3 s and channel (D-270) |
| Read state and unread | done: core keeps unread and mention counters per channel from `ready`, `read_state`, `mention_count`, `channel_activity` and live messages, and marks the main channel read while the window is focused and at the bottom, and an open DM; Mark Unread in the message menu makes a message and every later one unread again, and the channel stays so while it is on screen, until the reader leaves it, sends in it, or comes back to it and a new message arrives; followed threads count too (D-383), are read while their panel is open at the bottom, and stand under their channel with their badge (UI-78, five, then "N more"); drawn in the sidebar and on the server tabs. Read as far as was seen, not on opening; the NEW line, the unread bar with Mark as read, the back-to-newest button with its count (red when a message below mentions the viewer); a conversation opens at the line or where the reader left it (UI-51, D-274) |
| Keyboard shortcuts for reading (mark as read, next unread) | done: next and previous unread channel (Alt+Shift+Up/Down), the channel (Escape) and the server (Shift+Escape) marked as read; Alt+Up/Down in a direct message moves through the direct messages |
| Webhook, imported and server rows | done: rows carry who to name (webhook name with a bot mark and picture, imported name and colour) and the server row kind, a kind from a newer server included; a webhook's name with a BOT label and an imported author's with an IMPORTED label, never grouped with another name on the same account (D-276). The "joined" row with its greeting and Wave button, call rows in green or red, and an unknown kind's own sentence (D-277); the webhook's own picture shows |
| Message context menu / action bar | partial (UI-25): the hover bar (three quick reactions, React, Edit on own messages or Reply on others', Pin or Unpin, Delete, More) and the right-click menu (Add Reaction, Reply, Edit Message, Copy Text (Copy for the selected part of a message), Pin or Unpin Message, Mark Unread, Copy Message Link, Delete Message, and Copy Message ID with Developer mode on; icons, and R, T, P, U and Del run Reply, Create Thread, Pin, Mark Unread and Delete while the menu is open; a right click on a web link puts Copy Link and Open Link first), each shown only where the viewer may use it; Alt+click on a message marks it unread; Delete asks first with the message shown (Shift skips the ask, UI-28); the reply bar above the composer with the @ ON / OFF mention toggle, Escape or the close button drops it (UI-26). Create Thread (UI-31) where the server has threads, on a text channel's message that has none yet. Report on somebody else's message, after Delete Message. Forward (UI-101). Not yet: the menu's quick reaction row; quick reactions are the newest picks padded with the fixed ones |
| Jump to message / permalinks | done: `jump_to_message` opens a window around any message (`messages/around`), keeps the place across reconnects, scrolls to it and flashes it; a jump that does not land says why in a toast; reply quotes, pin cards, the pinned-message line and message links in chat use it (a link into a thread opens the thread beside its parent; a channel the viewer does not see is left alone); search results use it too, in threads as well |
| Media gallery | done (UI-98): pictures, videos and files of a channel in a big window, by month, with name search, sender filter, order and jump to the message |
| NSFW / content consent gate | done (UI-112, D-340): an age-restricted channel shows the question in place of the chat and loads nothing before the answer; the server keeps the answer and the viewer's other devices follow; a line above the chat takes it back; the channel's row carries a mark |
| Drafts and unsent messages across restarts | partial: drafts with their mentions and reply, and unsent messages, kept sealed on disk (D-272, D-273). Not yet: a draft's files |
| Posting locks with a reason, slow mode | done: the composer is read-only and says why (no permission, announcement channel, timeout, new-member wait with a countdown, voice text chat off); slow mode counts down (UI-52, D-275) |
| Long message as a text file | done (UI-167): typed or pasted, as message.txt |
| Emoji button in the composer, `:name:` typed in full | done |
| Unread marks in the list (NEW line, unread bar, jump to present, mark unread) | done (UI-51, D-274) |
| Built-in commands (/shrug, /tableflip, /unflip, /spoiler, /me) | done (UI-103): a "/" in an empty box lists them, the message is rewritten as it is sent; /spoiler and /me without text stay in the box and say so |

## Rich content and rendering

| Feature | Status |
| --- | --- |
| Markdown parse + render | partial: parser at parity with the current client on the shared corpus (`owncord-text`, lane E); rendering in lane B. Differences by design: a `:shortcode:` running into a pasted `owncord://` link gives way to the link (the client keeps the emoji when the server has one by that name); unicode emoji are left to the font (O-09), no jumbo emoji-only size yet; a spoiler nested in a spoiler is uncovered with its outer one (the client asks for a second click) |
| Custom emoji and stickers | done: core reads both lists at each `ready` and keeps them from `emoji_update` / `sticker_update`, with a shortcode lookup; server emoji draw as pictures in messages, the pins panel and reaction chips (animated ones play, with a switch in Text & images), a shortcode that names none or did not load stays text; a message of only emoji is drawn large; the name shows on hover; they are in the picker ("Server", after Recent), the quick reactions and the `:` list. A sticker message shows its image (160 px, name on hover), animated ones play (D-218), or "Deleted sticker: name", and a reply quotes it as "Sticker: name" (D-216). The sticker picker is a tab of the message box's popup (UI-124): search by name or related emoji, the last 8 sent, then all; a pick is sent at once, with the reply |
| Image attachments, lightbox | partial: pictures in messages as the UI-18 mosaic (one fits 420 x 320 keeping its shape, 2 to 10 in a grid, ten per block) in the main chat and the DM popup, a placeholder while loading, "Image unavailable" with Retry when one fails, a retry by itself after a reconnect; bytes kept on disk per account. Links to images show as a picture after consent (UI-21, D-210). A click on a picture or an admitted image link opens the viewer over the window (UI-22, D-212): the message's pictures with arrows, a thumbnail strip and "n of m", wheel and +/- zoom (50 to 1000%), drag to pan, arrow keys, Escape; a decode for the window size with the row's picture shown until it arrives and Retry when it fails; a click zooms to 300% and back, the neighbours load ahead; Save, Open original for image links, Copy image (Windows) or Copy link for image links (Linux, G-455); it closes when the message or its session goes. A right click has Copy Image (Windows), Copy Link, Open Link and Save Image; a picture marked as a spoiler is covered until clicked and left out of the viewer's steps (D-215). A big picture loads as the server's preview in the message and whole in the viewer; HEIC, HEIF and TIFF show through their preview (D-217). GIFs play while on screen and stop after ten seconds, with play and pause buttons (UI-24, D-218). Text & images > Animate GIFs off, or reduced motion, plays them only under the pointer. A picture that can never show has its name and Save Image in its box (D-492). Not yet: touch pinch and swipe, pictures of link cards in the viewer |
| Video / audio attachments | partial: audio clips the current client plays inline (MP3, Ogg, Opus, WAV, WebM) get a player row on their file card (UI-19, D-156): play or pause, time, seek bar and a mute toggle and a volume bar; one clip plays at a time on the default output. Videos show as a 16:9 poster with a round play button that opens them in the system's player after a download into the account's cache, a name and size label and a save button (D-157); no frame or length on the poster until phase 4 (O-05). Clips of any length play (D-494). A marked video is covered with its name until a click (D-492) |
| Voice message playback | done (UI-102, D-470): waveform, time left, moving by press or drag, 1x, 1.5x and 2x at the same pitch |
| Generic file chips / download | partial: a 420 px card per file (UI-19): type icon, name, size and a download button; the name or the button opens a save dialog in Downloads with a cleaned name, the file streams to a part file and replaces the chosen path only when complete, the card shows the percent while it runs and "Download failed" after a failure; one download per file at a time |
| Link previews (server-built cards) | partial: page cards and YouTube cards from the cards the server built (UI-20, D-158), in the main chat and the DM popup, at most five per message; Settings > Text & images hides page cards, video cards or linked pictures (D-222) |
| Link previews (legacy broker path) | partial: the checked fetcher (D-159) and the per-server consent (UI-21, D-210): an item from another site shows only "Load external content from <host>" until the user lets it; the first press on a server asks Cancel (focused), Ask each time, or Load automatically on this server, kept on the saved server; items let one by one last for the run. Links to images load this way and show as a picture (UI-18 rules); on a server without cards (or for a card holding only an image) page links show the UI-20 card filled from the site and YouTube links the video card with the oEmbed title (D-211); a page that gives nothing draws nothing, and one that fails shows its host, "Preview unavailable" and, when the site could not be reached, "Retry preview". Settings > Text & images > Reset takes the choices back, so each server asks again (D-222) |
| YouTube embed | done on Windows: the server's card or, after consent, the site's; Play opens YouTube's player in the card (UI-81, D-455), with full screen and a link to the browser. On Linux Play opens the browser |
| GIF picker | done: a tab of the message box's popup (UI-124, D-350, D-351): popular, search, more while scrolling, Favorites with the star or F; a pick waits over the text or goes out at once by a setting; Ctrl+G. The provider's site needs the user's consent first. A star on a GIF in a message saves it |
| Link-chip / trusted domains | partial: links to a channel or message open in the app. A named link asks before it leaves OwnCord (D-493, UI-140); a site can be trusted from the question and is listed in Text & images with Remove (UI-141). Not yet: the invite chip |
| Syntax of timestamps, durations | done: every timestamp style, region formats, the tooltip and a relative time that keeps counting (D-238) |
| Colours in code blocks | not started |
| Text and code file preview | not started |
| HEIC, HEIF and TIFF pictures | done: shown through the server's preview (D-217) |
| Spoiler cover on pictures and videos | done: pictures (D-215) and videos (D-492) |
| Picture menu (Copy Image, Save Image) | done (UI-24): Copy Image on Windows, Copy Link, Open Link and Save Image |
| Link text hidden under its picture | not started |

## Direct messages and groups

| Feature | Status |
| --- | --- |
| 1:1 DMs | partial: core keeps the DM list (from `ready`, `dm_channel_open`/`dm_channel_close`, live messages) with unread counters, and opens or closes a DM over REST. Screens (UI-12): DM tabs left of a labelled Direct button in the bottom bar (avatar with presence, title, "typing…" or the last line, unread count, accent underline on the shown one, x on hover, closed by a middle click, Delete or Backspace too, arrow keys move between them, kept per server across restarts (D-236), "+N" menu for the tabs that do not fit with "Close these tabs"); the Direct panel (Chats list, UI-53: search, Pinned and Recent, time, unread, activity, member count, marks for the shown one and for a tab, an x on hover with Shift+click to skip the question, "No direct messages yet"); the popup (380 x 470 by default; open in the main chat, minimise, close, message list and composer, typing line; Esc or a click away minimises; resizable from its top edge, left edge or top-left corner or with the arrow keys, Home or a double click on an edge resets, the size is kept per server for the app run) that marks read at the bottom; the panel's People tab (members but you; Online, All, In voice and Playing chips with counts; search by name or username; the voice channel someone is in with Join; the row or "Message" opens or creates the DM); below 800 px no tabs or popup and a pick or "Message" opens the DM in the main chat; a DM in the main pane is placeholdered as a DM, and it and the popup have the two-line header (UI-54: picture, name, presence and activity, or a group's members; a click on a group's name renames it). The Requests tab (D-136): the waiting requests (sender, held message, time) with Accept, Ignore, Delete… and Block… (the last two confirm), a refusal in the row, the count on the tab and in the Direct button. A DM's menu also has Mark As Read (while unread), Mute and Pin or Unpin Conversation; a DM or group that goes away while it is open says why (D-234). A muted conversation is dimmed with a grey count, a mention brightens it; a group's message box says "Message {name}" without the "@"; a call button in the header. People's and groups' own pictures (D-310). Not yet: the popup size saved across restarts |
| Group DMs | partial: core has the routes (create, rename, add, remove, hand on, remove icon, leave) and the group rows' data. Screens (UI-12): the five group event rows as one line each with the current client's words; the member panel instead of the member list while the main pane shows a group (you first, a crown on the owner, presence, Add People, the owner's Remove From Group and Make Group Owner with their confirms); Rename Group and Leave Group (a confirm) and Close DM on a right click of a DM tab or Chats row; Add People picker (the group stays at 10); the new message picker (a "+" in the Direct panel: one pick opens the DM, up to nine create a group with an optional name, a refusal shows in the dialog and keeps the picks, D-134); both with search by name or username, removable chips, the status in words and arrow keys (UI-55, D-372); a refusal shows in its dialog or as a toast. The group's icon can be changed and removed. Not yet: a member panel in the popup, call and block in the DM menu |
| Message requests | done: core has the data half (D-135): the inbox read at every connection, `dm_request` frames, accept, ignore, delete and block, `DmError::Stale` for a request that already left; the screen is the Direct panel's Requests tab (D-136): sender, held message as plain text, time, Accept, Ignore, Delete… and Block… (the last two confirm with the current client's words), Accept opens the DM, a refusal shows in the row, the tab and the Direct button show the count; the tab also has the help line, the line for a list that is being read, could not be read (with Retry) or may be old, and one for what the last decision did. The sender sees a notice above the composer and on the Call button |
| DM privacy | done: Settings > Privacy & safety sets "Allow direct messages from server members" and "Message requests" on the server |
| Blocking | done: the blocked users list in Settings > Privacy & safety, with Unblock; core keeps the list live (D-174); block and unblock from a profile and the member menu; a blocked person's messages are folded in channels, threads and direct messages, search hits, reply quotes and DM previews read "Blocked message", and the message box in a DM with them is locked |
| DM calls (ring) | partial: ring, answer, decline, missed and refused calls with the server's limits (D-300); the call card, the panel above the chat, ring sounds and notifications (UI-62, UI-63, D-307); a mark on the DM's row and tab; Call in the DM's header and the People tab. Not yet: join with video |
| People home | partial: the Direct panel's People tab (Online, All, In voice, Playing, search, Join, Message, Call). A full page is not planned (owner pick, 2026-12-22) |
| User notes | done: the note on the profile card (UI-83) |
| Profile side panel | done (UI-87), beside a direct message. Not yet: Report in it |
| Pinned conversations | done (UI-53) |
| Search in the Chats list | done (UI-53) |

## Threads and forums

| Feature | Status |
| --- | --- |
| Threads | done: core knows threads from starter messages, `thread_changed`, the viewer's follows and the list route; creates, renames, archives, locks, deletes, follows and unfollows them, and links a starter message to its thread. Drawn (UI-31): the starter's chip (name, reply count, last reply), which opens the thread in a column between the chat and the member list, which stays (header with Follow or Following and close, the starter and its reply count above the replies, the thread's own composer with its own draft); leaving the channel, Escape or the thread's deletion closes it. The Create Thread dialog (UI-31): the name starts as the message's first line, a refusal shows in the dialog and keeps the name, and the new thread (or the one someone else started on the same message first) opens in the panel once it arrives. The panel's "…" menu holds Rename, Archive or Unarchive for the thread's starter (not while it is locked), and Lock or Unlock and Delete (asks first) too for whoever may delete others' messages in the channel; the header names the channel and says Archived or Locked, a locked thread has a line in place of its composer for everyone else, an archived one says that sending reopens it, and a deleted starter message says so. "Hide after inactivity" in that menu sets the idle period (UI-75), and the pin button drops the thread's pinned messages over it (UI-76). The panel's left edge can be dragged and its width is kept; a starter message outside the loaded window is read on its own. The Threads button in the top bar lists open and archived threads by page and opens one beside the chat (UI-80) |
| Forums | done: forum screen with the four layouts, order, tag filter, guidelines and older posts; a post's tags, New Post with tags and files, forum settings in Edit Channel |
| Voice-channel status line | done: shown as a quote under the channel, written there by whoever is in it (D-302, UI-65) |
| Followed threads in the sidebar | done (UI-78) |

## Members, roles, moderation

| Feature | Status |
| --- | --- |
| Member list | partial: core keeps profiles, roles, timeouts and presence; the view model groups members as UI-13 (hoisted roles, then Online, then Offline, role name colours); drawn with group counts, presence dots, the custom status or game line, a speaker for members in voice and offline rows dimmed; a name opens the profile card (UI-83); the menu has Profile, Mention, Message, Call, Join, Copy User ID and Block. A search box, the voice room of a member with Join, the phone mark on the status dot and the song line. Not yet: folding groups, a width that can be dragged and is kept |
| Profile popup / card | done (UI-83), with Message, Call, Mention, Block and the note; opened from mentions, names above messages, the member list, voice room members and the DM header. Roles are added and removed from the card. Not yet: Report and the other moderation buttons in the card |
| Own profile edit | done: Settings > Account (UI-16) edits display name (32, counter), about me (300, counter) and banner colour (five swatches, none, or any colour as #rrggbb or with sliders, D-228) with a live preview card and one Save profile; checks as you type, sends only what changed, says why a save failed, and asks before leaving with unsaved changes; opened from the status menu and the settings nav's Edit profile link; a profile picture and banner can be uploaded, cropped and removed |
| Permissions (client-side) | partial: message actions, Create Thread, `@everyone` and roles in the list and the locked composer follow the viewer's rights (D-263, UI-52). Not yet: the rank check for member actions |
| Moderation menus | done (UI-118): a person's menu has Report, Change nickname, Warn, Time out and End the timeout, Log out everywhere, Roles, and Ban with a length and deleting recent messages |
| Moderation queue (reports, appeals) | done (UI-116, UI-118): the Moderation button for who may moderate members, both tabs with filters, evidence, notes, taking and closing, history, deciding an appeal, and warn, time out, remove message, log out everywhere and ban from a report |
| Reports (user side) | done: Report in the message menu opens a window with what (the message or one of its files), why and details; a person can be reported from their menu. My reports in the settings lists each report and how it ended |
| Safety (user side) | done: Account standing, Moderation history with appeals (send, state, answer, withdraw) and My reports in Privacy & safety; a bar under the top bar shows every warning not acknowledged yet, from every signed-in server (UI-119) |
| Channel create/edit/delete | done: create (UI-109) with type, name, topic, category and a preview in the list; edit (UI-110) name, topic, category, slow mode, age-restricted, and for voice also user and video limit, text chat, password, join to create; delete asks first; "No channels yet" (UI-113) |
| Invites manager | done (UI-108): the button, the entries in the server's and a channel's menu, a link to copy at once, new links with an end and a number of uses, copy and revoke |
| Profile pictures | done: people's, webhooks' and groups' pictures everywhere a person is drawn, as the server's still, playing while the row is hovered (always on a card), never with reduced motion; a picture on another site follows the consent for such content (D-310). Own picture: upload, crop, remove in Settings > Account |
| Role changes from a profile | done (UI-83): from the card and a person's menu |
| Channel categories: create, rename, move, delete | done (UI-111, D-341): in the server menu and a category's menu, by right; a name that is taken or too long keeps the dialog open; deleting asks first and keeps the channels; dragging a category follows; empty ones show in the server's order with "No channels here yet" |
| Channel order, pinned channels | done: Pin to Top and Unpin in the menu of text and voice channels, the Pinned group at the top of the sidebar in pin order (D-239, UI-36); a refused pin shows a toast. Channels move with Move Up and Move Down or by dragging, also to another category; it shows at once and goes back when the server refuses (UI-111, D-342) |
| Purge messages | done: in the channel menu, 1 to 100 of the newest messages |
| Join alarm | done (UI-119): a bar with the one-hour lockdown, the server's members page and Dismiss |
| Ban list | done: under the member list for who may ban, with Unban |

## Presence and activity

| Feature | Status |
| --- | --- |
| Own status | partial: the user bar's status menu (UI-14) sets Online, Idle, Do Not Disturb or Invisible and the custom status line, copies the user ID and opens Edit profile, logs out (UI-17: asks first, then forgets this account's saved password and Auto connect on this PC); changes wait for the server's one-per-10-s budget and a rate-limited one goes again; status durations, "clear after", and the chosen status is kept across launches. Not yet: a message when the server refuses a change |
| Auto-idle | done: after ten minutes without input (system-wide on Windows, GNOME and KDE on X11; our own windows elsewhere) an Online becomes an automatic Idle, and the first keystroke, sent message or OS-seen input brings it back; Do Not Disturb, Invisible, a chosen Idle and a status another device set are never touched. Speaking in a call counts as activity. Not yet: Wayland `ext-idle-notify-v1` |
| Game activity | done: known games and launchers, own names, hidden games, own programs (UI-128); a game under a name with how long it runs (UI-166) |
| Music / listening activity | done: shown as "Listening to {song}" in the direct messages, the People views, the profile card and the member list |
| Typing, latency | done: typing tracked and drawn (see Typing indicator); the sign-in page shows the server's response time and a call shows its ping |
| Streamer mode | done: by hand, while sharing a screen, while OBS Studio, Streamlabs or XSplit runs; covers addresses, invite links, IPs, 2FA and recovery codes, and quiets notifications (UI-127) |

## Notifications and unread

| Feature | Status |
| --- | --- |
| Desktop notifications | partial: Linux adapter (replace per channel, click opens the channel) built and tested; Windows toasts (replace per channel by tag, click opens the channel through the `owncord-next://` link) built; the when-to-notify rules (a port of the current client's, D-44) built, tested and wired: live messages, activity and mention rises become popups, a webhook named by its byline and marked BOT; channels, DMs and threads are known by name on every signed-in server, a DM passes every level and a thread notifies as its parent does; shown without the OS sound; on Wayland a click hands over the desktop's activation token, so the window comes to the front (D-235); the Settings > Notifications switches turn popups off and suppress @everyone and @here; incoming and missed calls |
| In-app toasts | done (UI-35, D-230): cards with an icon in the bottom right corner; information, success and warning leave after 5 s, errors stay until closed, hover holds, repeats count, five at most, optional second line and button |
| Unread badge | done: sidebar channel rows and server tabs; the count (unread mentions, followed threads' included, plus every unread direct message, over all signed-in servers; a muted DM counts its mentions only, a channel set to "nothing" none, D-234) shows on the taskbar (Windows: an overlay with 1 to 9, then "9+"; Linux: the dock's launcher count on KDE Plasma and Ubuntu's dock) and on the tray (a red dot on the icon, the "9+" label beside it on GNOME, the exact count in the tooltip). The Settings > Notifications switch turns both off |
| Taskbar flash / attention | done: the taskbar button (Windows) or the window's urgency hint (X11) for what alerts you while the app is not in front; its own switch, which is not shown on Wayland because a window cannot ask for attention there |
| Per-channel notification settings | partial (D-232): a level per channel, mutes for 15 minutes to 24 hours or until turned off that end by themselves, kept per server and taken over from the current client; set from the channel's menu (UI-36), a muted row is dimmed, and Settings > Notifications lists both and takes them back (UI-37) |
| Server default notification level | done (D-232): the admin's default for the server or a channel makes the global level quieter, never louder; Settings names it in the server's row; an own level per server or channel goes over it |
| Sounds | partial (UI-37, D-231): message and mention chimes; your own and others' joins and leaves, a moderator's move, mute and deafen, a call that drops and comes back; Modern and Classic style, one volume, a switch and a play button per sound, on the chosen output device; silent on Do Not Disturb and while deafened. Incoming call, ringback and push-to-talk ticks too. Not yet: stream sounds |
| Web push (phone) | out: Android-only (non-goal) |

## Voice (text-less audio rooms)

| Feature | Status |
| --- | --- |
| Join/leave voice channel | partial: a voice channel's row joins it (another row switches once the server accepts it, a refused one keeps the call; the current one does nothing), the voice panel's red button leaves; a join is given up after 15 s without an answer; a channel with a password asks for it in a dialog (UI-59) |
| LiveKit transport | partial: audio, camera and shared screen over the LiveKit Rust SDK with our pinned TLS |
| Mute / deafen | done: the user bar's mic and deafen buttons with the current client's rules (deafen also mutes, two presses a second), the keyboard shortcuts (D-303), remembered across restarts and sent to the server as `voice_mute` / `voice_deafen` during a call within its budget; a moderator's mute and deafen apply to the call and lock the buttons; a microphone the server took away is sent again once allowed |
| Roster, speaking rings | partial: participants listed under their voice channel in arrival order, per session; everyone's speaking ring (the media server's detection, or the ring a member reports for itself); one mute or deafen icon per person, red by a moderator (UI-56) |
| Input processing | done: echo cancellation, noise suppression, enhanced suppression (RNNoise), automatic gain, the input volume and the voice gate with manual or automatic sensitivity run, are saved and imported, and are set in Voice & video over a live level bar (UI-60). The current client's extra speech detector is not offered (D-258) |
| Output processing | partial: volume per person 0 to 200 %, saved per server on the device, with a volume menu on each person that also mutes them for this user (UI-57); the output volume |
| Device selection | done: input and output pickers in Settings, the default followed, another device taken when the one in use goes away, and a toast for what went wrong |
| Push-to-talk, global mute/deafen keys | done: Windows, X11 and Wayland, with a release delay, tick sounds and a fallback when the key cannot be seen (D-303, D-304, D-308) |
| Voice E2EE | done: room keys, verified announces, key switches and pinned peer keys as the current client; shields, safety numbers, trusted keys and the warning for a changed key (D-306, UI-67) |
| Media server on the client's own loopback (Windows) | open: this client's media stack (libwebrtc) gathers on network adapters only, so a media server that offers only a loopback address (`node_ip: 127.0.0.1`) is not reachable from Windows, where the web client connects; options: let libwebrtc gather on loopback through the SDK's network or port-allocator settings if it exposes them, or document the supported configuration (G-368) |
| Token refresh and reconnect (media) | done: the token is refreshed every four minutes; a lost room is joined again for five minutes; a call the server dropped while the connection was away, or for a restart, is joined again |
| Connection stats / diagnostics | done: the connection card with ping, graph, traffic and totals, and Room Info (UI-66) |
| Voice widget / dock | partial: voice panel (UI-11) above the user bar: status, call timer, channel name, Secured chip, ping, leave; camera button; screen share button on Windows, music button, a bar while listening to music (UI-160); the narrow layout's call strip in the bottom bar (UI-10); tiles in the call view (UI-68) |
| Voice channel moderation | done: mute, deafen, move (also by dragging) and disconnect, each with its outcome (D-301, UI-64) |
| Listen-only / watch subscriptions | done: a call is joined without a microphone; whose screen is watched and whose music is heard goes to the server, and who watches and listens is shown (UI-158, UI-160) |
| Refused joins, moved and disconnected notices | partial: toasts for a refused join, a move, a disconnect and device trouble. Not yet: the reason for a disconnect and how long to wait |
| Volume and mute per person | done (UI-57) |
| Voice channel password | partial: the password prompt on joining (UI-59). Not yet: the lock mark on the channel; it is set in Edit Channel (UI-110) |
| AFK channel | done: marked in the list, the microphone is locked in it |
| Temporary rooms | done (UI-114): the marks Create and Temp, and Edit Room for who made it |
| People count and call timer on a channel | done (UI-65, D-305) |
| Call lines in chat | done: started, missed and ended calls with their length, and Join while the call runs |
| Chat beside the call | done (UI-69) |

## Video / camera

| Feature | Status |
| --- | --- |
| Camera publish | done: on and off with a preview first, device picker, quality up to the camera's own, several sizes sent, mirror, and the reason when it cannot start or stops (UI-72, UI-73) |
| Repair data for video | not started: the server's switch is read and not yet applied |
| Remote video grid | done: Stage and Grid, tile sizes, pin, focus, full screen, View menu and people strip (UI-68, UI-70) |
| Auto-play cameras, camera flip, stall watchdog | partial: Automatically play cameras (UI-73). Not yet: the camera flip and the stall watchdog |
| Decode capability announce | done: received formats follow what the PC can decode (VP8, H.264, VP9); the format to send is a setting and changes during a call |

## Screen share and app audio

| Feature | Status |
| --- | --- |
| Start/stop screen share | partial: picker (UI-156), card while sharing (UI-157) and settings (UI-161) on Windows; a screen or window goes into the call through the software encoders, in four qualities, two modes and 15 to 60 pictures a second, slowed down while nobody watches. Not yet: Linux, the graphics card's encoder |
| Screen-share audio (app audio) | done on Windows: the sound of the shared window's app, or of everything but this app with a whole screen; the viewer has its volume (UI-158) |
| Share music (second audio track) | done: app picker (UI-161), a tile and a bar for listeners with a volume (UI-160) |
| Viewer controls | done: size and rate, who watches, volume, zoom and pan with a map (UI-158), pop-out, mini player (UI-159) |
| Screen share window hiding (Windows) | out: hides a browser bar that only a web view has; leaving our own windows out of the share picker belongs to Start/stop screen share |
| Share sender stats / delivery | not started |

## Settings

| Feature | Status |
| --- | --- |
| Settings tab: Account | done: Profile section (UI-16, see Own profile edit), username, two-factor with QR code and recovery codes, recovery kit, password, signed-in devices, API tokens, sign out everywhere and account deletion (UI-41, D-223), "Show me as" and message retention (D-229); a notice names a sign-in that was not reviewed yet |
| Settings tab: Safety | done: Privacy & safety with the two direct message switches (shown when the server has them; a refused change keeps the server's value) and the blocked users list with Unblock; Account standing, Moderation history with appeals and My reports above them |
| Settings tab: My uploads | done: storage used with a bar, Newest or Largest, file name search, a row per file with thumbnail, size, date and place, Remove with a question, Load more (UI-42, D-225) |
| Settings tab: Appearance | done: a sample chat on top that follows every change, theme tiles (Dark, Neon glow, Midnight, Gunmetal, Light, Match my computer) that apply at once and follow the OS mode, accent colour (presets or a typed hex), font size and chat density Cosy, Compact and Log (D-221), zoom level with Ctrl +, Ctrl - and Ctrl 0 (D-224), time and date format (D-229); 'Your themes' lists the user's own themes: use, copy, import, export, delete, and an editor (UI-126) |
| Settings tab: Accessibility | done: Reduce motion and Sync with OS, High contrast, Large font, Always underline links, Saturation, Role colors; each applies at once (D-220). Text size shows the size in use, set in Appearance |
| Settings tab: Voice & Video | done: input and output device pickers (a change applies at once, also in a call), input and output volume, input sensitivity and microphone processing (UI-60); input mode and the push-to-talk key; camera (UI-73). Screen share (UI-161) |
| Settings tab: Text & Images | done: Link preview, Show embeds, Inline attachment preview and Reset external content consent (D-222); Animate GIFs (D-218). Animate emoji, Send GIFs right away, trusted sites, and switches for the GIF, emoji, sticker, poll and microphone buttons |
| Settings tab: Notifications | partial: Desktop notifications, Flash taskbar, Suppress @everyone and @here and Unread badge switches; sound volume, style and tiles (UI-37); the global level (Only @mentions at first), the level of the server on screen, muted channels and channels with their own level; on Windows a System notification permission row says Allowed or Blocked and opens the system's settings (D-235); all apply at once |
| Settings tab: Keybinds | partial: the voice keys can be picked and tested; the other shortcuts are listed, also over the chat with Ctrl+/ (UI-142), but cannot be changed |
| Settings from the sign-in page | done: a gear on the sign-in page opens Settings |
| Settings tab: Streamer mode | done (UI-127) |
| Settings tab: Advanced | done: import from the current client again (shown while it has servers), Close to tray, Developer mode, Clear image cache, Clear log files and Clear all cache & restart; launch on login and start minimized. Share the game you play and Your games (UI-128) |
| Settings tab: Logs | done (UI-43): connection test, log view with a level filter and a recording level, Copy all, Clear, Open log folder, event log switch. Save report, and how the last run ended |
| Settings tab: About | done: version, updates, history, licence, source and library notices (UI-131) |
| Settings overlay chrome | partial: window over the app (UI-15) from the user bar's gear, breadcrumb, search over tab names and settings, Escape and X close, nav with the signed-in user, Edit profile link, Log out and version; only built tabs are listed. Settings search covers labels, headings and notes, marks hits and scrolls to the first; Ctrl+F, first Esc clears (D-228) |
| Accent color, zoom | done (D-221, D-224) |
| Username change, recovery kit, API tokens | done (UI-41) |
| Sound choices | done (UI-37) |
| Remembered panel sizes | partial: a hidden member list stays hidden (D-236), the thread panel keeps its width. Not yet: the member list and the sidebar |

## Admin panel

| Feature | Status |
| --- | --- |
| Full admin panel | out: opens in the browser (non-goal) |
| Inline admin-lite | not started |
| Developer mode | partial: Copy Message ID in the message menu; the other Copy ID entries not started |

## Uploads and files

| Feature | Status |
| --- | --- |
| Upload | partial: everything under the UI (D-213) and its screens (UI-23, D-214) in the main composer, the DM popup and the thread panel: the "Upload a file" row of the "+" (UI-104) with the system's file picker, also on Ctrl+Shift+U, the tray (thumbnail or file icon, progress, spoiler toggle, Retry, remove), the error bar with every refusal, the drop zone, pasted pictures and copied files, sending text with files also while they upload, and the waiting message with its progress and Cancel upload, or the line of a failed message (UI-50) with the reason, Retry and Delete. Files copied in a Linux file manager paste only when it offers `file://` text (G-570). Not yet: a long paste or a too long message as a file, reading the draft's files back after a restart |
| Attachment TTL | partial: an upload older than five sixths of the server's limit goes up again before it is sent (D-213), shown as a running upload |
| Download / save | done: files, clips, videos and pictures; on Windows a saved file carries the "from the internet" mark |
| Voice-message recording | done (UI-102, D-471): from the microphone button in the message box |

## Search

| Feature | Status |
| --- | --- |
| Message search | partial: Ctrl+F searches in the top field and opens the UI-32 results panel (scope, sort, filter chips with remove, count, groups by channel, Load more, Up/Down/Enter or a click jumps to the message, and the searching, no results, failed, rate limited, too broad and bad filter states); a list under the field completes the filter being typed (members, channels, fixed values) and offers the filter words (UI-33: Tab or a click completes, Enter searches); a hit from a blocked user reads "Blocked message"; hits show the BOT and Imported labels, and a jump that does not land says why, a hit in a thread opens the thread and jumps there; left: the wait in seconds on the rate-limited state (the transport does not surface `Retry-After` yet) |
| Emoji / member / channel autocomplete | in progress: view model finds the `@`, `#` and `:` token at the caret and ranks members (recent authors first), `@everyone`/`@here` and roles by permission, channels and server emoji as today; the Unicode emoji catalog is built (D-165); the list (UI-30) above the message box of the main pane, the thread panel and the DM popup: headed sections (members with avatar, presence and @handle; roles with their color and member count; `@everyone`/`@here` with a note; channels with their type; emoji with their name), Up/Down move, Tab or Enter picks, Escape closes until the token changes; a picked member or role is sent as its id token while its `@name` stays whole, and the picks are kept with the draft. Not yet: a list in the edit field |

## Themes, i18n

| Feature | Status |
| --- | --- |
| Themes | done: the five built-in palettes and Match my computer (D-142); custom themes from a file, a copy or an editor with a colour picker, a preview and a background picture with dimming and blur, with a 15 second trial and Ctrl+Shift+Backspace as the way out (UI-126, D-352) |
| i18n | partial: typed English text table (D-35); Fluent catalogs not started |
| Fonts and emoji assets | not started |

## Updates, diagnostics, crash reporting

| Feature | Status |
| --- | --- |
| Self-hosted updater | partial: signed check and download, a button in the top bar with a card, About page and first-start card (D-362, D-363, UI-130, UI-134); offers nothing until the first release has a key |
| What's new | done: once after an update, with the version history in About (UI-131, UI-132) |
| Client logs | done: five rolling owner-only files of up to 5 MiB, level set in Settings (D-226) |
| Diagnostic event log | done: typed events, 2 x 512 KiB, a switch that deletes it (D-226) |
| Crash capture | done: a panic and a native crash each leave a line, and the system's own record is read at the next start; a card says that the last run ended badly (UI-129, D-353) |
| Support bundle | done: Save report makes a filtered zip that the user shares (D-354) |
| Metered network | out: Android-only (non-goal) |
| Launch env hygiene | not started |

## OS integration

| Feature | Status |
| --- | --- |
| System tray | done: Show/Hide, Status, Mute, Deafen, Open Log Folder and Quit on Windows and Linux, a left click toggles the window on Windows, the unread count, and a notice the first time the window closes to the tray (D-495) |
| Autostart | done: launch on login, also minimized to the tray; the entry is repaired when the app moved |
| Global shortcuts | done: see Push-to-talk, global mute/deafen keys |
| Deep links | done: `owncord-next://` message and channel links open the channel (signed-in server, channel in the tree), jump to the message and bring the window forward, also when the link started the app; invite links open Register, or the server when the user is signed in there (D-245); handler registered per user in release builds |
| Single instance | done: a second launch hands its link to the running app and exits (Windows, Linux) |
| Window state | done (D-236): custom top bar with window buttons, minimum size 640x480 (narrow windows fold panels, UI-10); size, position and maximized come back after a restart or from the tray, in the middle of the main screen when the old screen is gone (Wayland keeps the size only); a hidden member list stays hidden |
| Pop-out windows | done: a tile or the whole call, over other windows on Windows and X11 (UI-71) |
| Clipboard | partial: text; pictures and files are pasted into a message; pictures are copied on Windows. Not yet: copying a picture on Linux (G-455) |
| External open | done: links in the browser, videos in the system's player, the log folder in the file manager |
| Spell check | deferred: after parity (O-07) |
| Share into app | out: Android-only (non-goal) |
| Webview workarounds | out: no web view (non-goal) |
| Game detection | done (UI-128) |
| Windows media (SMTC) / Linux MPRIS | not started |
| Mobile-only code | out: Android-only (non-goal) |
| Close to tray and Start minimized switches | done; Start minimized is imported from the current client too |
| Window kept on a visible monitor | done (D-236) |
| Startup failure message | done: a plain system message that names the reason and the log file |
| Region date and time formats | done (D-238, D-229) |
| Graphics card choice (Windows) | done, for video |
| App icon | done: the binary, the taskbar and Alt+Tab show the same icon as the current client |
| Installers | done: NSIS, .deb and AppImage, unsigned until the first release (D-364) |
