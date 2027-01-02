#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Infinity OS Contributors
# Infinity OS desktop session.
# Started by infinity-init as PID 1's child. Sets up the Wayland display stack,
# services (udev, D-Bus, NetworkManager, audio, Bluetooth, seatd) and labwc
# (wlroots compositor). The native Rust desktop shell (infinity-desktop) is
# started by labwc autostart.
#
# The compositor runs as the desktop user (live on the live image, or the user
# created by the installer). Privileged services start first as root.
#
# Boot time: the services run in the background. Only udev and the D-Bus system
# bus are ready before the compositor starts; NetworkManager, the Wi-Fi rescan,
# audio and the other daemons start in parallel with the desktop.

export XDG_CURRENT_DESKTOP=Infinity:labwc
export XDG_SESSION_DESKTOP=Infinity
export XDG_SESSION_TYPE=wayland
export MOZ_ENABLE_WAYLAND=1
export GDK_BACKEND=wayland,x11
export QT_QPA_PLATFORM="wayland;xcb"
export QT_WAYLAND_DISABLE_WINDOWDECORATION=1
export ELECTRON_OZONE_PLATFORM_HINT=auto
export SDL_VIDEODRIVER=wayland,x11
export CLUTTER_BACKEND=wayland,x11
export _JAVA_AWT_WM_NONREPARENTING=1
export DESKTOP_SESSION=infinity
export TERM=xterm-256color
export SHELL=/bin/bash
export BROWSER=brave-browser
export PATH=/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:/var/lib/flatpak/exports/bin
export XDG_DATA_DIRS=/usr/local/share:/usr/share:/var/lib/flatpak/exports/share
export XDG_CONFIG_DIRS=/etc/xdg
export INFINITY_SESSION_LOG=1
# No AT-SPI accessibility bus and no bwrap sandbox on this session: GTK and
# WebKitGTK (Infinity Notepad, Infinity Task Manager) apps start without
# waiting for services that are not running.
export NO_AT_BRIDGE=1
export GTK_A11Y=none
export WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1
export WEBKIT_DISABLE_DMABUF_RENDERER=1
export WEBKIT_DISABLE_COMPOSITING_MODE=1
# Do NOT set WAYLAND_DISPLAY here: labwc must create the real DRM/Wayland
# backend itself. It exports WAYLAND_DISPLAY to every app it starts.

SPLASH_ACTIVE=0
SPLASH_LOG=/run/infinity-boot.log
SPLASH_PIDFILE=/run/infinity-splash.pid
# Esc toggles splash<->boot-log text.
# Serial ttyS0 logging preserved for CI.
# Fail-safe: splash failure never breaks boot/session.
# Compositor/login gate GUI must not fight splash.
SPLASH_INTENDED=0
SPLASH_RESTARTING=0
PRINTK_SAVED=""
log() {
  # Only restart splash if it was intended but the splash process is actually dead.
  # Do not restart while splash is starting (pid alive but .ready not yet created).
  if [ "$SPLASH_INTENDED" = 1 ] && [ "$SPLASH_RESTARTING" = 0 ]; then
    _splash_dead=1
    if [ -f "$SPLASH_PIDFILE" ]; then
      read -r _pid < "$SPLASH_PIDFILE" 2>/dev/null || _pid=""
      if [ -n "$_pid" ] && kill -0 "$_pid" 2>/dev/null; then
        _splash_dead=0
      fi
    fi
    if [ "$_splash_dead" = 1 ]; then
      SPLASH_RESTARTING=1
      start_splash
      SPLASH_RESTARTING=0
    fi
  fi
  echo "infinity-session: $*" >> "$SPLASH_LOG" 2>/dev/null || true
  echo "infinity-session: $*" >> /dev/ttyS0 2>/dev/null || true
  if [ "$SPLASH_INTENDED" = 0 ]; then
    echo "infinity-session: $*"
  fi
}
start_splash() {
  if [ -x /usr/bin/infinity-splash ] && /usr/bin/infinity-splash enabled 2>/dev/null && [ -c /dev/tty0 ]; then
    mkdir -p /run 2>/dev/null || true
    : >> "$SPLASH_LOG" 2>/dev/null || true
    SPLASH_INTENDED=1
    if [ -z "$PRINTK_SAVED" ]; then
      PRINTK_SAVED=$(cat /proc/sys/kernel/printk 2>/dev/null) || PRINTK_SAVED=""
      echo 1 4 1 7 >/proc/sys/kernel/printk 2>/dev/null || true
    fi

    if [ -f "$SPLASH_PIDFILE" ] && [ -f "${SPLASH_PIDFILE}.ready" ]; then
      read -r _existing_pid < "$SPLASH_PIDFILE" 2>/dev/null || true
      if [ -n "$_existing_pid" ] && kill -0 "$_existing_pid" 2>/dev/null; then
        SPLASH_ACTIVE=1
        log "adopted existing splash process $_existing_pid"
        return 0
      fi
    fi

    rm -f "$SPLASH_PIDFILE" "${SPLASH_PIDFILE}.ready" 2>/dev/null || true

    if command -v setsid >/dev/null 2>&1; then
      setsid /usr/bin/infinity-splash run --tty /dev/tty0 --log "$SPLASH_LOG" --pidfile "$SPLASH_PIDFILE" </dev/null >> "$SPLASH_LOG" 2>&1 &
    else
      /usr/bin/infinity-splash run --tty /dev/tty0 --log "$SPLASH_LOG" --pidfile "$SPLASH_PIDFILE" </dev/null >> "$SPLASH_LOG" 2>&1 &
    fi
    splash_pid=$!

    _i=0
    while [ $_i -lt 150 ]; do
      if [ -f "${SPLASH_PIDFILE}.ready" ]; then
        read -r _actual_pid < "$SPLASH_PIDFILE" 2>/dev/null || _actual_pid=""
        if [ -n "$_actual_pid" ] && kill -0 "$_actual_pid" 2>/dev/null; then
          SPLASH_ACTIVE=1
          log "splash started successfully (pid $_actual_pid)"
          return 0
        fi
      fi
      if ! kill -0 "$splash_pid" 2>/dev/null; then
        break
      fi
      sleep 0.1
      _i=$((_i + 1))
    done

    # If splash process still alive after timeout, adopt it (keep SPLASH_INTENDED=1)
    if kill -0 "$splash_pid" 2>/dev/null; then
        SPLASH_ACTIVE=1
        SPLASH_INTENDED=1
        # Guard: .ready may not exist yet; log() must not re-enter start_splash.
        SPLASH_RESTARTING=1
        log "splash still running after timeout, adopting existing splash"
        SPLASH_RESTARTING=0
        return 0
    fi
    SPLASH_INTENDED=0
    SPLASH_ACTIVE=0
    if [ -n "$PRINTK_SAVED" ]; then
      echo "$PRINTK_SAVED" >/proc/sys/kernel/printk 2>/dev/null || true
      PRINTK_SAVED=""
    fi
    log "splash failed to start or become ready, fail-safe engaged"
    /usr/bin/infinity-splash stop --pidfile "$SPLASH_PIDFILE" 2>/dev/null || true
    rm -f "$SPLASH_PIDFILE" "${SPLASH_PIDFILE}.ready" 2>/dev/null || true
  else
    SPLASH_INTENDED=0
  fi
}
stop_splash() {
  if [ "${SPLASH_ACTIVE:-0}" = 1 ] || [ -f "$SPLASH_PIDFILE" ] || [ -f "${SPLASH_PIDFILE}.ready" ]; then
    SPLASH_RESTARTING=1
    log "splash stopped"
    SPLASH_RESTARTING=0
  fi
  SPLASH_INTENDED=0
  if [ "${SPLASH_ACTIVE:-0}" = 1 ] || [ -f "$SPLASH_PIDFILE" ] || [ -f "${SPLASH_PIDFILE}.ready" ]; then
    /usr/bin/infinity-splash stop --pidfile "$SPLASH_PIDFILE" 2>/dev/null || true
    rm -f "$SPLASH_PIDFILE" "${SPLASH_PIDFILE}.ready" 2>/dev/null || true
  fi
  if [ -n "$PRINTK_SAVED" ]; then
    echo "$PRINTK_SAVED" >/proc/sys/kernel/printk 2>/dev/null || true
    PRINTK_SAVED=""
  fi
  SPLASH_ACTIVE=0
}

start_splash || true

# No init system applies these: block symlink, hardlink and file planting
# attacks in /tmp and hide kernel addresses from normal users.
for kv in fs/protected_symlinks=1 fs/protected_hardlinks=1 \
          fs/protected_fifos=2 fs/protected_regular=2 fs/suid_dumpable=0 \
          kernel/kptr_restrict=1 vm/swappiness=100 vm/page-cluster=0 \
          vm/vfs_cache_pressure=50 vm/dirty_ratio=10 vm/dirty_background_ratio=5; do
  echo "${kv#*=}" > "/proc/sys/${kv%=*}" 2>/dev/null || true
done

# Apply the configured hostname (installer choice, default Infinitylinux on
# the live image) instead of overwriting it on every boot.
HOSTNAME_VAL="$(head -n1 /etc/hostname 2>/dev/null | tr -d ' \n\r')"
case "$HOSTNAME_VAL" in
  ''|*[!A-Za-z0-9-]*|-*|*-) HOSTNAME_VAL=Infinitylinux ;;
esac
printf '%s\n' "$HOSTNAME_VAL" > /proc/sys/kernel/hostname 2>/dev/null || true

# Copy the desktop shell log to the serial port for CI and debugging. This
# runs as root before the compositor drops to the desktop user. Remove any
# pre-planted symlink first: following one with touch/chmod as root would
# let a local user redirect the log (and its 0666 mode) onto another file.
rm -f /tmp/infinity-desktop.log 2>/dev/null || true
( umask 000; : >> /tmp/infinity-desktop.log 2>/dev/null; tail -n +1 -F /tmp/infinity-desktop.log 2>/dev/null | while IFS= read -r line; do echo "$line" >> /dev/ttyS0 2>/dev/null || true; done ) &

# Desktop user: installer choice, then 'live' (live image), then the first
# regular user account (uid 1000..59999), then root as a last resort.
DESKTOP_USER=""
if [ -r /etc/infinity/desktop-user ]; then
  DESKTOP_USER="$(head -n1 /etc/infinity/desktop-user | tr -d ' \n')"
fi
if [ -z "$DESKTOP_USER" ] || ! id "$DESKTOP_USER" >/dev/null 2>&1; then
  DESKTOP_USER=""
  if id live >/dev/null 2>&1; then
    DESKTOP_USER=live
  else
    DESKTOP_USER="$(awk -F: '$3 >= 1000 && $3 < 60000 && $7 !~ /nologin|false/ {print $1; exit}' /etc/passwd 2>/dev/null)"
  fi
