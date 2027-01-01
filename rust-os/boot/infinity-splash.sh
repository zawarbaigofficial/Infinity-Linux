#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Infinity OS Contributors

# Infinity OS Boot Splash Animator (Plymouth replacement for initramfs & system)
# POSIX sh compliant - works with busybox ash, dash, and bash.
# Ready-file handshake: writes ${pidfile}.ready after first frame, removed on cleanup/stop.
# Fail-safe mode is never silent; no Plymouth dependency.

MODE_CMD=""
TTY_DEV="${INFINITY_SPLASH_TTY:-/dev/tty0}"
LOG_FILE="${INFINITY_SPLASH_LOG:-/run/infinity-boot.log}"
PID_FILE="${INFINITY_SPLASH_PIDFILE:-/run/infinity-splash.pid}"
READY_FILE="${PID_FILE}.ready"
FRAME_DELAY="${INFINITY_SPLASH_FRAME_DELAY:-0.08}"
MAX_FRAMES="${INFINITY_SPLASH_MAX_FRAMES:-0}"

log_msg() {
    case "${LOG_FILE}" in *"/"*)
        mkdir -p "${LOG_FILE%/*}" 2>/dev/null
    esac
    msg="$1"
    printf '%s\n' "$msg" >> "$LOG_FILE" 2>/dev/null
    if [ -c /dev/ttyS0 ]; then
        printf '%s\n' "$msg" > /dev/ttyS0 2>/dev/null
    fi
}

# Parse command line arguments
if [ $# -ge 1 ]; then
    case "$1" in
        run|stop|enabled)
            MODE_CMD="$1"
            shift
            ;;
        -h|--help)
            echo "Usage: infinity-splash {run|stop|enabled} [--tty DEV] [--log FILE] [--pidfile FILE]"
            exit 0
            ;;
        *)
            echo "Usage: infinity-splash {run|stop|enabled} [--tty DEV] [--log FILE] [--pidfile FILE]" >&2
            exit 1
            ;;
    esac
else
    echo "Usage: infinity-splash {run|stop|enabled} [--tty DEV] [--log FILE] [--pidfile FILE]" >&2
    exit 1
fi

while [ $# -gt 0 ]; do
    case "$1" in
        --tty)
            [ -n "$2" ] && TTY_DEV="$2"
            shift 2
            ;;
        --log)
            [ -n "$2" ] && LOG_FILE="$2"
            shift 2
            ;;
        --pidfile)
            [ -n "$2" ] && PID_FILE="$2"
            READY_FILE="${PID_FILE}.ready"
            shift 2
            ;;
        *)
            shift
            ;;
    esac
done

# Evaluate kernel cmdline and TTY sanity
is_enabled() {
    cmdline="${INFINITY_SPLASH_CMDLINE:-}"
    if [ -z "$cmdline" ] && [ -r /proc/cmdline ]; then
        cmdline=$(cat /proc/cmdline 2>/dev/null)
    fi

    case " $cmdline " in
        *" infinity.splash=0 "*|*" infinity.debug=1 "*|*" nosplash "*)
            return 1
            ;;
    esac

    if [ ! -c "$TTY_DEV" ] || [ ! -r "$TTY_DEV" ] || [ ! -w "$TTY_DEV" ]; then
        return 1
    fi

    return 0
}

# Process 'enabled' subcommand
if [ "$MODE_CMD" = "enabled" ]; then
    if is_enabled; then
        exit 0
    else
        exit 1
    fi
fi

