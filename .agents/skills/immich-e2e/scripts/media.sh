#!/bin/bash
# Generates small test images/videos. The tests append a per-run suffix to each upload,
# because Immich dedupes by checksum and would otherwise skip all processing on a rerun.
source "$(dirname "$0")/env.sh"
mkdir -p "$E2E_DIR/media"; cd "$E2E_DIR/media"
ff() { ffmpeg -loglevel error -y "$@"; }
for i in $(seq 1 6); do ff -f lavfi -i "color=c=0x$(printf %02x $((i * 40)))6090:s=640x480" -frames:v 1 "own$i.jpg" & done
for i in $(seq 1 12); do ff -f lavfi -i "color=c=0x30$(printf %02x $((i * 20)))50:s=800x600" -frames:v 1 "up$i.jpg" & done
ff -f lavfi -i testsrc=s=320x240:d=3 -pix_fmt yuv420p up.mp4 &
wait
