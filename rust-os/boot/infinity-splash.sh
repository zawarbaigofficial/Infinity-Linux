#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Infinity OS Contributors

# Infinity OS Boot Splash Animator (Plymouth replacement for initramfs & system)
# POSIX sh compliant - works with busybox ash, dash, and bash.

MODE_CMD=""
TTY_DEV="${INFINITY_SPLASH_TTY:-/dev/tty0}"
LOG_FILE="${INFINITY_SPLASH_LOG:-/run/infinity-boot.log}"
PID_FILE="${INFINITY_SPLASH_PIDFILE:-/run/infinity-splash.pid}"
FRAME_DELAY="${INFINITY_SPLASH_FRAME_DELAY:-0.1}"
MAX_FRAMES="${INFINITY_SPLASH_MAX_FRAMES:-0}"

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
    fi
    exit 0
fi

# Fall-safe check for 'run' mode: disabled -> exit 0 quietly
if ! is_enabled; then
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
                *infinity-splash*) exit 0 ;;
            esac
        else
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
    # Reset styles, show cursor, clear screen
    printf '%s' "${ESC}[0m${ESC}[?25h${ESC}[2J${ESC}[H" >&3 2>/dev/null
    if [ -f "$PID_FILE" ]; then
        pid=$(cat "$PID_FILE" 2>/dev/null)
        case "$pid" in
            ''|*[!0-9]*) pid="" ;;
        esac
        if [ "$pid" = "$$" ]; then
            rm -f "$PID_FILE" 2>/dev/null
        fi
    fi
    exit 0
}

# Register PID and set cleanup trap
pid_dir="${PID_FILE%/*}"
if [ "$pid_dir" != "$PID_FILE" ] && [ -n "$pid_dir" ]; then
    mkdir -p "$pid_dir" 2>/dev/null
fi
echo $$ > "$PID_FILE" 2>/dev/null

trap 'cleanup' EXIT INT TERM HUP

# Open TTY descriptor on fd 3
exec 3>"$TTY_DEV" 2>/dev/null || exit 0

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

# Fail-safe: fallback to text mode if terminal is too small
if [ "$cols" -lt 60 ] || [ "$rows" -lt 18 ]; then
    exit 0
fi

# Configure TTY raw mode for Esc key detection
if command -v stty >/dev/null 2>&1 && command -v dd >/dev/null 2>&1; then
    saved_stty=$(stty -g < "$TTY_DEV" 2>/dev/null)
    if stty -echo -icanon min 0 time 1 < "$TTY_DEV" 2>/dev/null; then
        can_poll=1
    fi
fi

# --- 11-row x 47-col Infinity Art Definition ---
ART_1="      .oOOOOOo.                 .oOOOOOo.      "
ART_2="    .oO'     'Oo.             .oO'     'Oo.    "
ART_3="   .O'         'O.           .O'         'O.   "
ART_4="  .O             'O.       .O'             'O.  "
ART_5="  o'               'o.   .o'               'o  "
ART_6="  O                  'O.O'                  O  "
ART_7="  o.               .o'   'o.               .o  "
ART_8="  'O.            .O'       'O.            .O'  "
ART_9="   'O.         .O'           'O.         .O'   "
ART_10="    'Oo.     .oO'             'Oo.     .oO'    "
ART_11="      'oOOOOOo'                 'oOOOOOo'      "

# 48-point coordinate path tracing the lemniscate figure-eight
PATH_COORDS="6,24 5,21 4,19 3,17 2,16 1,14 1,11 1,8 2,6 3,5 4,4 5,3 6,3 7,3 8,4 9,5 10,6 11,8 11,11 11,14 10,16 9,18 8,20 7,21 6,24 5,27 4,29 3,31 2,32 1,34 1,37 1,40 2,42 3,43 4,44 5,45 6,45 7,45 8,44 9,43 10,42 11,40 11,37 11,34 10,32 9,30 8,28 7,27"

get_art_char() {
    local r c line s i
    r="$1"
    c="$2"
    eval "line=\"\$ART_$r\""
    s="$line"
    i=1
    while [ "$i" -lt "$c" ]; do
        s="${s#?}"
        i=$((i + 1))
    done
    printf '%.1s' "$s"
}

