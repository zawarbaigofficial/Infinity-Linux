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
# 78 calamares failed to start (<10s or crash SIGSEGV/SIGABRT)
# 79 calamares crashed after >=10s (partial install may exist; no auto-fallback)
# other: calamares exit code (user cancel or install error)

STARTED_AS_ROOT=0
ROOT_STAGE=0

fallback_to_tui() {
    # Close lock fd 9 if open (harmless if not open)
    exec 9>&-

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

    # --- Environment discovery and validation ---
    wayland_socket_found=0

    # 1. XDG_RUNTIME_DIR and WAYLAND_DISPLAY
    # If WAYLAND_DISPLAY was passed, check its socket using full path, then make WAYLAND_DISPLAY relative
    if [ -n "${WAYLAND_DISPLAY:-}" ]; then
        case "$WAYLAND_DISPLAY" in
            /*)
                if [ -S "$WAYLAND_DISPLAY" ]; then
                    XDG_RUNTIME_DIR=$(dirname "$WAYLAND_DISPLAY")
                    export XDG_RUNTIME_DIR
                    WAYLAND_DISPLAY=$(basename "$WAYLAND_DISPLAY")
                    export WAYLAND_DISPLAY
                    wayland_socket_found=1
                else
                    WAYLAND_DISPLAY=
                    unset WAYLAND_DISPLAY
                fi
                ;;
            *)
                if [ -n "${XDG_RUNTIME_DIR:-}" ] && [ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]; then
                    WAYLAND_DISPLAY=$(basename "$WAYLAND_DISPLAY")
                    export WAYLAND_DISPLAY
                    wayland_socket_found=1
                else
                    WAYLAND_DISPLAY=
                    unset WAYLAND_DISPLAY
                fi
                ;;
        esac
    fi

    # If still no WAYLAND_DISPLAY, scan for a socket
    if [ -z "${WAYLAND_DISPLAY:-}" ]; then
        # First, if XDG_RUNTIME_DIR is set and is a directory, look there
        if [ -n "${XDG_RUNTIME_DIR:-}" ] && [ -d "$XDG_RUNTIME_DIR" ]; then
            for sock in "$XDG_RUNTIME_DIR"/wayland-*; do
                if [ -S "$sock" ]; then
                    WAYLAND_DISPLAY=$(basename "$sock")
                    export WAYLAND_DISPLAY
                    wayland_socket_found=1
                    break
                fi
            done
        fi
        # If not found, scan all user runtime dirs
        if [ -z "${WAYLAND_DISPLAY:-}" ]; then
            for sock in /run/user/*/wayland-*; do
                if [ -S "$sock" ]; then
                    XDG_RUNTIME_DIR=$(dirname "$sock")
                    WAYLAND_DISPLAY=$(basename "$sock")
                    export WAYLAND_DISPLAY XDG_RUNTIME_DIR
                    wayland_socket_found=1
                    break
                fi
            done
        fi
    fi

    # Qt wayland plugin resolves relative name under XDG_RUNTIME_DIR; absolute path caused xcb fallback 'Cannot open display :0'; runtime dir is 0700 uid1000, root traverses, never chmod it.

    if [ "$wayland_socket_found" -eq 0 ]; then
        printf '%s\n' "Warning: no Wayland socket found; Calamares will not use Wayland." >&2
        WAYLAND_DISPLAY=
        unset WAYLAND_DISPLAY
    fi

    # 2. XAUTHORITY
    if [ "$wayland_socket_found" -eq 1 ]; then
        unset DISPLAY XAUTHORITY
        XAUTHORITY=
    else
        if [ -z "${XAUTHORITY:-}" ] || [ ! -r "$XAUTHORITY" ]; then
            XAUTHORITY=
            if [ -n "${XDG_RUNTIME_DIR:-}" ] && [ -d "$XDG_RUNTIME_DIR" ]; then
                for f in "$XDG_RUNTIME_DIR"/xauth_*; do
                    if [ -f "$f" ] && [ -r "$f" ]; then
                        XAUTHORITY="$f"
                        break
                    fi
                done
            fi
            if [ -z "$XAUTHORITY" ] && [ -f /root/.Xauthority ] && [ -r /root/.Xauthority ]; then
                XAUTHORITY=/root/.Xauthority
            fi
            if [ -n "$XAUTHORITY" ]; then
                export XAUTHORITY
            else
                unset XAUTHORITY
            fi
        fi
    fi

    # 3. DBUS_SESSION_BUS_ADDRESS
    if [ -z "${DBUS_SESSION_BUS_ADDRESS:-}" ]; then
        if [ -n "${XDG_RUNTIME_DIR:-}" ] && [ -S "$XDG_RUNTIME_DIR/bus" ]; then
            DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
            export DBUS_SESSION_BUS_ADDRESS
        else
            unset DBUS_SESSION_BUS_ADDRESS
        fi
    fi

    # 4. HOME and QT_QPA_PLATFORM
    export HOME=/root
    if [ "$wayland_socket_found" -eq 1 ]; then
        export QT_QPA_PLATFORM=wayland
    elif [ -n "${DISPLAY:-}" ] && [ -n "${XAUTHORITY:-}" ] && [ -r "$XAUTHORITY" ]; then
        export QT_QPA_PLATFORM=xcb
    else
        export QT_QPA_PLATFORM=wayland
    fi

    # Software rendering env when QT_QPA_PLATFORM=wayland: QEMU/no-GPU MESA-EGL/ZINK segfault avoidance.
    if [ "${QT_QPA_PLATFORM:-}" = "wayland" ]; then
        export LIBGL_ALWAYS_SOFTWARE=1
        export QT_QUICK_BACKEND=software
        export QSG_RHI_BACKEND=software
        export QT_OPENGL=software
        export MESA_LOADER_DRIVER_OVERRIDE=llvmpipe
        unset LIBGL_ALWAYS_INDIRECT
    fi

    # Locale
    case "${LANG:-}" in
        *.UTF-8|*.utf8) ;;
        *) export LANG=C.UTF-8 LC_ALL=C.UTF-8;;
    esac

    # Plugin preflight after QT decision, before logging setup, only if wayland_socket_found=1
    plugin_path=
    if [ "$wayland_socket_found" -eq 1 ]; then
        if [ -f /usr/lib/x86_64-linux-gnu/qt6/plugins/platforms/libqwayland.so ]; then
            plugin_path="/usr/lib/x86_64-linux-gnu/qt6/plugins/platforms/libqwayland.so"
        elif [ -f /usr/lib/x86_64-linux-gnu/qt6/plugins/platforms/libqwayland-generic.so ]; then
            plugin_path="/usr/lib/x86_64-linux-gnu/qt6/plugins/platforms/libqwayland-generic.so"
        elif [ -f /usr/lib/x86_64-linux-gnu/qt6/plugins/platforms/libqwayland-egl.so ]; then
            plugin_path="/usr/lib/x86_64-linux-gnu/qt6/plugins/platforms/libqwayland-egl.so"
        fi
        if [ -z "$plugin_path" ]; then
            printf '%s\n' "ERROR: Wayland platform plugin not found." >&2
            log_file=/tmp/infinity-calamares.log
            if [ -L "$log_file" ]; then
                rm -f "$log_file"
            fi
            printf 'ERROR: Wayland platform plugin not found.\n' >> "$log_file"
            if [ "$STARTED_AS_ROOT" -eq 1 ]; then
                fallback_to_tui
            else
                exit 78
            fi
        fi
    fi

    # --- Logging setup ---
    log_file=/tmp/infinity-calamares.log
    # If log_file is a symlink, remove it first (root must not follow a user-planted symlink)
    if [ -L "$log_file" ]; then
        rm -f "$log_file"
    fi
    # Append header line
    printf '=== %s ===\n' "$(date)" >> "$log_file"
    chmod 644 "$log_file" 2>/dev/null || true
    # Debug line to stderr and log
    printf 'DEBUG: QT_QPA_PLATFORM=%s WAYLAND_DISPLAY=%s XDG_RUNTIME_DIR=%s XAUTHORITY=%s PLUGIN=%s\n' \
        "$QT_QPA_PLATFORM" "${WAYLAND_DISPLAY:-none}" "${XDG_RUNTIME_DIR:-none}" "${XAUTHORITY:-none}" "${plugin_path:-none}" >&2
    printf 'DEBUG: QT_QPA_PLATFORM=%s WAYLAND_DISPLAY=%s XDG_RUNTIME_DIR=%s XAUTHORITY=%s PLUGIN=%s\n' \
        "$QT_QPA_PLATFORM" "${WAYLAND_DISPLAY:-none}" "${XDG_RUNTIME_DIR:-none}" "${XAUTHORITY:-none}" "${plugin_path:-none}" >> "$log_file"
    printf 'Calamares log: %s\n' "$log_file" >&2

    # Run Calamares, forward any extra args
    start_ts=$(date +%s)
    calamares "$@" >>"$log_file" 2>&1
    cal_status=$?
    end_ts=$(date +%s)
    elapsed=$((end_ts - start_ts))

    # Crash codes: 139 (SIGSEGV), 134 (SIGABRT) -> treat as failed to start if <10s, else exit 79
    case "$cal_status" in
        134|139)
            printf '%s\n' "Calamares crashed with signal $((cal_status - 128)) (exit $cal_status)." >&2
            if [ "$elapsed" -lt 10 ]; then
                printf '%s\n' "Crash occurred early (<10s); treating as failed to start." >&2
                if [ "$STARTED_AS_ROOT" -eq 1 ]; then
                    fallback_to_tui
                else
                    exit 78
                fi
            else
                printf '%s\n' "Crash occurred after ${elapsed}s; install may be partially done. Log: $log_file" >&2
                exit 79
            fi
            ;;
        0)
            exit 0
            ;;
        *)
            if [ "$elapsed" -lt 10 ]; then
                printf '%s\n' "Calamares exited with status $cal_status after ${elapsed}s (failed to start)." >&2
                if [ "$STARTED_AS_ROOT" -eq 1 ]; then
                    fallback_to_tui
                else
                    exit 78
                fi
            else
                exit "$cal_status"
            fi
            ;;
    esac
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

