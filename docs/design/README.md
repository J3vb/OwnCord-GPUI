# Screen design decisions

Picks by @J3vb on 2026-12-17, made from drawn mockup options (three per pick).
Each screen's file names the decision and the details a builder needs. The picture
next to each one is the chosen mockup, drawn in the Gunmetal theme at 1x; it
shows layout and content, not exact pixels. Where a picture and this text
differ, the text wins. Every screen is a file of its own, `UI-NN.md`, in this folder.

Colours are the Gunmetal tokens (section 10.4, [10-ui.md](../architecture/10-ui.md)):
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
| UI-05 | Fonts | Segoe UI on Windows, bundled Inter and JetBrains Mono on Linux |
| UI-06 | Times and dates | Follow the OS region, as the current client does |
| UI-07 | Loading, empty, offline | Placeholder rows, welcome line, offline banner |
| UI-08 | Server tabs | Shrink to icons, then a +N menu |
| UI-09 | Search and quick switcher | A button for message search (Ctrl+F), Ctrl+K in a box of its own |
| UI-10 | Narrow windows | Member list overlay, then channels behind a menu button |
| UI-11 | Voice panel | Three rows, as drawn in layout D |
| UI-12 | DM tabs and Direct | The current client's tabs and popup |
| UI-13 | Member list | Role groups, then Online, then Offline |
| UI-14 | User bar | Mic, deafen, settings; the name opens the status menu |

## Phase 2 screens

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
| UI-32 | Search window | Over the chat, grouped by channel, one line a hit |
| UI-33 | Search filters | Buttons and typing, with suggestions |
| UI-34 | First-run import | A card in the sign-in server list |
