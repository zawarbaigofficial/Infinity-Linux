#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Infinity OS Contributors
# Infinity app watcher: AppImage entries + XDG autostart, no systemd.
# Polls (inotifywait if present only as a wakeup; poll is the truth).
set -u
APPS_DIR="$HOME/.local/share/applications"
mkdir -p "$APPS_DIR" "$HOME/Applications"

# XDG autostart once per session.
for f in "$HOME"/.config/autostart/*.desktop; do
  [ -f "$f" ] || continue
  grep -qi '^Hidden=true' "$f" && continue
  grep -qi '^NoDisplay=true' "$f" && continue
  only=$(sed -n 's/^OnlyShowIn=//p' "$f" | head -n1)
  case "$only" in ''|*Infinity*|*labwc*) ;; *) continue ;; esac
  gio launch "$f" >/dev/null 2>&1 &
done

slugify() { printf '%s' "$1" | tr '[:upper:]' '[:lower:]' | tr -cs 'a-z0-9' '-' | sed 's/^-//;s/-$//'; }
while :; do
  for ai in "$HOME"/Applications/*.AppImage "$HOME"/Applications/*.appimage \
            "$HOME"/.local/bin/*.AppImage "$HOME"/.local/bin/*.appimage; do
    [ -f "$ai" ] || continue
    chmod +x "$ai" 2>/dev/null || true
    base=$(basename "$ai"); name=${base%.*}
    entry="$APPS_DIR/infinity-appimage-$(slugify "$name").desktop"
    if [ ! -f "$entry" ] || ! grep -qxF "X-Infinity-AppImage=$ai" "$entry"; then
      # Exec path quoted per desktop spec (spaces); Icon generic until the
      # app ships one. Manual Icon= edits survive while the marker is kept.
      cat > "$entry.tmp" <<EOF
[Desktop Entry]
Type=Application
Name=$name
Exec="$ai" %U
Icon=application-x-executable
Terminal=false
Categories=Utility;
X-Infinity-AppImage=$ai
EOF
      chmod 0644 "$entry.tmp" && mv "$entry.tmp" "$entry"
    fi
  done
  # Remove generated entries whose AppImage is gone.
  for entry in "$APPS_DIR"/infinity-appimage-*.desktop; do
    [ -f "$entry" ] || continue
    ai=$(sed -n 's/^X-Infinity-AppImage=//p' "$entry" | head -n1)
    [ -n "$ai" ] && [ ! -f "$ai" ] && rm -f "$entry"
  done
  if command -v inotifywait >/dev/null 2>&1; then
    inotifywait -q -t 30 -e create,delete,moved_to,moved_from,close_write \
      "$HOME/Applications" "$HOME/.local/bin" "$APPS_DIR" >/dev/null 2>&1 || true
  else
    sleep 10
  fi
done