fi
DESKTOP_HOME="$(awk -F: -v u="$DESKTOP_USER" '$1 == u {print $6; exit}' /etc/passwd 2>/dev/null)"
DESKTOP_SHELL="$(awk -F: -v u="$DESKTOP_USER" '$1 == u {print $7; exit}' /etc/passwd 2>/dev/null)"
DESKTOP_UID="$(id -u "$DESKTOP_USER" 2>/dev/null || echo 0)"
DESKTOP_GID="$(id -g "$DESKTOP_USER" 2>/dev/null || echo 0)"
# Fail closed: never run the desktop (browser included) as root or as a
# system account because a config file named one or user setup failed.
case "$DESKTOP_HOME" in /home/*) ;; *) DESKTOP_UID=0 ;; esac
case "$DESKTOP_SHELL" in */nologin|*/false|'') DESKTOP_UID=0 ;; esac
if [ -z "$DESKTOP_USER" ] || [ "$DESKTOP_UID" -lt 1000 ] || [ "$DESKTOP_UID" -ge 60000 ]; then
  log "error: no valid desktop user (user='${DESKTOP_USER}' uid=${DESKTOP_UID}); refusing to run the desktop as root"
  stop_splash
  echo "Infinity OS could not find a valid desktop user account." > /dev/tty0 2>/dev/null || true
  echo "Dropping to a rescue shell on this console." > /dev/tty0 2>/dev/null || true
  exec /bin/sh </dev/tty0 >/dev/tty0 2>&1
fi

# Root daemons must not read config from the desktop user's home (for
# example a planted ~/.curlrc would apply to root time-sync). The desktop
# user environment is applied only to compositor children below.
export HOME=/root
export USER=root
export LOGNAME=root
export XDG_RUNTIME_DIR="/run/user/${DESKTOP_UID}"
# Wine / Windows apps
export WINEPREFIX="$DESKTOP_HOME/.wine"

mkdir -p "$XDG_RUNTIME_DIR" /tmp/.X11-unix
chmod 0700 "$XDG_RUNTIME_DIR"
chmod 1777 /tmp/.X11-unix 2>/dev/null || true
if [ "$DESKTOP_UID" != 0 ]; then
  chown "$DESKTOP_UID:$DESKTOP_GID" "$XDG_RUNTIME_DIR" 2>/dev/null || true
fi
log "desktop user ${DESKTOP_USER} (uid ${DESKTOP_UID}), home ${DESKTOP_HOME}"

# User PATH entries from ~/.config/infinity-desktop/paths.txt (edited via
# Settings > PATH / Environment, or directly in Infinity Notepad from
# there). One absolute path per line; blank lines and # comments are
# ignored. Entries are appended after the system directories so they can
# never shadow /usr/bin tools (ffmpeg, brave-browser, ...). This script
# starts as root, so validate strictly and never follow a symlinked file.
apply_user_paths() {
  paths_file="${DESKTOP_HOME}/.config/infinity-desktop/paths.txt"
  [ -L "$paths_file" ] && return 0
  [ -f "$paths_file" ] || return 0
  user_paths=""
  line_count=0
  while IFS= read -r line || [ -n "$line" ]; do
    line=$(printf '%s' "$line" | tr -d '\r')
    line_count=$((line_count + 1))
    [ "$line_count" -gt 32 ] && break
    case "$line" in
      ''|'#'*) continue ;;
      /*) ;;
      *) continue ;;
    esac
    case "$line" in
      *:*|*[[:space:]]*|*..*) continue ;;
    esac
    [ "${#line}" -gt 255 ] && continue
    [ -d "$line" ] || continue
    case ":$PATH:$user_paths:" in
      *":$line:"*) continue ;;
    esac
    user_paths="${user_paths:+$user_paths:}$line"
  done < "$paths_file"
  if [ -n "$user_paths" ]; then
    PATH="$PATH:$user_paths"
    export PATH
    log "user PATH entries applied: $user_paths"
  fi
}
apply_user_paths
# User/flatpak bins and desktop entries, appended after system dirs.
PATH="${PATH}:${DESKTOP_HOME}/.local/bin:${DESKTOP_HOME}/.local/share/flatpak/exports/bin"
XDG_DATA_DIRS="${XDG_DATA_DIRS}:${DESKTOP_HOME}/.local/share/flatpak/exports/share"
export PATH XDG_DATA_DIRS

# labwc configuration: fill the screen-size placeholders in the rc.xml
# template so the taskbar and popup windows are pinned to this screen, and
# the bottom taskbar strip is reserved by <margin>.
prepare_labwc_config() {
  template=/usr/share/infinity/labwc/rc.xml
  if [ ! -r "$template" ]; then
    log "warning: labwc rc.xml template ${template} is missing"
    return 0
  fi
  SCREEN_W=1366
  SCREEN_H=768
  for status in /sys/class/drm/card*-*/status; do
    [ -r "$status" ] || continue
    [ "$(cat "$status" 2>/dev/null)" = "connected" ] || continue
    modes="${status%/status}/modes"
    [ -r "$modes" ] || continue
    mode="$(head -n1 "$modes" 2>/dev/null | tr -d ' \r')"
    case "$mode" in
      *x*)
        w="${mode%x*}"
        h="${mode#*x}"
        case "${w}${h}" in ''|*[!0-9]*) continue ;; esac
        if [ "$w" -ge 640 ] && [ "$w" -le 7680 ] && [ "$h" -ge 480 ] && [ "$h" -le 4320 ]; then
          SCREEN_W="$w"
          SCREEN_H="$h"
          break
        fi
        ;;
    esac
  done
  TASKBAR_H=56
  Y_TASKBAR=$((SCREEN_H - TASKBAR_H))
  # Wallpaper spans the full height so the transparent margins around the
  # floating smooth taskbar pill show wallpaper, not compositor black.
  # The labwc bottom margin still keeps app windows above the taskbar strip.
  DESKTOP_H=${SCREEN_H}
  # Start window is always expanded size (transparent); the menu card
  # inside shrinks when collapsed, so Expand needs no compositor resize.
  START_W=760; START_H=640
  [ "$START_W" -gt $((SCREEN_W - 24)) ] && START_W=$((SCREEN_W - 24))
  [ "$START_H" -gt $((Y_TASKBAR - 24)) ] && START_H=$((Y_TASKBAR - 24))
  [ "$START_H" -lt 320 ] && START_H=320
  X_START=$(( (SCREEN_W - START_W) / 2 ))
  Y_START=$(( Y_TASKBAR - 12 - START_H ))
  QUICK_W=344
  QUICK_H=570
  X_QUICK=$(( SCREEN_W - QUICK_W - 14 ))
  Y_QUICK=$(( Y_TASKBAR - 12 - QUICK_H ))
  NETWORK_W=356
  NETWORK_H=560
  [ "$NETWORK_H" -gt $(( Y_TASKBAR - 24 )) ] && NETWORK_H=$(( Y_TASKBAR - 24 ))
  [ "$NETWORK_H" -lt 360 ] && NETWORK_H=360
  X_NETWORK=$(( SCREEN_W - NETWORK_W - 14 ))
  Y_NETWORK=$(( Y_TASKBAR - 12 - NETWORK_H ))
  Y_WINDOWMENU=$(( Y_TASKBAR - 12 - 520 ))
  Y_WINDOWPICK=$(( Y_TASKBAR - 12 - 340 ))
  TASKVIEW_W=760; TASKVIEW_H=520
  [ "$TASKVIEW_W" -gt $((SCREEN_W - 24)) ] && TASKVIEW_W=$((SCREEN_W - 24))
  [ "$TASKVIEW_H" -gt $((Y_TASKBAR - 24)) ] && TASKVIEW_H=$((Y_TASKBAR - 24))
  X_TASKVIEW=$(( (SCREEN_W - TASKVIEW_W) / 2 ))
  Y_TASKVIEW=$(( Y_TASKBAR - 12 - TASKVIEW_H ))
  X_TOAST=$(( SCREEN_W - 360 - 14 ))
  Y_TOAST=$(( Y_TASKBAR - 10 - 54 ))
    X_DRIVES=$(( (SCREEN_W - 440) / 2 ))
  Y_DRIVES=$(( Y_TASKBAR - 12 - 460 ))
  POLKIT_W=480
  POLKIT_H=540
  X_POLKIT=$(( (SCREEN_W - POLKIT_W) / 2 ))
  Y_POLKIT=$(( (SCREEN_H - TASKBAR_H - POLKIT_H) / 2 ))
  # Keep popups on screen on small displays.
  [ "$Y_START" -lt 0 ] && Y_START=0
  [ "$Y_QUICK" -lt 0 ] && Y_QUICK=0
  [ "$Y_NETWORK" -lt 0 ] && Y_NETWORK=0
  [ "$Y_DRIVES" -lt 0 ] && Y_DRIVES=0
  [ "$Y_WINDOWMENU" -lt 0 ] && Y_WINDOWMENU=0
  [ "$Y_WINDOWPICK" -lt 0 ] && Y_WINDOWPICK=0
  [ "$Y_TASKVIEW" -lt 0 ] && Y_TASKVIEW=0
  [ "$X_TASKVIEW" -lt 0 ] && X_TASKVIEW=0
  [ "$Y_POLKIT" -lt 0 ] && Y_POLKIT=0
  [ "$X_POLKIT" -lt 0 ] && X_POLKIT=0
  [ "$X_QUICK" -lt 0 ] && X_QUICK=0
  [ "$X_NETWORK" -lt 0 ] && X_NETWORK=0
  [ "$X_TOAST" -lt 0 ] && X_TOAST=0
  labwc_dir="${DESKTOP_HOME}/.config/labwc"
  # Root writes this file into the user's home: refuse symlinked paths so a
  # planted link cannot redirect the write onto a system file.
  if [ -L "${DESKTOP_HOME}/.config" ] || [ -L "$labwc_dir" ]; then
    log "warning: labwc config path is a symlink; not writing rc.xml"
    return 0
  fi
  mkdir -p "$labwc_dir"
  rm -f "${labwc_dir}/rc.xml.tmp"
  sed -e "s/@SCREEN_W@/${SCREEN_W}/g" -e "s/@SCREEN_H@/${SCREEN_H}/g" \
    -e "s/@TASKBAR_H@/${TASKBAR_H}/g" -e "s/@Y_TASKBAR@/${Y_TASKBAR}/g" \
    -e "s/@X_START@/${X_START}/g" -e "s/@Y_START@/${Y_START}/g" \
    -e "s/@START_W@/${START_W}/g" -e "s/@START_H@/${START_H}/g" \
    -e "s/@DESKTOP_H@/${DESKTOP_H}/g" \
    -e "s/@X_QUICK@/${X_QUICK}/g" -e "s/@Y_QUICK@/${Y_QUICK}/g" \
    -e "s/@QUICK_W@/${QUICK_W}/g" -e "s/@QUICK_H@/${QUICK_H}/g" \
    -e "s/@X_NETWORK@/${X_NETWORK}/g" -e "s/@Y_NETWORK@/${Y_NETWORK}/g" \
    -e "s/@NETWORK_W@/${NETWORK_W}/g" -e "s/@NETWORK_H@/${NETWORK_H}/g" \
    -e "s/@Y_WINDOWMENU@/${Y_WINDOWMENU}/g" \
    -e "s/@Y_WINDOWPICK@/${Y_WINDOWPICK}/g" \
    -e "s/@X_TASKVIEW@/${X_TASKVIEW}/g" -e "s/@Y_TASKVIEW@/${Y_TASKVIEW}/g" \
    -e "s/@TASKVIEW_W@/${TASKVIEW_W}/g" -e "s/@TASKVIEW_H@/${TASKVIEW_H}/g" \
    -e "s/@X_TOAST@/${X_TOAST}/g" -e "s/@Y_TOAST@/${Y_TOAST}/g" \
    -e "s/@X_DRIVES@/${X_DRIVES}/g" -e "s/@Y_DRIVES@/${Y_DRIVES}/g" \
    -e "s/@X_POLKIT@/${X_POLKIT}/g" -e "s/@Y_POLKIT@/${Y_POLKIT}/g" \
    -e "s/@POLKIT_W@/${POLKIT_W}/g" -e "s/@POLKIT_H@/${POLKIT_H}/g" \
    "$template" > "${labwc_dir}/rc.xml.tmp" && mv "${labwc_dir}/rc.xml.tmp" "${labwc_dir}/rc.xml"
  # Reapply saved pointer settings: rc.xml is regenerated every boot, so
  # natural-scroll / tap-to-click from settings.conf must be folded back in
  # or they silently revert to template defaults after reboot.
  SETTINGS_CONF="${DESKTOP_HOME}/.config/infinity-desktop/settings.conf"
  NATURAL=no; TAP=yes
  [ "$(sed -n 's/^natural_scroll=//p' "$SETTINGS_CONF" 2>/dev/null | head -n1)" = "true" ] && NATURAL=yes
  [ "$(sed -n 's/^tap_click=//p' "$SETTINGS_CONF" 2>/dev/null | head -n1)" = "false" ] && TAP=no
  sed -i -e "s|<naturalScroll>[a-z]*</naturalScroll>|<naturalScroll>${NATURAL}</naturalScroll>|g" \
         -e "s|<tap>[a-z]*</tap>|<tap>${TAP}</tap>|g" "${labwc_dir}/rc.xml" 2>/dev/null || true
  WM_GAPS_ENABLED=true
  [ "$(sed -n 's/^wm_tiling_gaps=//p' "$SETTINGS_CONF" 2>/dev/null | head -n1)" = "false" ] && WM_GAPS_ENABLED=false
  WM_GAP_PX_RAW="$(sed -n 's/^wm_gap_px=//p' "$SETTINGS_CONF" 2>/dev/null | head -n1)"
  case "$WM_GAP_PX_RAW" in
    ''|*[!0-9]*) WM_GAP_PX=8 ;;
    *) WM_GAP_PX="$WM_GAP_PX_RAW" ;;
  esac
  [ "$WM_GAP_PX" -lt 0 ] 2>/dev/null && WM_GAP_PX=0
  [ "$WM_GAP_PX" -gt 24 ] 2>/dev/null && WM_GAP_PX=24
  [ "$WM_GAPS_ENABLED" = "false" ] && WM_GAP_PX=0
  WM_WS_ENABLED=true
  [ "$(sed -n 's/^wm_workspaces=//p' "$SETTINGS_CONF" 2>/dev/null | head -n1)" = "false" ] && WM_WS_ENABLED=false
  WM_WS_COUNT_RAW="$(sed -n 's/^wm_workspace_count=//p' "$SETTINGS_CONF" 2>/dev/null | head -n1)"
  case "$WM_WS_COUNT_RAW" in
    ''|*[!0-9]*) WM_WS_COUNT=4 ;;
    *) WM_WS_COUNT="$WM_WS_COUNT_RAW" ;;
  esac
  [ "$WM_WS_COUNT" -lt 2 ] 2>/dev/null && WM_WS_COUNT=2
  [ "$WM_WS_COUNT" -gt 4 ] 2>/dev/null && WM_WS_COUNT=4
  [ "$WM_WS_ENABLED" = "false" ] && WM_WS_COUNT=1
  sed -i -e "s|<gap>[0-9]*</gap>|<gap>${WM_GAP_PX}</gap>|" \
         -e "s|\(<desktops[^>]*number=\"\)[0-9]*\([^\"]*\")|\1${WM_WS_COUNT}\2|" \
         "${labwc_dir}/rc.xml" 2>/dev/null || true
  if grep -q '@[A-Z_]*@' "${labwc_dir}/rc.xml" 2>/dev/null; then
    log "warning: unresolved @PLACEHOLDER@ found in generated labwc rc.xml"
  fi
  # Existing installs: seed the appwatch autostart lines once.
  autostart_file="${labwc_dir}/autostart"
  if [ -f "$autostart_file" ] && [ ! -L "$autostart_file" ] \
     && ! grep -q 'infinity-appwatch' "$autostart_file" 2>/dev/null; then
    cat >> "$autostart_file" <<'APPWATCHEOF'