# Process 'stop' subcommand
if [ "$MODE_CMD" = "stop" ]; then
    if [ -f "$PID_FILE" ]; then
        pid=$(cat "$PID_FILE" 2>/dev/null)
        case "$pid" in
            ''|*[!0-9]*) pid="" ;;
        esac
        if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
            if [ -r "/proc/$pid/cmdline" ]; then
                pcmd=$(cat "/proc/$pid/cmdline" 2>/dev/null | tr '\0' ' ')
                case "$pcmd" in
                    *infinity-splash*) ;;
                    *) pid="" ;;
                esac
            fi
            if [ -n "$pid" ]; then
                kill "$pid" 2>/dev/null
                i=0
                while [ $i -lt 20 ]; do
                    kill -0 "$pid" 2>/dev/null || break
                    sleep 0.1 2>/dev/null || sleep 1
                    i=$((i + 1))
                done
                if kill -0 "$pid" 2>/dev/null; then
                    kill -9 "$pid" 2>/dev/null
                fi
            fi
        fi
        rm -f "$PID_FILE" 2>/dev/null
        rm -f "$READY_FILE" 2>/dev/null
    fi
    exit 0
fi

# Fail-safe check for 'run' mode: disabled -> exit 0 with log
if ! is_enabled; then
    log_msg "infinity-splash: disabled: kernel cmdline or TTY not available"
    exit 0
fi

# Prevent double-run if an existing splash owns pidfile
if [ -f "$PID_FILE" ]; then
    old_pid=$(cat "$PID_FILE" 2>/dev/null)
    case "$old_pid" in
        ''|*[!0-9]*) old_pid="" ;;
    esac
    if [ -n "$old_pid" ] && kill -0 "$old_pid" 2>/dev/null; then
        if [ -r "/proc/$old_pid/cmdline" ]; then
            old_cmd=$(cat "/proc/$old_pid/cmdline" 2>/dev/null | tr '\0' ' ')
            case "$old_cmd" in
                *infinity-splash*)
                    log_msg "infinity-splash: disabled: already running (pid=$old_pid)"
                    exit 0
                    ;;
            esac
        else
            log_msg "infinity-splash: disabled: stale pidfile (pid=$old_pid)"
            exit 0
        fi
    fi
fi

ESC=$(printf '\033')

out() {
    printf '%s' "$1" >&3 2>/dev/null || exit 0
}

saved_stty=""
can_poll=0

cleanup() {
    trap '' EXIT INT TERM HUP
    if [ -n "$saved_stty" ] && command -v stty >/dev/null 2>&1; then
        stty "$saved_stty" < "$TTY_DEV" 2>/dev/null
    fi
    # Reset styles, paint black screen, show cursor
    out "${ESC}[0m${ESC}[40m${ESC}[2J${ESC}[H${ESC}[?25h"
    local r=1
    while [ $r -le "${rows:-24}" ]; do
        out "${ESC}[${r};1H${ESC}[0m${ESC}[40m${ESC}[K"
        r=$((r + 1))
    done
    out "${ESC}[1;1H"
    if [ -f "$PID_FILE" ]; then
        pid=$(cat "$PID_FILE" 2>/dev/null)
        case "$pid" in
            ''|*[!0-9]*) pid="" ;;
        esac
        if [ "$pid" = "$$" ]; then
            rm -f "$PID_FILE" 2>/dev/null
        fi
    fi
    rm -f "$READY_FILE" 2>/dev/null
    exit 0
}

# Register PID and set cleanup trap
pid_dir="${PID_FILE%/*}"
if [ "$pid_dir" != "$PID_FILE" ] && [ -n "$pid_dir" ]; then
    mkdir -p "$pid_dir" 2>/dev/null
fi
echo $$ > "$PID_FILE" 2>/dev/null

trap 'cleanup' EXIT INT TERM HUP
READY_FILE_WRITTEN=0

# Open TTY descriptor on fd 3
exec 3>"$TTY_DEV" 2>/dev/null || { log_msg "infinity-splash: failed: cannot open TTY $TTY_DEV"; cleanup; exit 0; }

# Trap TTIN/TTOU early in run mode
trap '' TTIN TTOU

# Determine terminal dimensions
rows=24
cols=80
if command -v stty >/dev/null 2>&1; then
    sz=$(stty size < "$TTY_DEV" 2>/dev/null)
    if [ -n "$sz" ]; then
        rows=${sz%% *}
        cols=${sz##* }
    fi
fi
case "$rows" in ''|*[!0-9]*) rows=24 ;; esac
case "$cols" in ''|*[!0-9]*) cols=80 ;; esac

