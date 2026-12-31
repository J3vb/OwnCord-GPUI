#!/usr/bin/env bash
# Makes the videos next to it with ffmpeg 6.1 or newer: 2 seconds of 15
# pictures a second, 96 by 64 pixels. Left are four squares, red and green
# above blue and white; right of them a gray that gets 7 lighter with each
# picture, from 20 on. The sound is a tone that starts after one second.
set -euo pipefail
cd "$(dirname "$0")"
make() { ffmpeg -v error -y -bitexact "$@"; }
trap 'rm -f all.mkv' EXIT
square() { echo "color=$1:s=32x32:r=15:d=2,format=gbrp[$2]"; }
make -f lavfi -i "aevalsrc=0.5*sin(2*PI*440*t)*gte(t\,1):s=48000:d=2" -filter_complex "
    $(square '#ff0000' r); $(square '#00ff00' g); $(square '#0000ff' b); $(square '#ffffff' w);
    nullsrc=s=32x64:r=15:d=2,format=gbrp,geq=r=20+7*N:g=20+7*N:b=20+7*N[n];
    [r][g]hstack[above]; [b][w]hstack[below]; [above][below]vstack[left];
    [left][n]hstack,scale=out_color_matrix=bt601:out_range=tv,format=yuv444p12[v]" \
    -map '[v]' -map 0:a -c:v ffv1 -c:a pcm_s16le all.mkv
from=(-i all.mkv -g 10)
aac=(-c:a aac -b:a 48k)
x264=(-c:v libx264 -crf 12 -pix_fmt yuv420p)
make "${from[@]}" "${x264[@]}" -profile:v baseline "${aac[@]}" h264.mp4
make "${from[@]}" "${x264[@]}" -preset slower -bf 4 -b_strategy 0 "${aac[@]}" -movflags +faststart h264-b.mp4
make "${from[@]}" -c:v libx264 -crf 12 -pix_fmt yuv420p10le -an h264-deep.mp4
make -i h264-b.mp4 -c copy h264-b.mkv
make -i h264-b.mp4 -c copy -movflags +frag_keyframe+empty_moov+default_base_moof+negative_cts_offsets fragments.mp4
make -display_rotation 270 -i h264.mp4 -c copy turned.mov
make "${from[@]}" -c:v libvpx -crf 4 -b:v 1M -pix_fmt yuv420p -c:a libvorbis vp8.webm
make "${from[@]}" -c:v libvpx-vp9 -crf 10 -b:v 0 -pix_fmt yuv420p -c:a libopus -b:a 32k vp9.webm
make -i vp9.webm -c copy vp9.mp4
# As a browser records it: without an index and without its length.
make -i vp9.webm -c copy -f webm -live 1 - > live.webm
make "${from[@]}" -c:v libaom-av1 -crf 12 -cpu-used 8 -pix_fmt yuv420p -c:a libopus -b:a 32k av1.mp4
make "${from[@]}" -c:v libaom-av1 -crf 12 -cpu-used 8 -pix_fmt yuv420p10le -an av1-deep.webm
make "${from[@]}" -c:v libx265 -x265-params log-level=error -tag:v hvc1 -pix_fmt yuv420p "${aac[@]}" hevc.mov
make -i hevc.mov -c copy hevc.mkv
# As a phone records HDR: 10 bits, HLG in the colors of BT.2020, and a height
# that is no multiple of 8. Its colors are not turned into those: they show as
# others.
make "${from[@]}" -vf "crop=96:60,scale=out_color_matrix=bt2020" -c:v libx265 \
    -x265-params log-level=error:colorprim=bt2020:transfer=arib-std-b67:colormatrix=bt2020nc \
    -tag:v hvc1 -pix_fmt yuv420p10le -crf 10 -color_primaries bt2020 -color_trc arib-std-b67 \
    -colorspace bt2020nc -an hevc-hdr.mov
# A format this client does not read.
make "${from[@]}" -c:v mpeg4 -q:v 5 -an mpeg4.mp4
# Every third picture, all from one place to start at, and a longer sound.
make -i all.mkv -vf "select=not(mod(n\,3))" -r 5 -g 100 "${x264[@]}" -bf 0 -af apad=pad_dur=1 "${aac[@]}" slow.mp4
# Cut without encoding it again: it starts at the seventh picture, and the file
# has the six before it as well.
make -ss 0.4 -i h264.mp4 -c copy cut.mp4