# Pre-populate index-based lookup for coordinates and characters
path_len=0
for pt in $PATH_COORDS; do
    path_len=$((path_len + 1))
    r=${pt%,*}
    c=${pt#*,}
    ch=$(get_art_char "$r" "$c")
    [ -z "$ch" ] && ch=" "
    eval "P_$path_len=\"\$pt\""
    eval "C_$path_len=\"\$ch\""
done

# Progress Bar Frames (width 15)
PROG_0="  o            "
PROG_1="    o          "
PROG_2="      o        "
PROG_3="        o      "
PROG_4="          o    "
PROG_5="        o      "
PROG_6="      o        "
PROG_7="    o          "

# Centering offset calculations
top_row=$(( (rows - 17) / 2 ))
[ "$top_row" -lt 1 ] && top_row=1
left_col=$(( (cols - 47) / 2 + 1 ))
[ "$left_col" -lt 1 ] && left_col=1

title_row=$((top_row + 12))
title_col=$(( (cols - 21) / 2 + 1 ))

rule_row=$((top_row + 13))
rule_col=$(( (cols - 29) / 2 + 1 ))

prog_row=$((top_row + 14))
prog_col=$(( (cols - 15) / 2 + 1 ))

hint_row=$((top_row + 16))
hint_col=$(( (cols - 31) / 2 + 1 ))

draw_full_splash() {
    out "${ESC}[40m${ESC}[2J${ESC}[?25l"
    local r=1 rpos line
    while [ $r -le 11 ]; do
        rpos=$((top_row + r - 1))
        eval "line=\"\$ART_$r\""
        out "${ESC}[${rpos};${left_col}H${ESC}[34m${line}"
        r=$((r + 1))
    done
    out "${ESC}[${title_row};${title_col}H${ESC}[1;97mI n f i n i t y   O S"
    out "${ESC}[${rule_row};${rule_col}H${ESC}[34m. . . . . . . . . . . . . . ."
    out "${ESC}[${hint_row};${hint_col}H${ESC}[2;37mPress Esc to show boot messages${ESC}[0m${ESC}[40m"
}

draw_text_view() {
    out "${ESC}[40m${ESC}[2J${ESC}[1;1H${ESC}[2mInfinity OS - boot messages (Esc to return to splash)${ESC}[0m${ESC}[40m"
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
            out "${ESC}[${line_num};1H${ESC}[K${trimmed}"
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
        exit 0
    fi
    frame_count=$((frame_count + 1))

    # Input Polling & Pacing
    char=""
    if [ "$can_poll" -eq 1 ]; then
        char=$(dd if="$TTY_DEV" bs=1 count=1 2>/dev/null)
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
                        dd if="$TTY_DEV" bs=128 count=1 >/dev/null 2>&1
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
        # Periodically recover screen from stray kernel messages
        if [ $((frame_count % 25)) -eq 0 ]; then
            draw_full_splash
        fi

        # Update Progress Bar
        p_idx=$(( (frame_count / 2) % 8 ))
        eval "p_str=\"\$PROG_$p_idx\""
        out "${ESC}[${prog_row};${prog_col}H${ESC}[34m[${ESC}[1;36m${p_str}${ESC}[34m]"

        # Calculate trail indices
        head_i=$path_idx
        t1_i=$(( (head_i - 2 + path_len) % path_len + 1 ))
        t2_i=$(( (head_i - 3 + path_len) % path_len + 1 ))
        t3_i=$(( (head_i - 4 + path_len) % path_len + 1 ))
        t4_i=$(( (head_i - 5 + path_len) % path_len + 1 ))
        erase_i=$(( (head_i - 6 + path_len) % path_len + 1 ))

        # Erase trail end (restore original outline character)
        eval "pt=\"\$P_$erase_i\""; eval "ch=\"\$C_$erase_i\""
        r=${pt%,*}; c=${pt#*,}
        out "${ESC}[$((top_row + r - 1));$((left_col + c - 1))H${ESC}[34m${ch}"

        # Draw fading trail
        eval "pt=\"\$P_$t4_i\""; r=${pt%,*}; c=${pt#*,}
        out "${ESC}[$((top_row + r - 1));$((left_col + c - 1))H${ESC}[34m."

        eval "pt=\"\$P_$t3_i\""; r=${pt%,*}; c=${pt#*,}
        out "${ESC}[$((top_row + r - 1));$((left_col + c - 1))H${ESC}[1;34m."

        eval "pt=\"\$P_$t2_i\""; r=${pt%,*}; c=${pt#*,}
        out "${ESC}[$((top_row + r - 1));$((left_col + c - 1))H${ESC}[36mo"

        eval "pt=\"\$P_$t1_i\""; r=${pt%,*}; c=${pt#*,}
        out "${ESC}[$((top_row + r - 1));$((left_col + c - 1))H${ESC}[1;36mo"

        # Draw shine head
        eval "pt=\"\$P_$head_i\""; r=${pt%,*}; c=${pt#*,}
        out "${ESC}[$((top_row + r - 1));$((left_col + c - 1))H${ESC}[1;97m*"

        path_idx=$(( (path_idx % path_len) + 1 ))
    else
        # Text view mode: refresh timer
        refresh_timer=$((refresh_timer + 1))
        if [ $refresh_timer -ge 10 ]; then
            draw_text_view
            refresh_timer=0
        fi
    fi
done