# Default to 80x25 if size missing/0/invalid
if [ "$rows" -eq 0 ] || [ "$cols" -eq 0 ]; then
    rows=25
    cols=80
fi

# Compact layout when cols<50 or rows<23, recomputed at layout
COMPACT=0
if [ "$cols" -lt 50 ] || [ "$rows" -lt 16 ]; then
    COMPACT=1
fi

# Configure TTY raw mode for Esc key detection
if command -v stty >/dev/null 2>&1 && command -v dd >/dev/null 2>&1; then
    saved_stty=$(stty -g < "$TTY_DEV" 2>/dev/null)
    if stty -echo -icanon min 0 time 1 < "$TTY_DEV" 2>/dev/null; then
        can_poll=1
    else
        log_msg "infinity-splash: warning: Esc polling unavailable"
    fi
else
    log_msg "infinity-splash: warning: Esc polling unavailable (no stty/dd)"
fi

# --- 11-row x 47-col Infinity Solid Block Art Definition ---
ART_1="      ████████                 ████████        "
ART_2="    ███▀    ▀███             ███▀    ▀███      "
ART_3="   ██▀        ▀██           ██▀        ▀██     "
ART_4="  ██           ▀██         ██▀          ██     "
ART_5="  ██             ▀██     ██▀            ██     "
ART_6="  ▀██             ▀██   ██▀            ██▀     "
ART_7="    ▀██             ▀████▀            ██▀      "
ART_8="      ▀██            ████            ██▀       "
ART_9="        ▀██        ██▀  ▀██        ██▀         "
ART_10="          ▀██    ██▀      ▀██    ██▀           "
ART_11="            ██████          ██████             "
ART_C_1="   ██████       ██████   "
ART_C_2=" ██▀    ▀██   ██▀    ▀██ "
ART_C_3=" ██      ██   ██      ██ "
ART_C_4=" ▀██    ██▀   ▀██    ██▀ "
ART_C_5="   ██████       ██████   "
ART_COLOR_1="38;5;39"
ART_COLOR_2="38;5;33"
ART_COLOR_3="38;5;27"
ART_COLOR_4="38;5;63"
ART_COLOR_5="38;5;99"
ART_COLOR_6="38;5;135"
ART_COLOR_7="38;5;99"
ART_COLOR_8="38;5;63"
ART_COLOR_9="38;5;27"
ART_COLOR_10="38;5;33"
ART_COLOR_11="38;5;39"

# Progress Bar Frames (width 15)
PROG_0="  o            "
PROG_1="    o          "
PROG_2="      o        "
PROG_3="        o      "
PROG_4="          o    "
PROG_5="        o      "
PROG_6="      o        "
PROG_7="    o          "

# Ring animation: 12 positions on a circle (relative offsets from center)
RING_X_1=0; RING_Y_1=-3
RING_X_2=3; RING_Y_2=-3
RING_X_3=5; RING_Y_3=-2
RING_X_4=6; RING_Y_4=0
RING_X_5=5; RING_Y_5=2
RING_X_6=3; RING_Y_6=3
RING_X_7=0; RING_Y_7=3
RING_X_8=-3; RING_Y_8=3
RING_X_9=-5; RING_Y_9=2
RING_X_10=-6; RING_Y_10=0
RING_X_11=-5; RING_Y_11=-2
RING_X_12=-3; RING_Y_12=-3
RING_LEN=12
ring_idx=1

# Layout calculations
COMPACT=0
if [ "$cols" -lt 50 ] || [ "$rows" -lt 23 ]; then
    COMPACT=1
