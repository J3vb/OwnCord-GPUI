# Changelog

What each released version brings, for the people who use it. The app shows
these notes under Settings > About and once after an update, so they are written
for users: what they get, not how it was built.

A release has a heading `## v1.2.0`, a short introduction, and then **Added**,
**Changed** and **Fixed** (`###` headings) with one line per change.

## v0.1.0

The first release of the native OwnCord client for Windows and Linux. It is an
early version. It looks, reads and works like the regular OwnCord client, and it
installs beside it, so you can try it and keep the other one. It was tested with
OwnCord servers 3.0.0 and 3.1.1.

### Added
- **Chat:** messages with formatting, replies, reactions, pins, polls, threads,
  forums, voice messages, GIFs, stickers and search.
- **Files in the chat:** videos play in their message, those of an iPhone too, code
  has colours, and a text or code file shows its first lines. A download can be
  stopped halfway.
- **Calls:** voice channels and direct calls with cameras, shared screens and
  shared music, encrypted from end to end and working together with the regular
  client. You can answer a direct call with video.
- **A microphone that opens for your voice** and not for typing, clicks or a fan.
  A test in the settings lets you hear yourself first.
- **Friends and groups:** direct messages, group chats, message requests and
  blocking.
- **Several servers at once,** as tabs that you can order and put in folders.
- **Running a server:** channels, invites, roles, reports and bans. The full admin
  panel opens in your browser.
- **Show what you do:** the game you play and the song you listen to, with a
  switch for each game and each music player.
- **Your own shortcuts:** pick the keys for your microphone, camera, screen share,
  search and more under Settings > Keybinds.
- **Sounds:** a switch for each sound and one for each kind, such as calls.
- **Your own look:** five themes, an accent colour, your own themes, zoom, high
  contrast and reduced motion.
- **Move over in one step:** the sign-in screen offers to bring your servers,
  settings, shortcuts and themes from the regular client on the same computer.
- **Updates from the app itself:** a button in the top bar shows when there is a
  new version. Each update is checked against our signature first.
- **Packages:** an installer for Windows on x64 and one for Windows on ARM, and a
  .deb and an AppImage for Linux on x64 (Ubuntu 22.04 or newer).

### Known issues
- Windows warns the first time you start the installer, because it has no Windows
  certificate yet. Choose "More info" and then "Run anyway".
- Sharing a screen uses the processor, not the graphics card, so a game beside it
  can run slower.
- Large phone videos, in 4K or with 60 pictures a second, can stutter on a slower
  processor. The sound goes on.
- Not here yet: spell check while you type.
- On Linux, YouTube videos open in your browser.
