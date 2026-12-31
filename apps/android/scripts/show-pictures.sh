#!/usr/bin/env bash
# Prints the pictures in a folder to the log. Agents that work on Skipper can read the log, but
# not always download what is uploaded.
set -euo pipefail
shopt -s nullglob
command -v convert > /dev/null || sudo apt-get install -qq --yes imagemagick > /dev/null
for file in "$1"/*.png; do
  convert "$file" -resize 50% -quality 70 /tmp/picture.jpg
  echo "PICTURE $(basename "$file" .png)"
  base64 -w 1000 /tmp/picture.jpg | sed 's/^/PIC:/'
done
