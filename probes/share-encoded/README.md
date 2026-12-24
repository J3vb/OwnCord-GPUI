# Pre-encoded screen share probe

Does LiveKit's Rust SDK take H.264 we made ourselves, with frame encryption, and
does the current web client show it? Results: `docs/architecture/screen-share.md` section 3.

```
cargo build --release     # needs the voice crate's toolchain (scripts/webrtc-toolchain.sh)
ffmpeg -f lavfi -i testsrc2=s=1920x1080:r=60:d=5 -pix_fmt yuv420p -c:v libx264 -preset veryfast \
  -tune zerolatency -profile:v high -b:v 8M -maxrate 8M -bufsize 1M -x264-params \
  aud=1:keyint=60:min-keyint=60:scenecut=0:bframes=0:slices=1:sliced-threads=0 -f h264 clip.h264
LIVEKIT_SERVER=<binary> PROBE_BIN=target/release/share-encoded-probe LIVEKIT_CLIENT_DIST=<livekit-client>/dist \
  node page/run.mjs "one slice" clip.h264 4
```

Cases: `3` instead of `4` for short start codes, a last argument `0` or `2` for a
still screen with that many pictures a second, `ONLY_LATE=1` for nobody watching
at first.