# Discover environment variables to pass explicitly via sudo env
# XDG_RUNTIME_DIR
if [ -n "${XDG_RUNTIME_DIR:-}" ] && [ -d "$XDG_RUNTIME_DIR" ]; then
    xdg_runtime_dir="$XDG_RUNTIME_DIR"
elif [ -d "/run/user/$(id -u)" ]; then
    xdg_runtime_dir="/run/user/$(id -u)"
else
    xdg_runtime_dir=
fi

# WAYLAND_DISPLAY
wayland_display=
if [ -n "${WAYLAND_DISPLAY:-}" ]; then
    case "$WAYLAND_DISPLAY" in
        /*) wayland_display="$WAYLAND_DISPLAY" ;;
        *)  if [ -n "$xdg_runtime_dir" ]; then wayland_display="$xdg_runtime_dir/$WAYLAND_DISPLAY"; fi ;;
    esac
fi
if [ -z "$wayland_display" ] && [ -n "$xdg_runtime_dir" ]; then
    for sock in "$xdg_runtime_dir"/wayland-*; do
        if [ -S "$sock" ]; then
            wayland_display="$sock"
            break
        fi
    done
fi
if [ -n "$wayland_display" ] && [ ! -S "$wayland_display" ]; then
    wayland_display=
fi

# XAUTHORITY
xauthority=
if [ -n "${XAUTHORITY:-}" ] && [ -r "$XAUTHORITY" ]; then
    # Resolve relative path against $PWD
    case "$XAUTHORITY" in
        /*) xauthority="$XAUTHORITY" ;;
        *)  xauthority="$PWD/$XAUTHORITY" ;;
    esac
elif [ -n "$xdg_runtime_dir" ]; then
    for f in "$xdg_runtime_dir"/xauth_*; do
        if [ -f "$f" ] && [ -r "$f" ]; then
            xauthority="$f"
            break
        fi
    done
fi
if [ -z "$xauthority" ] && [ -f "${HOME:-}/.Xauthority" ] && [ -r "${HOME:-}/.Xauthority" ]; then
    xauthority="${HOME:-}/.Xauthority"
fi

# DISPLAY
display=${DISPLAY:-}

# DBUS_SESSION_BUS_ADDRESS
dbus_address=
if [ -n "${DBUS_SESSION_BUS_ADDRESS:-}" ]; then
    dbus_address="$DBUS_SESSION_BUS_ADDRESS"
elif [ -n "$xdg_runtime_dir" ] && [ -S "$xdg_runtime_dir/bus" ]; then
    dbus_address="unix:path=$xdg_runtime_dir/bus"
fi

# Build sudo command with explicit environment assignments
# Use set -- to prepend assignments safely
set -- /bin/sh "$0" --infinity-root-stage "$@"

# Prepend each non-empty VAR=value
if [ -n "$dbus_address" ]; then
    set -- "DBUS_SESSION_BUS_ADDRESS=$dbus_address" "$@"
fi
if [ -n "$display" ]; then
    set -- "DISPLAY=$display" "$@"
fi
if [ -n "$xauthority" ]; then
    set -- "XAUTHORITY=$xauthority" "$@"
fi
if [ -n "$wayland_display" ]; then
    set -- "WAYLAND_DISPLAY=$wayland_display" "$@"
fi
if [ -n "$xdg_runtime_dir" ]; then
    set -- "XDG_RUNTIME_DIR=$xdg_runtime_dir" "$@"
fi

# Run sudo env with the built argument list
sudo env "$@"
root_status=$?

case "$root_status" in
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
    79)
        # Calamares crashed after >=10s; partial install may exist, no auto-fallback
        printf '%s\n' "Calamares crashed during installation (exit 79); install may be partially done. No automatic fallback." >&2
        exit 79
        ;;
    134|139)
        # Defence in depth: crash codes from root stage (should be converted to 78/79)
        fallback_to_tui
        ;;
    *)
        printf '%s\n' "Calamares exited with status $root_status; no fallback attempted." >&2
        exit "$root_status"
        ;;
esac