fi
if [ "$COMPACT" -eq 1 ]; then
    # Compact: art + title + ring + hint
    top_row=$(( (rows - 13) / 2 ))
    [ "$top_row" -lt 1 ] && top_row=1
    title_row=$((top_row + 7))
    title_col=$(( (cols - 21) / 2 + 1 ))
    [ "$title_col" -lt 1 ] && title_col=1
    ring_row=$((top_row + 10))
    ring_col=$((cols / 2 + 1))
    [ "$ring_col" -lt 1 ] && ring_col=1
    hint_row=$((top_row + 12))
    hint_col=$(( (cols - 31) / 2 + 1 ))
    [ "$hint_col" -lt 1 ] && hint_col=1
else
    # Full: art + title + ring + hint
    top_row=$(( (rows - 22) / 2 ))
    [ "$top_row" -lt 1 ] && top_row=1
    left_col=$(( (cols - 47) / 2 + 1 ))
    [ "$left_col" -lt 1 ] && left_col=1
    title_row=$((top_row + 12))
    title_col=$(( (cols - 21) / 2 + 1 ))
    [ "$title_col" -lt 1 ] && title_col=1
    ring_row=$((top_row + 16))
    ring_col=$((cols / 2 + 1))
    [ "$ring_col" -lt 1 ] && ring_col=1
    hint_row=$((top_row + 21))
    hint_col=$(( (cols - 31) / 2 + 1 ))
    [ "$hint_col" -lt 1 ] && hint_col=1
fi

paint_black_screen() {
    out "${ESC}[0m${ESC}[40m${ESC}[?25l${ESC}[2J${ESC}[H"
    local r=1
    while [ $r -le "$rows" ]; do
        out "${ESC}[${r};1H${ESC}[0m${ESC}[40m${ESC}[K"
        r=$((r + 1))
    done
}

redraw_splash_elements() {
    out "${ESC}[0m${ESC}[40m${ESC}[?25l"
    if [ "$COMPACT" -eq 1 ]; then
        local r=1 rpos line color
        while [ $r -le 5 ]; do
            rpos=$((top_row + r - 1))
            eval "line=\"\$ART_C_$r\""
            eval "color=\"\$ART_COLOR_$((r * 2))\""
            out "${ESC}[${rpos};$(((cols - 25) / 2 + 1))H${ESC}[0m${ESC}[40m${ESC}[${color:-1;36}m${line}"
            r=$((r + 1))
        done
    else
        local r=1 rpos line color
        while [ $r -le 11 ]; do
            rpos=$((top_row + r - 1))
            eval "line=\"\$ART_$r\""
            eval "color=\"\$ART_COLOR_$r\""
            out "${ESC}[${rpos};${left_col}H${ESC}[0m${ESC}[40m${ESC}[${color:-1;36}m${line}"
            r=$((r + 1))
        done
    fi
    out "${ESC}[${title_row};${title_col}H${ESC}[0m${ESC}[40m${ESC}[1;97mI n f i n i t y   O S"
    out "${ESC}[${hint_row};${hint_col}H${ESC}[0m${ESC}[40m${ESC}[37mPress Esc to show boot messages${ESC}[0m${ESC}[40m"
}

draw_full_splash() {
    paint_black_screen
    redraw_splash_elements
    # Write ready file after first draw
    if [ "$READY_FILE_WRITTEN" -eq 0 ]; then
        READY_FILE_WRITTEN=1
        echo $$ > "$READY_FILE" 2>/dev/null
        log_msg "infinity-splash: started (tty=$TTY_DEV size=${cols}x${rows})"
    fi
}

