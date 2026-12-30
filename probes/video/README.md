# Video probe

Which ways can a computer read a video of a message, and what does each cost? Three
ways, one line for each file: `rust` and `rusty` (Rust libraries only, with one of two
H.264 libraries), `gst` (the system's GStreamer, Linux) and `mf` (the system's Media
Foundation, Windows).

```
./clips.sh clips                 # needs ffmpeg
cargo build --release            # Linux: libgstreamer-plugins-base1.0-dev
for file in clips/*; do target/release/video-probe rusty "$file"; done
```

A last argument is the number of threads. `HASH=1` prints the checksum of every
picture instead, to compare with `ffmpeg -f framemd5`. `list` names the picture
decoders of a Windows.