if ! pgrep -f 'infinity-appwatch' >/dev/null 2>&1; then
  infinity-appwatch >>/tmp/infinity-appwatch.log 2>&1 < /dev/null &
fi
APPWATCHEOF
  fi
  # One-time migration: legacy classic without the marker becomes smooth;
  # explicit writers (panel/Settings/seed) set the marker, so a later
  # explicit classic choice is never overridden.
  if [ -f "$SETTINGS_CONF" ] && ! grep -q '^taskbar_style_migrated=1' "$SETTINGS_CONF" 2>/dev/null; then
    if grep -Eq '^taskbar_style=[[:space:]]*[Cc][Ll][Aa][Ss][Ss][Ii][Cc][[:space:]]*$' "$SETTINGS_CONF" 2>/dev/null; then
      sed -i -E 's/^taskbar_style=[[:space:]]*[Cc][Ll][Aa][Ss][Ss][Ii][Cc][[:space:]]*$/taskbar_style=smooth/' "$SETTINGS_CONF" 2>/dev/null || true
      log "migrated taskbar_style from classic to smooth (one-time)"
    elif ! grep -q '^taskbar_style=' "$SETTINGS_CONF" 2>/dev/null; then
      printf '\ntaskbar_style=smooth\n' >> "$SETTINGS_CONF" 2>/dev/null || true
    fi
    printf '\ntaskbar_style_migrated=1\n' >> "$SETTINGS_CONF" 2>/dev/null || true
  fi
  raw_taskbar_style="$(sed -n 's/^taskbar_style=//p' "$SETTINGS_CONF" 2>/dev/null | head -n1)"
  taskbar_style="$(printf '%s' "$raw_taskbar_style" | tr -d '\r' | tr -d ' ')"
  if [ "$taskbar_style" = "classic" ]; then
    log "taskbar style effective: classic (setting: '${raw_taskbar_style}')"
  else
    log "taskbar style effective: smooth (setting: '${raw_taskbar_style}')"
  fi
  [ -n "$raw_taskbar_style" ] && log "taskbar style setting: ${raw_taskbar_style}"
  if [ "$DESKTOP_UID" != 0 ]; then
    chown -R "$DESKTOP_UID:$DESKTOP_GID" "${DESKTOP_HOME}/.config" 2>/dev/null || true
  fi
  log "labwc config prepared for ${SCREEN_W}x${SCREEN_H} (desktop ${DESKTOP_H}px, start ${START_W}x${START_H})"
}
# First-boot/out-of-box self-heal: a root-owned or missing .cache (warn-
# only chown in older installs, root-run helpers) must not keep the
# panel down. Top-level + wrong-owner cache entries only: never a
# recursive chown of the whole home every boot, never follow symlinks.
XDG_CACHE_HOME="${DESKTOP_HOME}/.cache"
XDG_CONFIG_HOME="${DESKTOP_HOME}/.config"
XDG_DATA_HOME="${DESKTOP_HOME}/.local/share"
heal_home_xdg() {
  for d in "${DESKTOP_HOME}/.cache" "${DESKTOP_HOME}/.config" \
           "${DESKTOP_HOME}/.local" "${DESKTOP_HOME}/.local/share"; do
    if [ -L "$d" ]; then
      log "warning: ${d} is a symlink; not healing through it"
      continue
    fi
    mkdir -p "$d" 2>/dev/null || true
    chown "${DESKTOP_UID}:${DESKTOP_GID}" "$d" 2>/dev/null || true
  done
  chown "${DESKTOP_UID}:${DESKTOP_GID}" "${DESKTOP_HOME}" 2>/dev/null || true
  chmod 0700 "${DESKTOP_HOME}/.cache" 2>/dev/null || true
  if [ ! -L "${DESKTOP_HOME}/.cache" ]; then
    find "${DESKTOP_HOME}/.cache" -xdev ! -user "${DESKTOP_UID}" \
      -exec chown "${DESKTOP_UID}:${DESKTOP_GID}" {} + 2>/dev/null || true
  fi
  # Still not writable as the desktop user? Panel gets a runtime cache
  # for this boot instead of no taskbar; home cache is retried next boot.
  if command -v setpriv >/dev/null 2>&1 && \
     ! setpriv --reuid="${DESKTOP_UID}" --regid="${DESKTOP_GID}" \
         --clear-groups test -w "${DESKTOP_HOME}/.cache" 2>/dev/null; then
    XDG_CACHE_HOME="${XDG_RUNTIME_DIR}/cache"
    mkdir -p "$XDG_CACHE_HOME" 2>/dev/null || true
    chown "${DESKTOP_UID}:${DESKTOP_GID}" "$XDG_CACHE_HOME" 2>/dev/null || true
    chmod 0700 "$XDG_CACHE_HOME" 2>/dev/null || true
    log "warning: ${DESKTOP_HOME}/.cache not writable; using ${XDG_CACHE_HOME} this boot"
  fi
  export XDG_CACHE_HOME XDG_CONFIG_HOME XDG_DATA_HOME
}
heal_home_xdg
prepare_labwc_config

# Run a command as the desktop user. setpriv keeps the exported environment;
# when it is missing or the user is root, run directly.
RUN_AS_USER=0
if [ "$DESKTOP_UID" != 0 ] && command -v setpriv >/dev/null 2>&1; then
  RUN_AS_USER=1
  log "running the desktop as ${DESKTOP_USER} (setpriv)"
