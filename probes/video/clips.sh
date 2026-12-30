#!/usr/bin/env bash
# Makes the test clips with the system's ffmpeg: clips.sh <folder>
set -euo pipefail
mkdir -p "$1"
cd "$1"
make() { ffmpeg -v error -y "$@"; }
make -f lavfi -i testsrc2=s=1920x1080:r=60:d=6 -f lavfi -i mandelbrot=s=1920x1080:r=60 \
    -f lavfi -i sine=f=440:r=48000:d=6 \
    -filter_complex "[0][1]blend=all_mode=average,noise=alls=6:allf=t,format=yuv420p" \
    -t 6 -c:v libx264 -preset veryfast -b:v 12M -c:a aac h264-1080p60.mp4
from=(-i h264-1080p60.mp4 -r 30)
small=("${from[@]}" -vf scale=1280:720 -b:v 3M)
make "${from[@]}" -c:v libx264 -preset slower -b:v 6M -c:a copy h264-1080p30-slower.mp4
make -i h264-1080p30-slower.mp4 -c copy h264-1080p30.mkv
make -i h264-1080p30-slower.mp4 -c copy -movflags +frag_keyframe+empty_moov h264-fragmented.mp4
make -display_rotation 90 -i h264-1080p30-slower.mp4 -c copy h264-turned.mov
make "${small[@]}" -c:v libvpx -deadline realtime -cpu-used 8 -c:a libvorbis vp8-720p30.webm
make "${small[@]}" -c:v libvpx-vp9 -deadline realtime -cpu-used 8 -row-mt 1 -c:a libopus vp9-720p30.webm
make -i vp9-720p30.webm -c copy vp9-720p30.mp4
make "${small[@]}" -c:v libsvtav1 -preset 10 -c:a libopus av1-720p30.webm 2>/dev/null
make -i av1-720p30.webm -c copy av1-720p30.mp4
make "${small[@]}" -c:v libx265 -preset ultrafast -x265-params log-level=error -tag:v hvc1 \
    -c:a aac hevc-720p30.mov
