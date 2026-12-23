# App assets

- `icon-32.png`: copied unchanged from J3vb/OwnCord (AGPL-3.0)
  `Client/src-tauri/icons/32x32.png`, the current client's app and tray icon
  (parity; a distinct icon would go through mockups and an owner pick).
- `icon-32.rgba`: the same image as raw RGBA8 (32 x 32 x 4 bytes) for the tray,
  so the app needs no PNG decoder for it. Regenerate after changing the PNG:
  `python3 -c "from PIL import Image; open('icon-32.rgba','wb').write(Image.open('icon-32.png').convert('RGBA').tobytes())"`.
- `icon.ico`: copied unchanged from J3vb/OwnCord (AGPL-3.0)
  `Client/src-tauri/icons/icon.ico`, 16 to 256 px. `build.rs` puts it in the
  Windows binary through `owncord.rc` (G-800).