elif [ "$DESKTOP_UID" != 0 ]; then
  log "error: setpriv is missing; refusing to run the desktop as root"
  stop_splash
  echo "Infinity OS cannot drop privileges to the desktop user (setpriv missing)." > /dev/tty0 2>/dev/null || true
  exec /bin/sh </dev/tty0 >/dev/tty0 2>&1
fi

start_compositor_cmd() {
  if [ "$RUN_AS_USER" = 1 ]; then
    HOME="$DESKTOP_HOME" USER="$DESKTOP_USER" LOGNAME="$DESKTOP_USER" \
      XDG_CACHE_HOME="$XDG_CACHE_HOME" XDG_CONFIG_HOME="$XDG_CONFIG_HOME" \
      XDG_DATA_HOME="$XDG_DATA_HOME" XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR" \
      setpriv --reuid="$DESKTOP_UID" --regid="$DESKTOP_GID" --init-groups "$@"
  else
    "$@"
  fi
}

# Truncate a log in place (same inode, open append fds stay valid) when it
# grows past LIMIT bytes: /tmp is tmpfs, unbounded logs eat RAM on 3.2GB.
cap_log() {
  [ -f "$1" ] || return 0
  _cl_sz="$(stat -c %s "$1" 2>/dev/null || echo 0)"
  case "$_cl_sz" in ''|*[!0-9]*) return 0 ;; esac
  [ "$_cl_sz" -gt "$2" ] && : > "$1" 2>/dev/null
  return 0
}

# Supervise a desktop-user daemon: restart with backoff (1..30s, reset
# after a >=60s run) so a crash does not lose notifications/power/polkit
# until reboot. Usage: supervise_user_daemon NAME LOGFILE CMD
supervise_user_daemon() {
  _sud_name="$1"; _sud_log="$2"; shift 2
  ( _sud_delay=1
    while :; do
      cap_log "$_sud_log" 2097152
      _sud_start="$(date +%s)"
      start_compositor_cmd "$@" >> "$_sud_log" 2>&1 < /dev/null
      _sud_rc=$?
      _sud_dur=$(( $(date +%s) - _sud_start ))
      [ "$_sud_dur" -ge 60 ] && _sud_delay=1
      log "${_sud_name} exited (code ${_sud_rc}, ran ${_sud_dur}s); restarting in ${_sud_delay}s"
      sleep "$_sud_delay"
      _sud_delay=$((_sud_delay * 2)); [ "$_sud_delay" -gt 30 ] && _sud_delay=30
    done ) &
}

# Keep XWayland enabled: labwc starts it when /usr/bin/Xwayland exists. Wine
# and other X11 applications run through it on this Wayland session.
if command -v Xwayland >/dev/null 2>&1; then
  log "XWayland available ($(command -v Xwayland))"
else
  log "warning: Xwayland is missing; X11/Wine apps will not start"
fi

# D-Bus system bus: needed by NetworkManager, Bluetooth, PackageKit, polkit and
# every system service. Start it first.
mkdir -p /run/dbus
if [ ! -S /run/dbus/system_bus_socket ]; then
  dbus-daemon --system --fork 2>/dev/null || log "system bus start failed"
fi
# Session bus for the desktop user (avis, portals, audio clients, GTK apps).
export DBUS_SESSION_BUS_ADDRESS="unix:path=${XDG_RUNTIME_DIR}/bus"
if command -v dbus-daemon >/dev/null 2>&1 && [ ! -S "${XDG_RUNTIME_DIR}/bus" ]; then
  start_compositor_cmd dbus-daemon --session --fork --address="$DBUS_SESSION_BUS_ADDRESS" >/tmp/session-dbus.log 2>&1 || true
fi
if [ -S "${XDG_RUNTIME_DIR}/bus" ]; then
  log "session bus ready (${DBUS_SESSION_BUS_ADDRESS})"
else
  log "warning: session bus socket missing: $(cat /tmp/session-dbus.log 2>/dev/null | tr '\n' ' ')"
fi

# Keep libadwaita apps (GNOME Software) in the same dark/light mode as the
# Infinity shell. Infinity Settings writes color-scheme when the mode is
# applied; this restores it at login from the saved theme_mode.
if [ -S "${XDG_RUNTIME_DIR}/bus" ] && command -v gsettings >/dev/null 2>&1; then
  THEME_MODE="$(sed -n 's/^theme_mode=//p' "${DESKTOP_HOME}/.config/infinity-desktop/settings.conf" 2>/dev/null | head -n1)"
  if [ "$THEME_MODE" = "light" ]; then
    COLOR_SCHEME="default"
  else
    COLOR_SCHEME="prefer-dark"
  fi
  if start_compositor_cmd gsettings set org.gnome.desktop.interface color-scheme "$COLOR_SCHEME" >/tmp/gsettings.log 2>&1; then
    log "GTK color scheme synced (${COLOR_SCHEME})"
  else
    log "warning: could not set the GTK color scheme (${COLOR_SCHEME}): $(cat /tmp/gsettings.log 2>/dev/null)"
  fi
  GTK_THEME_NAME="$(sed -n 's/^gtk_theme=//p' "${DESKTOP_HOME}/.config/infinity-desktop/settings.conf" 2>/dev/null | head -n1)"
  case "$GTK_THEME_NAME" in
    ''|*[!A-Za-z0-9._-]*) ;;
    *) export GTK_THEME="$GTK_THEME_NAME"
       start_compositor_cmd gsettings set org.gnome.desktop.interface gtk-theme "$GTK_THEME_NAME" >/dev/null 2>&1 || log "warning: could not set GTK theme (${GTK_THEME_NAME})" ;;
  esac
else
  log "warning: gsettings or session bus missing; GTK dark/light sync unavailable"
fi

# Notification daemon: serves org.freedesktop.Notifications on the session
# bus and forwards requests to infinity-panel (toast + quick settings
# history). Runs as the desktop user; internal panel notifications still work
# if it cannot start.
if [ -S "${XDG_RUNTIME_DIR}/bus" ] && command -v infinity-notify >/dev/null 2>&1; then
  supervise_user_daemon infinity-notify /tmp/infinity-notify.log infinity-notify
  log "notification daemon started (infinity-notify)"
else
  log "warning: notification daemon not started (session bus or binary missing)"
fi

# Power & idle daemon: battery via UPower/sysfs, lid policy and Wayland idle
# timers (ext-idle-notify-v1). Runs as the desktop user; it attaches to the
# labwc Wayland socket as soon as the compositor creates it.
if [ -S "${XDG_RUNTIME_DIR}/bus" ] && command -v infinity-powerd >/dev/null 2>&1; then
  supervise_user_daemon infinity-powerd /tmp/infinity-powerd.log infinity-powerd
  log "power daemon started (infinity-powerd)"
else
  log "warning: power daemon not started (session bus or binary missing)"
fi

# udev: libinput (labwc input) and DRM only list devices when the udev
# database is populated by systemd-udevd. Trigger the coldplug now and let
# `udevadm settle` finish in the background so the desktop boots faster.
mkdir -p /run/udev
if [ -x /usr/lib/systemd/systemd-udevd ] || command -v udevd >/dev/null 2>&1; then
  if ! pgrep -x systemd-udevd >/dev/null 2>&1 && ! pgrep -x udevd >/dev/null 2>&1; then
    if [ -x /usr/lib/systemd/systemd-udevd ]; then
      /usr/lib/systemd/systemd-udevd --daemon 2>/tmp/udevd.err || log "udevd start failed"
    else
      udevd --daemon 2>/tmp/udevd.err || log "udevd start failed"
    fi
  fi
  if command -v udevadm >/dev/null 2>&1; then
    udevadm trigger --action=add --type=subsystems 2>>/tmp/udevd.err || true
    udevadm trigger --action=add --type=devices 2>>/tmp/udevd.err || true
    ( udevadm settle --timeout=8 2>>/tmp/udevd.err || true; log "udev: settled" ) &
  else
    log "warning: udevadm is missing"
  fi
  if [ -s /tmp/udevd.err ]; then
    while IFS= read -r line; do log "udevd: $line"; done < /tmp/udevd.err
  fi
else
  log "warning: systemd-udevd is missing"
fi

# Load the driver for every PCI network controller and USB interface by its
# modalias. systemd-udevd usually does this, but some live setups miss a Wi-Fi
# module (firmware is already in /lib/firmware). Loading by modalias is safe
# when no match exists (modprobe returns silently).
if command -v modprobe >/dev/null 2>&1; then
  for alias_file in /sys/bus/pci/devices/*/modalias; do
    [ -r "$alias_file" ] || continue
    dev="${alias_file%/modalias}"
    case "$(cat "$dev/class" 2>/dev/null || true)" in
      0x02*)
        alias="$(cat "$alias_file" 2>/dev/null || true)"
        [ -n "$alias" ] && modprobe -q -b "$alias" 2>/dev/null || true
        ;;
    esac
  done
  for alias_file in /sys/bus/usb/devices/*/modalias; do
    [ -r "$alias_file" ] || continue
    alias="$(cat "$alias_file" 2>/dev/null || true)"
    [ -n "$alias" ] && modprobe -q -b "$alias" 2>/dev/null || true
  done
fi

# Unblock Wi-Fi radios (some laptops boot with the radio soft-blocked) and
# load the wireless stack before NetworkManager probes devices.
# /dev/rfkill may already exist before the udev rule applies (and there is
# no logind uaccess ACL), so hand it to netdev once here as root; the
# desktop user is in netdev, letting Settings/panel rfkill work.
if [ -c /dev/rfkill ] && getent group netdev >/dev/null 2>&1; then
  chgrp netdev /dev/rfkill 2>/dev/null || true
  chmod 0660 /dev/rfkill 2>/dev/null || true
fi
if command -v rfkill >/dev/null 2>&1; then
  rfkill unblock all 2>/dev/null || true
fi
if command -v modprobe >/dev/null 2>&1; then
  for mod in cfg80211 mac80211; do modprobe "$mod" 2>/dev/null || true; done
fi

log "input devices: $(ls /dev/input 2>/dev/null | tr '\n' ' ')"
log "input names: $(cat /sys/class/input/input*/name 2>/dev/null | tr '\n' ';')"
log "udev rules: $(ls /usr/lib/udev/rules.d 2>/dev/null | wc -l) files, data: $(ls /run/udev/data 2>/dev/null | wc -l) files"
log "drm cards: $(ls /dev/dri 2>/dev/null | tr '\n' ' ')"
log "network devices: $(ls /sys/class/net 2>/dev/null | tr '\n' ' ')"
log "wireless: $(ls /sys/class/net/*/wireless 2>/dev/null | tr '\n' ' ')"
log "wireless phys: $(ls /sys/class/ieee80211 2>/dev/null | tr '\n' ' ')"
if [ ! -d /sys/class/ieee80211 ]; then
  log "no wireless phy yet; recent wifi dmesg: $(dmesg 2>/dev/null | grep -iE 'firmware|iwl|rtl|rtw|ath|mt76|wifi|wlan' | tail -n 4 | tr '\n' '|')"