draw_text_view() {
    out "${ESC}[0m${ESC}[40m${ESC}[2J${ESC}[1;1H${ESC}[1;37mInfinity OS - boot messages (Esc to return to splash)${ESC}[0m${ESC}[40m"
    local text_rows=$((rows - 2))
    [ "$text_rows" -lt 1 ] && text_rows=1

    local content=""
    if [ -r "$LOG_FILE" ] && [ -s "$LOG_FILE" ]; then
        if command -v tail >/dev/null 2>&1; then
            content=$(tail -n "$text_rows" "$LOG_FILE" 2>/dev/null)
        else
            content=$(cat "$LOG_FILE" 2>/dev/null)
        fi
    elif command -v dmesg >/dev/null 2>&1; then
        if command -v tail >/dev/null 2>&1; then
            content=$(dmesg 2>/dev/null | tail -n "$text_rows")
        else
            content=$(dmesg 2>/dev/null)
        fi
    else
        content="No boot log available."
    fi

    local line_num=2
    printf '%s\n' "$content" | while IFS= read -r line; do
        if [ $line_num -le $((rows)) ]; then
            # Trim line to term width
            local trimmed=$(printf '%.*s' "$cols" "$line")
            out "${ESC}[${line_num};1H${ESC}[0m${ESC}[40m${ESC}[K${trimmed}"
            line_num=$((line_num + 1))
        fi
    done
}

# Mode & loop state variables
VIEW_MODE="splash"
path_idx=1
frame_count=0
esc_cooldown=0
refresh_timer=0

case "$MAX_FRAMES" in ''|*[!0-9]*) MAX_FRAMES=0 ;; esac

draw_full_splash

