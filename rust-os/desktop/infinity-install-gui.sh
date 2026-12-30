#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
set -u
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
export PATH

# Exit codes (documented in README.md)
# 0  success
# 1  generic error
# 75 another installer running
# 76 live-ro missing
# 77 calamares missing
# 78 calamares failed to start (<10s)
# other: calamares exit code (user cancel or install error)

STARTED_AS_ROOT=0
ROOT_STAGE=0

fallback_to_tui() {
    # Called from user stage or from root stage when STARTED_AS_ROOT=1
    # Prints a message to stderr, then falls back to the text installer.
    printf '%s\n' "Calamares not available or failed to start; falling back to the text installer." >&2

    if [ ! -x /usr/bin/infinity-install ]; then
        printf '%s\n' "Text installer not found at /usr/bin/infinity-install" >&2
        exit 1
    fi

    if [ -t 0 ]; then
        exec /usr/bin/infinity-install
    else
        if command -v infinity-terminal >/dev/null 2>&1; then
            if [ "$STARTED_AS_ROOT" -eq 1 ]; then
                printf '%s\n' "Cannot launch graphical terminal as root without a TTY." >&2
                printf '%s\n' "Run the text installer manually: sudo /usr/bin/infinity-install" >&2
                exit 1
            fi
            exec env INFINITY_TERMINAL_SHELL=/usr/bin/infinity-install infinity-terminal
        else
            printf '%s\n' "No TTY and infinity-terminal not in PATH." >&2
            printf '%s\n' "Run: sudo /usr/bin/infinity-install" >&2
            exit 1
        fi
    fi
}

root_stage() {
    # Must run as root
    if [ "$(id -u)" -ne 0 ]; then
        printf '%s\n' "Root stage invoked without root privileges" >&2
        exit 1
    fi

    # Re-check live-ro
    if [ ! -d /mnt/live-ro ]; then
        printf '%s\n' "Live system root /mnt/live-ro not found. Cannot install." >&2
        exit 76
    fi

    # Check calamares
    if ! command -v calamares >/dev/null 2>&1; then
        if [ "$STARTED_AS_ROOT" -eq 1 ]; then
            fallback_to_tui
        else
            exit 77
        fi
    fi

    # Single-instance lock (same as TUI)
    if ! exec 9>/run/infinity-install.lock; then
        printf '%s\n' "Failed to open lock file /run/infinity-install.lock" >&2
        exit 1
    fi
    if ! flock -n 9; then
        printf '%s\n' "Another Infinity OS installer is already running." >&2
        exit 75
    fi

    # Environment for Calamares
    export HOME=/root
    unset DBUS_SESSION_BUS_ADDRESS
    export QT_QPA_PLATFORM='wayland;xcb'
    if [ -z "${WAYLAND_DISPLAY:-}" ]; then
        printf '%s\n' "Warning: WAYLAND_DISPLAY not set; Calamares will try XWayland/xcb." >&2
    fi

    # Run Calamares, forward any extra args
    start_ts=$(date +%s)
    calamares "$@"
    cal_status=$?
    end_ts=$(date +%s)
    elapsed=$((end_ts - start_ts))

    if [ $cal_status -ne 0 ]; then
        if [ $elapsed -lt 10 ]; then
            printf '%s\n' "Calamares exited with status $cal_status after ${elapsed}s (failed to start)." >&2
            if [ "$STARTED_AS_ROOT" -eq 1 ]; then
                fallback_to_tui
            else
                exit 78
            fi
        else
            exit $cal_status
        fi
    fi
    exit 0
}

# Parse arguments
case "${1:-}" in
    --infinity-root-stage)
        ROOT_STAGE=1
        shift
        ;;
esac

# If invoked directly as root without flag, go straight to root stage
if [ "$(id -u)" -eq 0 ] && [ "$ROOT_STAGE" -eq 0 ]; then
    STARTED_AS_ROOT=1
    ROOT_STAGE=1
fi

if [ "$ROOT_STAGE" -eq 1 ]; then
    root_stage "$@"
fi

# User stage (desktop user)
if [ ! -d /mnt/live-ro ]; then
    printf '%s\n' "Live system root /mnt/live-ro not found. Cannot install." >&2
    exit 76
fi

if ! command -v calamares >/dev/null 2>&1; then
    fallback_to_tui
fi

# Re-exec as root preserving environment
sudo -E /bin/sh "$0" --infinity-root-stage "$@"
root_status=$?

case $root_status in
    0)
        exit 0
        ;;
    75)
        # Another installer running, message already printed
        exit 75
        ;;
    76)
        # live-ro missing
        exit 76
        ;;
    77)
        # Calamares missing (should not happen, we checked)
        fallback_to_tui
        ;;
    78)
        # Calamares failed to start
        fallback_to_tui
        ;;
    *)
        printf '%s\n' "Calamares exited with status $root_status; no fallback attempted." >&2
        exit $root_status
        ;;
esac