fi

# NetworkManager provides Wi-Fi / Ethernet connections to the desktop panel
# (nmcli), Brave, APT and every other app. It starts in the background: the
# wait for its D-Bus name, the radio switch and the first Wi-Fi rescan must
# not delay the desktop.
mkdir -p /run/NetworkManager /var/lib/NetworkManager /run/wpa_supplicant /etc/NetworkManager/system-connections
: > /tmp/NetworkManager.log
if command -v NetworkManager >/dev/null 2>&1; then
  # Supervised: restart with backoff if NM dies, re-unblocking Wi-Fi each
  # time, so a crash does not leave the system offline until reboot.
  # Backoff resets to 1s after a run lasting >=60s.
  ( nm_delay=1
    while :; do
      cap_log /tmp/NetworkManager.log 2097152
      # Background waiter: when NM comes up, unblock rfkill and enable Wi-Fi radio.
      ( i=0
        while [ "$i" -lt 50 ]; do
          nmcli -t general status >/dev/null 2>&1 && break
          i=$((i + 1))
          sleep 0.3
        done
        rfkill unblock all 2>/dev/null || true
        nmcli radio wifi on 2>/dev/null || true
      ) &
      t_start=$(date +%s)
      rfkill unblock all 2>/dev/null || true
      NetworkManager --no-daemon >>/tmp/NetworkManager.log 2>&1
      code=$?
      duration=$(( $(date +%s) - t_start ))
      log "NetworkManager exited (code $code, ran ${duration}s); restarting in ${nm_delay}s"
      sleep "$nm_delay"
      if [ "$duration" -ge 60 ]; then
        nm_delay=1
      else
        nm_delay=$((nm_delay * 2))
        [ "$nm_delay" -gt 30 ] && nm_delay=30
      fi
    done ) &
  # One-shot first-boot waiter: rescan and log status once.
  (
    i=0
    while [ "$i" -lt 50 ]; do
      nmcli -t general status >/dev/null 2>&1 && break
      i=$((i + 1))
      sleep 0.3
    done
    rfkill unblock all 2>/dev/null || true
    nmcli radio wifi on 2>/dev/null || true
    sleep 1
    timeout 10 nmcli device wifi rescan >/dev/null 2>&1 || true
    log "NetworkManager started: $(nmcli -t -f STATE general 2>/dev/null | head -n1) radio=$(nmcli radio wifi 2>/dev/null) devices=$(nmcli -t -f DEVICE,TYPE,STATE,CONNECTION device status 2>/dev/null | tr '\n' ';')"
    log "wifi drivers: $(lsmod 2>/dev/null | grep -E 'cfg80211|mac80211|iwl|rtw|rtl|ath|mt76|brcm|mwifiex|rsi|wilc' | cut -d' ' -f1 | tr '\n' ' ')"
    [ -d /sys/class/ieee80211 ] || log "warning: NetworkManager has no Wi-Fi phy; run infinity-wifi-report for details"
  ) &
else
  log "warning: NetworkManager is missing"
fi

# PolicyKit and PackageKit: GNOME Software uses them to install and remove
# .deb and Flatpak packages without systemd. Both run on the system bus.
# polkitd: supervised with backoff (2s start, double, cap 60s, reset after >=60s run).
found_polkitd=0
for pk in /usr/lib/polkit-1/polkitd /usr/libexec/polkitd; do
  if [ -x "$pk" ]; then
    found_polkitd=1
    # Wait up to ~10s for system bus socket
    bus_wait=0
    while [ "$bus_wait" -lt 10 ] && [ ! -S /run/dbus/system_bus_socket ]; do
      sleep 1
      bus_wait=$((bus_wait + 1))
    done
    [ ! -S /run/dbus/system_bus_socket ] && log "warning: system bus socket not ready after ${bus_wait}s, starting polkitd anyway"

    # Ensure polkitd group/user and directories exist
    if ! getent group polkitd >/dev/null 2>&1; then
      groupadd -r polkitd 2>/dev/null || true
    fi
    if ! getent passwd polkitd >/dev/null 2>&1; then
      useradd -r -s /usr/sbin/nologin -d /var/lib/polkit-1 -g polkitd polkitd 2>/dev/null || true
    fi
    mkdir -p /var/lib/polkit-1 /etc/polkit-1/rules.d /usr/share/polkit-1/rules.d /run/polkit-1 2>/dev/null || true
    chown polkitd:polkitd /var/lib/polkit-1 /run/polkit-1 2>/dev/null || true
    chmod 0700 /var/lib/polkit-1 /run/polkit-1 2>/dev/null || true
    chmod 0755 /etc/polkit-1/rules.d /usr/share/polkit-1/rules.d 2>/dev/null || true

    ( pk_delay=2
      consec_quick=0
      logged_pgrep_wait=0
      while :; do
        if pgrep -x polkitd >/dev/null 2>&1; then
          if [ "$logged_pgrep_wait" -eq 0 ]; then
            log "polkitd: another instance already running, waiting..."
            logged_pgrep_wait=1
          fi
          sleep 5
          continue
        fi
        logged_pgrep_wait=0
        cap_log /tmp/polkitd.log 2097152
        t_start=$(date +%s)

        pk_uid="$(id -u polkitd 2>/dev/null || echo '')"
        pk_gid="$(id -g polkitd 2>/dev/null || echo '')"
        if [ -n "$pk_uid" ] && [ -n "$pk_gid" ] && command -v setpriv >/dev/null 2>&1; then
          env HOME=/var/lib/polkit-1 USER=polkitd LOGNAME=polkitd XDG_RUNTIME_DIR=/run/polkit-1 DBUS_SYSTEM_BUS_ADDRESS=unix:path=/run/dbus/system_bus_socket PATH=/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin \
            setpriv --reuid="$pk_uid" --regid="$pk_gid" --init-groups "$pk" --no-debug >>/tmp/polkitd.log 2>&1
        else
          log "error: setpriv or polkitd user unavailable (uid=$pk_uid, gid=$pk_gid); logging diagnostics and sleeping 300s"
          id polkitd 2>&1 | while read -r l; do log "polkitd diag: $l"; done
          ls -ld /var/lib/polkit-1 /run/polkit-1 2>&1 | while read -r l; do log "polkitd diag: $l"; done
          ls -l /run/dbus/system_bus_socket 2>&1 | while read -r l; do log "polkitd diag: $l"; done
          sleep 300
          continue
        fi
        code=$?
        duration=$(( $(date +%s) - t_start ))
        log "polkitd exited (code $code, ran ${duration}s); restarting in ${pk_delay}s"

        if [ "$duration" -ge 60 ]; then
          pk_delay=2
          consec_quick=0
        else
          pk_delay=$((pk_delay * 2))
          [ "$pk_delay" -gt 60 ] && pk_delay=60
          if [ "$duration" -lt 10 ]; then
            consec_quick=$((consec_quick + 1))
            if [ "$consec_quick" -ge 5 ]; then
              log "polkitd: 5 consecutive runs <10s; diagnostics:"
              id polkitd 2>&1 | while read -r l; do log "polkitd diag: $l"; done
              ls -ld /var/lib/polkit-1 /run/polkit-1 2>&1 | while read -r l; do log "polkitd diag: $l"; done
              ls -l /run/dbus/system_bus_socket 2>&1 | while read -r l; do log "polkitd diag: $l"; done
              tail -n 20 /tmp/polkitd.log 2>&1 | while read -r l; do log "polkitd log: $l"; done
              sleep 300
              consec_quick=0
              continue
            fi
          fi
        fi
        sleep "$pk_delay"
      done ) &
    log "polkitd started ($pk, supervised)"
    break
  fi
done
[ "$found_polkitd" -eq 0 ] && log "warning: polkitd missing; GNOME Software auth will fail"
# Polkit authentication agent: shows the Infinity authentication dialog when
# polkitd asks the desktop user to authenticate (GNOME Software, udisks2,
# administrative actions). Runs as the desktop user; it serves its agent
# object on the system bus and starts the egui dialog only when needed.
if [ -S /run/dbus/system_bus_socket ] && [ -S "${XDG_RUNTIME_DIR}/bus" ] && command -v infinity-polkit-agent >/dev/null 2>&1; then
  supervise_user_daemon infinity-polkit-agent /tmp/infinity-polkit-agent.log infinity-polkit-agent
  log "polkit authentication agent started (infinity-polkit-agent)"
else
  log "warning: polkit authentication agent not started (system bus, session bus or binary missing)"
fi
# packagekitd: supervised with same backoff pattern.
# --disable-timer prevents automatic shutdown on idle, avoiding tight respawn loops.
found_packagekitd=0
for pk in /usr/libexec/packagekitd /usr/lib/packagekit/packagekitd /usr/lib/packagekit-daemon; do
  if [ -x "$pk" ]; then
    found_packagekitd=1
    ( pk_delay=2
      while :; do
        cap_log /tmp/packagekitd.log 2097152
        t_start=$(date +%s)
        "$pk" --disable-timer >>/tmp/packagekitd.log 2>&1
        code=$?
        duration=$(( $(date +%s) - t_start ))
        log "packagekitd exited (code $code, ran ${duration}s); restarting in ${pk_delay}s"
        sleep "$pk_delay"
        if [ "$duration" -ge 60 ]; then
          pk_delay=2
        else
          pk_delay=$((pk_delay * 2))
          [ "$pk_delay" -gt 30 ] && pk_delay=30
        fi
      done ) &
    log "packagekitd started ($pk, supervised)"
    break
  fi
done
[ "$found_packagekitd" -eq 0 ] && log "warning: packagekitd missing; GNOME Software package operations will fail"
# Filesystem drivers for internal/USB volumes (non-fatal: ntfs-3g FUSE and
# on-demand request_module remain as fallback).
if command -v modprobe >/dev/null 2>&1; then
  for mod in ntfs3 exfat vfat; do modprobe -q "${mod}" 2>/dev/null || true; done
fi
# udisksd: mounts and unmounts internal disks and USB sticks for the "This
# PC" disk list (there is no systemd to activate it on demand).
UDISKSD=""
for pk in /usr/libexec/udisks2/udisksd /usr/lib/udisks2/udisksd; do
  if [ -x "$pk" ]; then UDISKSD="$pk"; break; fi