# Main Animator Loop
while true; do
    if [ "$MAX_FRAMES" -gt 0 ] && [ "$frame_count" -ge "$MAX_FRAMES" ]; then
        cleanup
        exit 0
    fi
    frame_count=$((frame_count + 1))

    # Re-check terminal size every 25 frames
    if [ $((frame_count % 25)) -eq 0 ]; then
        if command -v stty >/dev/null 2>&1; then
            sz=$(stty size < "$TTY_DEV" 2>/dev/null)
            if [ -n "$sz" ]; then
                new_rows=${sz%% *}
                new_cols=${sz##* }
                case "$new_rows" in ''|*[!0-9]*) new_rows=24 ;; esac
                case "$new_cols" in ''|*[!0-9]*) new_cols=80 ;; esac
                if [ "$new_rows" -ne "$rows" ] || [ "$new_cols" -ne "$cols" ]; then
                    rows="$new_rows"
                    cols="$new_cols"
                    if [ "$rows" -eq 0 ] || [ "$cols" -eq 0 ]; then
                        rows=25
                        cols=80
                    fi
                    COMPACT=0
                    if [ "$cols" -lt 50 ] || [ "$rows" -lt 23 ]; then
                        COMPACT=1
                    fi
                    # Recompute layout
                    if [ "$COMPACT" -eq 1 ]; then
                        top_row=$(( (rows - 13) / 2 ))
                        [ "$top_row" -lt 1 ] && top_row=1
                        title_row=$((top_row + 7))
                        title_col=$(( (cols - 21) / 2 + 1 ))
                        [ "$title_col" -lt 1 ] && title_col=1
                        ring_row=$((top_row + 10))
                        ring_col=$((cols / 2 + 1))
                        [ "$ring_col" -lt 1 ] && ring_col=1
                        hint_row=$((top_row + 12))
                        hint_col=$(( (cols - 31) / 2 + 1 ))
                        [ "$hint_col" -lt 1 ] && hint_col=1
                    else
                        top_row=$(( (rows - 22) / 2 ))
                        [ "$top_row" -lt 1 ] && top_row=1
                        left_col=$(( (cols - 47) / 2 + 1 ))
                        [ "$left_col" -lt 1 ] && left_col=1
                        title_row=$((top_row + 12))
                        title_col=$(( (cols - 21) / 2 + 1 ))
                        [ "$title_col" -lt 1 ] && title_col=1
                        ring_row=$((top_row + 16))
                        ring_col=$((cols / 2 + 1))
                        [ "$ring_col" -lt 1 ] && ring_col=1
                        hint_row=$((top_row + 21))
                        hint_col=$(( (cols - 31) / 2 + 1 ))
                        [ "$hint_col" -lt 1 ] && hint_col=1
                    fi
                    draw_full_splash
                fi
            fi
        fi
    fi

    # Input Polling & Pacing
    # Non-blocking poll: dd runs in background and is killed after one frame
    # delay, so a termios reset by another process can never freeze the
    # animation (or defer SIGTERM) inside a blocking dd read.
    char=""
    if [ "$can_poll" -eq 1 ]; then
        stty -echo -icanon min 0 time 1 < "$TTY_DEV" 2>/dev/null
        rm -f "${PID_FILE}.key" 2>/dev/null
        dd if="$TTY_DEV" bs=1 count=1 of="${PID_FILE}.key" 2>/dev/null &
        dd_pid=$!
        sleep "$FRAME_DELAY" 2>/dev/null || sleep 1
        kill "$dd_pid" 2>/dev/null
        wait "$dd_pid" 2>/dev/null
        if [ -f "${PID_FILE}.key" ]; then
            char=$(cat "${PID_FILE}.key" 2>/dev/null)
            rm -f "${PID_FILE}.key" 2>/dev/null
        fi
    else
        sleep "$FRAME_DELAY" 2>/dev/null || sleep 1
    fi

    # Esc key detection and toggle handler
    if [ -n "$char" ]; then
        case "$char" in
            "$ESC"*)
                if [ $esc_cooldown -eq 0 ]; then
                    esc_cooldown=3
                    if [ "$can_poll" -eq 1 ]; then
                        stty min 0 time 0 < "$TTY_DEV" 2>/dev/null
                        dd if="$TTY_DEV" bs=128 count=1 >/dev/null 2>&1 &
                        dd_pid=$!
                        sleep 0.05 2>/dev/null || sleep 1
                        kill "$dd_pid" 2>/dev/null
                        wait "$dd_pid" 2>/dev/null
                        stty min 0 time 1 < "$TTY_DEV" 2>/dev/null
                    fi
                    if [ "$VIEW_MODE" = "splash" ]; then
                        VIEW_MODE="text"
                        refresh_timer=0
                        draw_text_view
                    else
                        VIEW_MODE="splash"
                        draw_full_splash
                    fi
                fi
                ;;
        esac
    fi

    if [ $esc_cooldown -gt 0 ]; then
        esc_cooldown=$((esc_cooldown - 1))
    fi

    if [ "$VIEW_MODE" = "splash" ]; then
        # Periodically recover screen from stray kernel messages without full clear
        if [ $((frame_count % 25)) -eq 0 ]; then
            redraw_splash_elements
        fi

        # Ring animation: bright head + fading trail
        ring_idx=$(( (ring_idx % RING_LEN) + 1 ))
        # Clear previous ring positions (normal blue dots)
        i=1
        while [ $i -le $RING_LEN ]; do
            if [ $i -ne $ring_idx ]; then
                eval "x=\$RING_X_$i"
                eval "y=\$RING_Y_$i"
                out "${ESC}[$((ring_row + y));$((ring_col + x))H${ESC}[0m${ESC}[40m${ESC}[34m."
            fi
            i=$((i + 1))
        done
        # Draw trail (last 3 positions)
        for t in 1 2 3; do
            ti=$(( (ring_idx - t + RING_LEN) % RING_LEN + 1 ))
            eval "x=\$RING_X_$ti"
            eval "y=\$RING_Y_$ti"
            case $t in
                1) sgr="1;36" char="o" ;;
                2) sgr="36" char="o" ;;
                3) sgr="34" char="." ;;
            esac
            out "${ESC}[$((ring_row + y));$((ring_col + x))H${ESC}[0m${ESC}[40m${ESC}[${sgr}m${char}"
        done
        # Draw head (bright)
        eval "x=\$RING_X_$ring_idx"
        eval "y=\$RING_Y_$ring_idx"
        out "${ESC}[$((ring_row + y));$((ring_col + x))H${ESC}[0m${ESC}[40m${ESC}[1;97mo"
    else
        # Text view mode: refresh timer
        refresh_timer=$((refresh_timer + 1))
        if [ $refresh_timer -ge 10 ]; then
            draw_text_view
            refresh_timer=0
        fi
    fi
done
