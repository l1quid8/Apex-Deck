#!/bin/bash
# Opens an extracted AppImage on a virtual display and passes only when its real
# window appears and stays up: open-linux-appimage.sh APPIMAGE_ROOT WINDOW_TITLE
# Needs xvfb and xdotool. Leaves its evidence in release/linux-{startup.log,window.txt}.
set -euo pipefail
[[ $# == 2 ]] || { echo "Usage: open-linux-appimage.sh APPIMAGE_ROOT WINDOW_TITLE" >&2; exit 2; }
mkdir -p release
timeout 80s xvfb-run -a bash -euo pipefail -c '
  "$1/AppRun" >release/linux-startup.log 2>&1 &
  pid=$!
  trap "kill $pid 2>/dev/null || true" EXIT
  # A portable first launch explains the missing installed authority.
  # Acknowledge only that named notice, then require the actual UI.
  for attempt in {1..30}; do
    kill -0 "$pid"
    notice=$(xdotool search --onlyvisible --name "^Protected Linux approvals are unavailable$" | head -1) || true
    if [[ -n "$notice" ]]; then
      xdotool windowfocus --sync "$notice" key Return
      break
    fi
    sleep 1
  done
  for attempt in {1..30}; do
    kill -0 "$pid"
    if xdotool search --onlyvisible --name "^$2$" >release/linux-window.txt; then
      sleep 5
      kill -0 "$pid"
      exit 0
    fi
    sleep 1
  done
  xwininfo -root -tree || true
  cat release/linux-startup.log
  exit 1
' open-linux-appimage "$1" "$2"