done
if [ -n "$UDISKSD" ]; then
  mkdir -p /run/udisks2 /var/lib/udisks2
  ( ud_delay=2
    while :; do
      cap_log /tmp/udisksd.log 2097152
      t_start=$(date +%s)
      # --no-debug keeps udisksd in the foreground; without it the parent
      # forks and exits, the supervisor respawns, and every later instance
      # fails to acquire the D-Bus name in a tight loop.
      "$UDISKSD" --no-debug >>/tmp/udisksd.log 2>&1
      code=$?
      duration=$(( $(date +%s) - t_start ))
      log "udisksd exited (code $code, ran ${duration}s); restarting in ${ud_delay}s"
      sleep "$ud_delay"
      if [ "$duration" -ge 60 ]; then
        ud_delay=2
      else
        ud_delay=$((ud_delay * 2))
        [ "$ud_delay" -gt 30 ] && ud_delay=30
      fi
    done ) &
  log "udisksd started ($UDISKSD, supervised)"
else
  log "warning: udisksd missing; This PC mount/unmount will not work"
fi

# GVfs volume monitor + automounter (desktop user, session bus): makes
# GIO/udisks2 volumes appear and removable media automount even when the
# File Manager is not open. Never fatal to the session.
if [ -S "${XDG_RUNTIME_DIR}/bus" ]; then
  GVFS_MON=""
  for pk in /usr/libexec/gvfs-udisks2-volume-monitor \
            /usr/lib/gvfs/gvfs-udisks2-volume-monitor \
            /usr/libexec/gvfs/gvfs-udisks2-volume-monitor; do
    if [ -x "$pk" ]; then GVFS_MON="$pk"; break; fi
  done
  if [ -n "$GVFS_MON" ]; then
    ( gvfs_mon_delay=2
      while :; do
        cap_log /tmp/gvfs-udisks2-volume-monitor.log 2097152
        t_start=$(date +%s)
        start_compositor_cmd "$GVFS_MON" >>/tmp/gvfs-udisks2-volume-monitor.log 2>&1
        code=$?
        duration=$(( $(date +%s) - t_start ))
        log "gvfs-udisks2-volume-monitor exited (code $code, ran ${duration}s); restarting in ${gvfs_mon_delay}s"
        sleep "$gvfs_mon_delay"
        if [ "$duration" -ge 60 ]; then
          gvfs_mon_delay=2
        else
          gvfs_mon_delay=$((gvfs_mon_delay * 2))
          [ "$gvfs_mon_delay" -gt 30 ] && gvfs_mon_delay=30
        fi
      done ) &
    log "gvfs-udisks2-volume-monitor started ($GVFS_MON, supervised)"
  else
    log "warning: gvfs-udisks2-volume-monitor missing; automount unavailable"
  fi
  GVFSD=""
  for pk in /usr/libexec/gvfsd /usr/lib/gvfs/gvfsd; do
    if [ -x "$pk" ]; then GVFSD="$pk"; break; fi
  done
  if [ -n "$GVFSD" ]; then
    ( gvfsd_delay=2
      while :; do
        cap_log /tmp/gvfsd.log 2097152
        t_start=$(date +%s)
        start_compositor_cmd "$GVFSD" >>/tmp/gvfsd.log 2>&1
        code=$?
        duration=$(( $(date +%s) - t_start ))
        log "gvfsd exited (code $code, ran ${duration}s); restarting in ${gvfsd_delay}s"
        sleep "$gvfsd_delay"
        if [ "$duration" -ge 60 ]; then
          gvfsd_delay=2
        else
          gvfsd_delay=$((gvfsd_delay * 2))
          [ "$gvfsd_delay" -gt 30 ] && gvfsd_delay=30
        fi
      done ) &
    log "gvfsd started ($GVFSD, supervised)"
  else
    log "warning: gvfsd missing; GVfs mounts unavailable"
  fi
  if command -v gsettings >/dev/null 2>&1 &&
     gsettings list-schemas 2>/dev/null | grep -qx 'org.gnome.desktop.media-handling'; then
    start_compositor_cmd gsettings set org.gnome.desktop.media-handling automount true >/dev/null 2>&1 || true
    start_compositor_cmd gsettings set org.gnome.desktop.media-handling automount-open false >/dev/null 2>&1 || true
    log "media-handling automount enabled (no auto-open)"
  fi
else
  log "warning: session bus missing; gvfs volume monitor not started"
fi

# Software backends: Ubuntu APT (PackageKit) and Flatpak/Flathub only.
# Snap is not part of Infinity OS.
if command -v flatpak >/dev/null 2>&1; then
  (
    if flatpak remotes --columns=name 2>/dev/null | grep -qx flathub; then
      log "Flathub repository already present"
    else
      dns_ok=1
      if command -v getent >/dev/null 2>&1; then
        dns_ok=0
        d_cnt=1
        while [ "$d_cnt" -le 20 ]; do
          if getent hosts dl.flathub.org >/dev/null 2>&1; then
            dns_ok=1
            break
          fi
          d_cnt=$((d_cnt + 1))
          sleep 15
        done
      fi

      if [ "$dns_ok" -eq 0 ]; then
        log "flatpak: DNS for dl.flathub.org not ready; skipping Flathub add this boot"
      else
        a_cnt=1
        add_ok=0
        while [ "$a_cnt" -le 3 ]; do
          if flatpak remote-add --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo >/tmp/flathub.log 2>&1; then
            log "Flathub repository added successfully"
            add_ok=1
            break
          fi
          a_cnt=$((a_cnt + 1))
          if [ "$a_cnt" -le 3 ]; then
            sleep 15
          fi
        done

        if [ "$add_ok" -eq 0 ]; then
          log "Failed to add Flathub repository after 3 attempts"
          tail -n 10 /tmp/flathub.log 2>/dev/null | while IFS= read -r line; do
            log "flathub-log: $line"
          done
        fi
      fi
    fi

    flatpak override --user --env=ELECTRON_OZONE_PLATFORM_HINT=auto >/dev/null 2>&1 || true
    log "flatpak available ($(flatpak --version 2>/dev/null | head -n1))"
  ) &
fi

# Audio: PipeWire with WirePlumber and the PulseAudio compatibility daemon, as
# the desktop user on the session bus.
if command -v pipewire >/dev/null 2>&1; then
  start_compositor_cmd pipewire >>/tmp/pipewire.log 2>&1 < /dev/null &
  log "audio: pipewire started"
fi
if command -v wireplumber >/dev/null 2>&1; then
  start_compositor_cmd wireplumber >>/tmp/wireplumber.log 2>&1 < /dev/null &
  log "audio: wireplumber started"
fi
if command -v pipewire-pulse >/dev/null 2>&1; then
  start_compositor_cmd pipewire-pulse >>/tmp/pipewire-pulse.log 2>&1 < /dev/null &
  log "audio: pipewire-pulse started"
fi

# Bluetooth (bluez) on the system bus.
if [ -x /usr/lib/bluetooth/bluetoothd ] || command -v bluetoothd >/dev/null 2>&1; then
  mkdir -p /var/lib/bluetooth /run/bluetooth
  if [ -x /usr/lib/bluetooth/bluetoothd ]; then
    /usr/lib/bluetooth/bluetoothd -n >/tmp/bluetoothd.log 2>&1 &
  else
    bluetoothd -n >/tmp/bluetoothd.log 2>&1 &
  fi
  log "bluetoothd started"
fi

# Keep the clock real: wait until NetworkManager reports a connection, then
# sync from an internet time server. Runs in the background and keeps
# checking for up to 20 minutes (for example while the user joins Wi-Fi).
if [ -x /usr/lib/infinity/time-sync ]; then
  (
    i=0
    while [ "$i" -lt 240 ]; do
      i=$((i + 1))
      state="$(nmcli -t -f STATE general 2>/dev/null | head -n1)"
      if [ "$state" = "connected" ]; then
        /usr/lib/infinity/time-sync >/tmp/time-sync.log 2>&1 && break
      fi
      sleep 5
    done
  ) &
fi

# seatd gives the compositor access to input and DRM devices for a non-root
# user. The socket is group-owned by 'video'; the desktop user is in video.
SEAT_OK=0
if command -v seatd >/dev/null 2>&1; then
  rm -f /run/seatd.sock
  seatd -g video >/run/seatd.log 2>&1 &
  i=0
  while [ "$i" -lt 30 ]; do
    [ -S /run/seatd.sock ] && break
    i=$((i + 1))
    sleep 0.1
  done
  if [ -S /run/seatd.sock ]; then
    SEAT_OK=1
    export LIBSEAT_BACKEND=seatd
    export SEATD_SOCK=/run/seatd.sock
    chmod 0660 /run/seatd.sock 2>/dev/null || true
    log "seatd ready ($(cat /run/seatd.log 2>/dev/null | tr '\n' ' '))"
  else
    log "warning: seatd socket missing: $(cat /run/seatd.log 2>/dev/null | tr '\n' ' ')"
  fi
fi
if [ "$SEAT_OK" != 1 ]; then
  export LIBSEAT_BACKEND=noop
fi

# Wait until the DRM device and the input devices exist before the compositor
# starts. Starting labwc before the GPU/input nodes are ready made it exit
# right after boot (one to three black-screen restarts on real laptops).
i=0
while [ "$i" -lt 40 ]; do
  if ls /dev/dri/card[0-9]* >/dev/null 2>&1 && ls /dev/input/event* >/dev/null 2>&1; then
    break
  fi
  i=$((i + 1))
  sleep 0.25
done
if ls /dev/dri/card[0-9]* >/dev/null 2>&1; then
  log "display ready: $(ls /dev/dri 2>/dev/null | tr '\n' ' ')"
else
  log "warning: no DRM card node found; trying the compositor anyway"
fi

# Keyboard data for xkbcommon (labwc fails without /usr/share/X11/xkb).
if [ ! -d /usr/share/X11/xkb ]; then
  log "warning: /usr/share/X11/xkb is missing"
fi

# Renderer: auto-detect. When /dev/dri/renderD* exists, labwc and egui/eframe
# use hardware EGL/DRM with the kernel driver and Mesa (Intel i915/xe, AMD
# amdgpu/radeon, virtio, VMware, ...); no vendor-specific overrides. If EGL
# cannot start, WLR_RENDERER_ALLOW_SOFTWARE lets wlroots fall back to pixman.
# infinity.softgpu=1 forces the pixman software renderer and disables Xwayland
# GLAMOR; infinity.gl=1 forces the hardware path on the kernel command line.
CMDLINE="$(cat /proc/cmdline 2>/dev/null || true)"
export WLR_RENDERER_ALLOW_SOFTWARE=1
use_software_renderer() {
  export WLR_RENDERER=pixman
  export XWAYLAND_NO_GLAMOR=1
  export LIBGL_ALWAYS_SOFTWARE=1
  export WLR_NO_HARDWARE_CURSORS=1
}
use_hardware_renderer() {
  unset WLR_RENDERER XWAYLAND_NO_GLAMOR LIBGL_ALWAYS_SOFTWARE WLR_NO_HARDWARE_CURSORS
}
if echo " ${CMDLINE} " | grep -qE ' infinity\.softgpu=1 '; then
  use_software_renderer
  log "using software rendering (infinity.softgpu=1)"
elif echo " ${CMDLINE} " | grep -qE ' infinity\.gl=1 '; then
  use_hardware_renderer
  log "using hardware rendering (infinity.gl=1)"
elif ls /dev/dri/renderD[0-9]* >/dev/null 2>&1; then
  use_hardware_renderer
  log "using hardware rendering (EGL/DRM: $(ls /dev/dri/renderD[0-9]* 2>/dev/null | tr '\n' ' '))"
else
  use_software_renderer
  log "using software rendering (no /dev/dri/renderD* node)"
fi

# Find the Wayland socket labwc created. Only the watchdog child gets
# WAYLAND_DISPLAY in its environment; this session script never exports it.
wayland_socket_name() {
  for sock in "${XDG_RUNTIME_DIR}"/wayland-*; do
    [ -S "$sock" ] || continue
    echo "${sock##*/}"
    return 0
  done
  return 1
}

labwc_config_stamp() {
  for f in \
    "${DESKTOP_HOME}/.config/labwc/rc.xml" \
    "${DESKTOP_HOME}/.config/labwc/environment" \
    "${DESKTOP_HOME}/.config/labwc/themerc-override" \
    "${DESKTOP_HOME}/.local/share/themes/Infinity/labwc/themerc"
  do
    [ -f "$f" ] && stat -c '%Y-%s' "$f" 2>/dev/null
  done | tr '\n' '-'
}

# Taskbar watchdog: keep exactly one infinity-panel running. If it crashes, hangs,
# exits, or after a labwc reconfigure restart, log exit status to
# /tmp/infinity-desktop.log and restart as desktop user with exponential backoff
# so crash loops cannot spin at 1 restart/sec forever. Stops when labwc is gone,
# so compositor restart or shutdown never leaves a stray taskbar or popup behind.
# True when the taskbar window itself runs (argv has no --popup option).
# Popup windows are also named infinity-panel, so pgrep alone is not enough.
# A zombie has an empty /proc/<pid>/cmdline, so the argv[0] check below is
# what keeps a dead panel from looking alive.
taskbar_pid() {
  for pid in $(pgrep -x -U "$DESKTOP_UID" infinity-panel 2>/dev/null); do
    argv0="$(tr '\0' '\n' < "/proc/${pid}/cmdline" 2>/dev/null | sed -n '1p')"
    first_arg="$(tr '\0' '\n' < "/proc/${pid}/cmdline" 2>/dev/null | sed -n '2p')"
    case "${argv0##*/}" in
      infinity-panel) ;;
      *) continue ;;
    esac
    [ -n "$first_arg" ] && continue
    state="$(awk '{print $3}' "/proc/${pid}/stat" 2>/dev/null)"
    [ "$state" = "Z" ] && continue
    echo "$pid"
    return 0
  done
  return 1
}

taskbar_running() {
  taskbar_pid >/dev/null 2>&1
}

# Signal a pid only after re-checking it really is the taskbar process.
kill_taskbar_pid() {
  pid="$1"
  sig="$2"
  argv0="$(tr '\0' '\n' < "/proc/${pid}/cmdline" 2>/dev/null | sed -n '1p')"
  first_arg="$(tr '\0' '\n' < "/proc/${pid}/cmdline" 2>/dev/null | sed -n '2p')"
  case "${argv0##*/}" in
    infinity-panel) ;;
    *) return 1 ;;
  esac
  [ -n "$first_arg" ] && return 1
  kill "-${sig}" "$pid" 2>/dev/null
}

panel_watchdog() {
  wl_sock="${1:-}"
  delay=1
  crashes=0
  heartbeat="${XDG_RUNTIME_DIR}/infinity-panel.heartbeat"
  while pgrep -x -U "$DESKTOP_UID" labwc >/dev/null 2>&1; do
    if taskbar_running; then
      # Panel not spawned by us: still health-check it. Only a heartbeat
      # file that exists and is >180s stale proves a hang (a missing
      # file may just be an externally started panel).
      if [ -f "$heartbeat" ]; then
        hb_mtime="$(stat -c %Y "$heartbeat" 2>/dev/null || echo 0)"
        case "$hb_mtime" in ''|*[!0-9]*) hb_mtime=0 ;; esac
        if [ "$hb_mtime" -gt 0 ] && [ $(( $(date +%s) - hb_mtime )) -gt 180 ]; then
          log "panel watchdog: pre-existing infinity-panel heartbeat stale >180s; restarting hung taskbar"
          existing_pid="$(taskbar_pid || true)"
          [ -n "$existing_pid" ] && kill_taskbar_pid "$existing_pid" TERM || true
          sleep 2
          [ -n "$existing_pid" ] && kill_taskbar_pid "$existing_pid" KILL || true
        fi
      fi
      sleep 1
      continue
    fi
    # Safe fallback: when the socket was not ready yet, find it here and
    # start the taskbar once. taskbar_running above prevents a second copy.
    if [ -z "$wl_sock" ]; then
      wl_sock="$(wayland_socket_name)" || {
        wl_sock=""
        sleep 0.5
        continue
      }
    fi
    log "panel watchdog: starting infinity-panel (${wl_sock})"
    echo "infinity-panel: panel watchdog starting (${wl_sock})" >> /tmp/infinity-desktop.log 2>/dev/null || true
    rm -f "$heartbeat" 2>/dev/null || true
    config_baseline="$(labwc_config_stamp)"
    started="$(date +%s)"
    reconfigure_restart=0
    if [ -S /tmp/.X11-unix/X0 ]; then DISPLAY=:0; else DISPLAY=; fi
    export DISPLAY
    start_compositor_cmd env "WAYLAND_DISPLAY=${wl_sock}" "DISPLAY=${DISPLAY}" \
      dbus-update-activation-environment WAYLAND_DISPLAY DISPLAY XDG_CURRENT_DESKTOP \
      XDG_SESSION_TYPE XDG_SESSION_DESKTOP DESKTOP_SESSION GDK_BACKEND QT_QPA_PLATFORM \
      ELECTRON_OZONE_PLATFORM_HINT MOZ_ENABLE_WAYLAND \
      XDG_DATA_DIRS PATH HOME DBUS_SESSION_BUS_ADDRESS >/tmp/dbus-activation.log 2>&1 ||
      log "warning: dbus-update-activation-environment failed"
    start_compositor_cmd env "WAYLAND_DISPLAY=${wl_sock}" "DISPLAY=${DISPLAY}" infinity-panel \
      >>/tmp/infinity-desktop.log 2>&1 < /dev/null &
    panel_pid=$!
    # Wait for exit, but also health-check: the taskbar touches the
    # heartbeat file every second from its UI thread. First boot under
    # load (font/icon cache generation, slow disk/TCG) can starve that
    # thread legitimately, so: missing >120s, stale >90s while not in
    # running state, stale >180s regardless = hung. Terminate
    # (cmdline-checked) so the loop below restarts a fresh one.
    while kill -0 "$panel_pid" 2>/dev/null; do
      if ! pgrep -x -U "$DESKTOP_UID" labwc >/dev/null 2>&1; then
        kill_taskbar_pid "$panel_pid" TERM || true
        break
      fi
      now_inner="$(date +%s)"
      if [ $((now_inner - started)) -ge 5 ]; then
        curr_stamp="$(labwc_config_stamp)"
        if [ "$curr_stamp" != "$config_baseline" ] && [ -n "$curr_stamp" ]; then
          attempts=0
          while [ "$attempts" -lt 5 ]; do
            sleep 1
            next_stamp="$(labwc_config_stamp)"
            [ "$next_stamp" = "$curr_stamp" ] && break
            curr_stamp="$next_stamp"
            attempts=$((attempts + 1))
          done
          log "panel watchdog: labwc configuration changed (reconfigure detected); restarting infinity-panel"
          echo "infinity-panel: panel watchdog: labwc configuration changed (reconfigure detected); restarting infinity-panel" >> /tmp/infinity-desktop.log 2>/dev/null || true
          config_baseline="$curr_stamp"
          reconfigure_restart=1
          kill_taskbar_pid "$panel_pid" TERM || true
          sleep 2
          kill_taskbar_pid "$panel_pid" KILL || true
          break
        fi
      fi
      now="$(date +%s)"
      if [ $((now - started)) -gt 120 ] && [ ! -f "$heartbeat" ]; then
        log "panel watchdog: infinity-panel heartbeat missing >120s after start (hung before first paint); restarting hung taskbar"
        echo "infinity-panel: panel watchdog: heartbeat missing >120s after start; restarting hung taskbar" >> /tmp/infinity-desktop.log 2>/dev/null || true
        kill_taskbar_pid "$panel_pid" TERM || true
        sleep 2
        kill_taskbar_pid "$panel_pid" KILL || true
        break
      fi
      if [ $((now - started)) -gt 120 ] && [ -f "$heartbeat" ]; then
        hb_mtime="$(stat -c %Y "$heartbeat" 2>/dev/null || echo 0)"
        case "$hb_mtime" in ''|*[!0-9]*) hb_mtime=0 ;; esac
        panel_state="$(awk '{print $3}' "/proc/${panel_pid}/stat" 2>/dev/null || echo '?')"
        if [ "$hb_mtime" -gt 0 ] && { [ $((now - hb_mtime)) -gt 180 ] || \
             { [ $((now - hb_mtime)) -gt 90 ] && [ "$panel_state" != "R" ]; }; }; then
          log "panel watchdog: infinity-panel heartbeat stale for $((now - hb_mtime))s; restarting hung taskbar"
          echo "infinity-panel: panel watchdog: heartbeat stale; restarting hung taskbar" >> /tmp/infinity-desktop.log 2>/dev/null || true
          kill_taskbar_pid "$panel_pid" TERM || true
          sleep 2
          kill_taskbar_pid "$panel_pid" KILL || true
          break
        fi
      fi
      sleep 1
    done
    wait "$panel_pid" 2>/dev/null
    panel_rc=$?
    # Popup pid files are NOT deleted here: still-open popups keep their
    # pid files (popup_pid() verifies /proc cmdline), so Super/toggles
    # cannot orphan or duplicate them after a taskbar restart.
    elapsed=$(( $(date +%s) - started ))
    if [ "$reconfigure_restart" -eq 1 ]; then
      delay=1
      log "panel watchdog: infinity-panel exited after labwc reconfigure in ${elapsed}s (reconfigure restart); restarting in ${delay} s"
      echo "infinity-panel: panel watchdog: infinity-panel exited after labwc reconfigure in ${elapsed}s (reconfigure restart); restarting in ${delay} s" >> /tmp/infinity-desktop.log 2>/dev/null || true
    else
      if [ "$elapsed" -ge 60 ]; then
        delay=1
        crashes=0
      else
        crashes=$((crashes + 1))
      fi
      log "panel watchdog: infinity-panel exited with status ${panel_rc} after ${elapsed}s (crash ${crashes}); restarting in ${delay} s"
      echo "infinity-panel: panel watchdog: infinity-panel exited with status ${panel_rc} after ${elapsed}s; restarting in ${delay} s" >> /tmp/infinity-desktop.log 2>/dev/null || true
    fi
    wl_sock=""
    sleep "$delay"
    if [ "$reconfigure_restart" -ne 1 ]; then
      # Exponential backoff, capped: 1, 2, 4, 8, 16, 30, 30, ...
      delay=$((delay * 2))
      [ "$delay" -gt 30 ] && delay=30
    fi
  done
  log "panel watchdog: labwc is gone, stopping"
}

# Live boot detection mirrors infinity-lock's is_live_boot: root is the
# initramfs overlay and the clean squashfs lower layer is mounted at
# /mnt/live-ro. An installed system has neither.
is_live_boot() {
  [ -e /mnt/live-ro/usr/bin/infinity-session ] || return 1
  awk '$2 == "/" && $3 == "overlay" { found = 1 } END { exit !found }' /proc/mounts 2>/dev/null
}

# Login gate: infinity-lock --login shows the welcome gate on the live image
# (Enter or "Enter Desktop" enters the desktop without a password) and
# requires PAM authentication on an installed system. Returns 0 to continue
# to the desktop and non-zero to keep it off.
run_login_gate() {
  wl_sock="$1"
  if ! command -v infinity-lock >/dev/null 2>&1; then
    if is_live_boot; then
      log "warning: infinity-lock is missing; live session continues without the welcome gate"
      return 0
    fi
    log "error: infinity-lock is missing; refusing to start the desktop on an installed system without a login gate"
    return 1
  fi
  log "login gate: waiting for the user (${wl_sock})"
  start_compositor_cmd env "WAYLAND_DISPLAY=${wl_sock}" infinity-lock --login
  gate_rc=$?
  if [ "$gate_rc" = 0 ]; then
    log "login gate: unlocked"
    return 0
  fi
  if is_live_boot; then
    # Fail safe only for the unmistakable live session (RAM overlay root and
    # the squashfs lower layer): a PAM/compositor failure must not trap the
    # live user, so continuing to the desktop is always allowed there.
    log "warning: login gate failed (status ${gate_rc}) on the live image; continuing to the desktop"
    return 0
  fi
  log "error: login gate failed (status ${gate_rc}); authentication is required on an installed system"
  return 1
}

# Stop every Infinity desktop process (background, taskbar, popup windows).
stop_desktop() {
  pkill -x infinity-panel 2>/dev/null || true
  pkill -x infinity-desktop 2>/dev/null || true
  pkill -x infinity-lock 2>/dev/null || true
  rm -f "${XDG_RUNTIME_DIR}"/infinity-panel-*.pid 2>/dev/null || true
}

# Desktop watchdog: infinity-desktop is only labwc-autostarted; if it
# crashes there is no wallpaper/icons until reboot. Restart it (backoff
# 1..30s on quick exits) while labwc lives. Started only after the login
# gate succeeds, so it can never bypass the gate.
desktop_watchdog() {
  _dw_sock="$1"; _dw_delay=1; _dw_last_cap=0
  while pgrep -x -U "$DESKTOP_UID" labwc >/dev/null 2>&1; do
    _dw_now="$(date +%s)"
    if [ $((_dw_now - _dw_last_cap)) -ge 30 ]; then
      cap_log /tmp/infinity-desktop.log 4194304
      _dw_last_cap="$_dw_now"
    fi
    _dw_running=0
    for _dw_p in $(pgrep -x -U "$DESKTOP_UID" infinity-desktop 2>/dev/null); do
      _dw_argv0="$(tr '\0' '\n' < "/proc/${_dw_p}/cmdline" 2>/dev/null | sed -n '1p')"
      case "${_dw_argv0##*/}" in infinity-desktop) ;; *) continue ;; esac
      [ "$(awk '{print $3}' "/proc/${_dw_p}/stat" 2>/dev/null)" = "Z" ] && continue
      _dw_running=1; break
    done
    if [ "$_dw_running" = 1 ]; then sleep 2; continue; fi
    if [ -z "$_dw_sock" ]; then
      _dw_sock="$(wayland_socket_name 2>/dev/null)" || _dw_sock=""
    fi
    if [ -z "$_dw_sock" ]; then
      sleep 1
      continue
    fi
    log "desktop watchdog: starting infinity-desktop (${_dw_sock})"
    _dw_start="$(date +%s)"
    start_compositor_cmd env "WAYLAND_DISPLAY=${_dw_sock}" infinity-desktop \
      >>/tmp/infinity-desktop.log 2>&1 < /dev/null &
    _dw_pid=$!
    while kill -0 "$_dw_pid" 2>/dev/null && pgrep -x -U "$DESKTOP_UID" labwc >/dev/null 2>&1; do
      sleep 1
    done
    _dw_dur=$(( $(date +%s) - _dw_start ))
    if [ "$_dw_dur" -ge 60 ]; then
      _dw_delay=1
    else
      log "desktop watchdog: infinity-desktop exited after ${_dw_dur}s; restarting in ${_dw_delay}s"
      sleep "$_dw_delay"
      _dw_delay=$((_dw_delay * 2)); [ "$_dw_delay" -gt 30 ] && _dw_delay=30
    fi
  done
  log "desktop watchdog: labwc is gone, stopping"
}

# Launch the compositor in its own session (setsid keeps it away from the
# console terminal signals), log its full output, and restart it if it exits.
# Three exits within 60s in a row return 1 so the caller can fall back to cage.
run_compositor() {
  name="$1"
  shift
  fails=0
  delay=2
  while :; do
    log "starting ${name} desktop"
    start_splash || true
    logfile="/tmp/infinity-${name}.log"
    : > "$logfile"
    started="$(date +%s)"
    # Splash keeps animating while the compositor starts; it stops at the
    # login-gate handoff below (labwc) or just before cage shows its gate.
    if [ "$name" != "labwc" ]; then
      stop_splash
    fi
    if command -v setsid >/dev/null 2>&1; then
      start_compositor_cmd setsid -w "$@" >> "$logfile" 2>&1 < /dev/null &
    else
      start_compositor_cmd "$@" >> "$logfile" 2>&1 < /dev/null &
    fi
    pid=$!
    sleep 3
    if kill -0 "$pid" 2>/dev/null; then
      log "${name} desktop is running (pid ${pid})"
    fi
    watchdog_pid=""
    dw_pid=""
    if [ "$name" = "labwc" ]; then
      wl_sock=""
      i=0
      while [ "$i" -lt 150 ]; do
        wl_sock="$(wayland_socket_name)" && break
        wl_sock=""
        i=$((i + 1))
        sleep 0.1
      done
      stop_splash
      gate_rc=0
      if [ -n "$wl_sock" ]; then
        run_login_gate "$wl_sock" || gate_rc=$?
      elif is_live_boot; then
        log "warning: Wayland socket not found yet; live session continues without the welcome gate"
      else
        log "error: Wayland socket not found; not starting the desktop on an installed system without a login gate"
        gate_rc=1
      fi
      if [ "$gate_rc" = 0 ]; then
        # Always start the watchdog: with an empty socket name it waits for
        # the socket and then starts the taskbar exactly once.
        panel_watchdog "$wl_sock" &
        watchdog_pid=$!
        desktop_watchdog "$wl_sock" &
        dw_pid=$!
      else
        # Fail closed on an installed system: hide the autostarted desktop
        # and keep the taskbar off until a login can happen.
        pkill -x infinity-desktop 2>/dev/null || true
        echo "Infinity OS could not show the login screen. Login is required on an installed system." > /dev/tty0 2>/dev/null || true
        # Do not leave labwc running with no desktop/login retry (stuck
        # black screen): end this compositor so the retry/fallback path
        # shows the gate again. Signal only after cmdline check.
        for _sig in TERM KILL; do
          _cmd="$(tr '\0' ' ' < "/proc/${pid}/cmdline" 2>/dev/null)"
          case "$_cmd" in *labwc*|*setsid*|*setpriv*) kill "-${_sig}" "$pid" 2>/dev/null || true ;; *) break ;; esac
          [ "$_sig" = "TERM" ] && sleep 2
        done
      fi
    fi
    wait "$pid"
    rc=$?
    if [ -n "$watchdog_pid" ]; then
      kill "$watchdog_pid" 2>/dev/null || true
    fi
    if [ -n "$dw_pid" ]; then
      kill "$dw_pid" 2>/dev/null || true
    fi
    elapsed=$(( $(date +%s) - started ))
    tail -n 200 "$logfile" 2>/dev/null | while IFS= read -r line; do log "${name}: $line"; done
    # The cage login gate wrapper leaves this marker when the gate cannot run
    # or fails on an installed system. Do not restart the compositor without
    # a desktop: leave the console shell instead.
    if [ -f "${XDG_RUNTIME_DIR}/infinity-login-failed" ]; then
      rm -f "${XDG_RUNTIME_DIR}/infinity-login-failed" 2>/dev/null || true
      log "login gate failed on an installed system; not starting the desktop"
      return 1
    fi
    if [ "$elapsed" -lt 60 ]; then
      fails=$((fails + 1))
    else
      fails=0
      delay=2
    fi
    if [ "$fails" -ge 3 ]; then
      log "${name} exited with status ${rc} after ${elapsed}s (quick exit ${fails}/3)"
      return 1
    fi
    log "${name} exited with status ${rc} after ${elapsed}s; restarting in ${delay} s"
    # Do not leave an old desktop shell, taskbar or popup behind for the
    # next compositor.
    stop_desktop
    sleep "$delay"
    delay=$((delay * 2)); [ "$delay" -gt 30 ] && delay=30
  done
}

if command -v labwc >/dev/null 2>&1; then
  log "labwc: $(labwc -v 2>/dev/null | head -n1)"
  run_compositor labwc labwc || true
fi

log "labwc unavailable or unstable, falling back to cage + infinity-desktop"
stop_desktop
if command -v cage >/dev/null 2>&1; then
  if command -v infinity-session-gate >/dev/null 2>&1; then
    # Same login gate as labwc: infinity-session-gate runs infinity-lock
    # --login inside cage and starts infinity-desktop only after unlock
    # (live) or a successful PAM login (installed system).
    run_compositor cage cage -s -- infinity-session-gate infinity-desktop || true
  else
    log "error: infinity-session-gate is missing; not starting the cage fallback without a login gate"
  fi
fi

stop_splash
log "no compositor available; leaving a shell on the console"
exec /bin/sh
