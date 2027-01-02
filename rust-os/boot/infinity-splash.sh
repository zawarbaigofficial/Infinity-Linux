#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Infinity OS Contributors
#
# infinity-splash - Boot splash for Infinity OS
#
# EXACT ART RULE: The supplied JPEG (1344x756, 16:9, dark navy ~#040C19) contains:
#   - Large glass infinity symbol centered
#   - Small infinity symbol centered at 50%/74% of image (bbox 633-709, 519-601)
#   - "INFINITY LINUX" text at ~85% Y
# This art must be shown EXACTLY: no crop, no stretch-distort, no recolor.
# Letterbox/pad with dark navy 0x040C19 when framebuffer aspect differs.
#
# TWO PHASES:
#   (a) initramfs: busybox only (sh, dd, gunzip, stty, tail, tr, sleep, kill, rm,
#       mkdir, cat, printf builtin). NO ffmpeg, NO python.
#   (b) rootfs: /usr/bin/ffmpeg exists, full coreutils.
#
# OVERLAY ANIMATION ONLY: Blue circulating arc/spinner of dots around the small
# infinity center (50%, 74% of displayed image rect), radius ~55/756 of displayed
# image height. Underlying art pixels restored exactly when dots move.
#
# ESC KEY: Toggles between splash and boot-text view (3-frame cooldown).
#
# FAIL-SAFE: Splash problems must never break boot. Run mode exits 0 on setup
# failure after logging + showing visible text if TTY usable.
#
# TEST HOOK: INFINITY_SPLASH_FB_ALLOW_FILE=1 allows regular file for FB (testing).

# ============================================================================
# Configuration / Environment
# ============================================================================
FB_DEV="${INFINITY_SPLASH_FB:-/dev/fb0}"
FB_SYSFS="${INFINITY_SPLASH_FB_SYSFS:-/sys/class/graphics/fb0}"
ASSET_DIR="${INFINITY_SPLASH_ASSET_DIR:-/usr/share/infinity/boot}"
FRAME_DIR="${INFINITY_SPLASH_FRAME_DIR:-/run/infinity-splash}"
TTY_DEV="${INFINITY_SPLASH_TTY:-/dev/tty0}"
LOG_FILE="${INFINITY_SPLASH_LOG:-/run/infinity-boot.log}"
PID_FILE="${INFINITY_SPLASH_PIDFILE:-/run/infinity-splash.pid}"
FRAME_DELAY="${INFINITY_SPLASH_FRAME_DELAY:-0.08}"
MAX_FRAMES="${INFINITY_SPLASH_MAX_FRAMES:-0}"
CMDLINE_OVERRIDE="${INFINITY_SPLASH_CMDLINE:-}"
ALLOW_FB_FILE="${INFINITY_SPLASH_FB_ALLOW_FILE:-0}"

JPEG_FILE="${ASSET_DIR}/BootScreen.jpeg"
FRAME_FILE=""            # set by prepare_frame
PADDED_FRAME=""          # set if stride > W*4
FB_W=0 FB_H=0 FB_STRIDE=0 FB_BPP=0 FB_ORDER=""  # BGRA or RGBA
SRC_W=0 SRC_H=0 SRC_OX=0 SRC_OY=0                # source image geometry for rect calc
RECT_X=0 RECT_Y=0 RECT_W=0 RECT_H=0              # displayed art rect inside frame
SP_CX=0 SP_CY=0 SP_R=0 SP_D=0                    # spinner center, radius, dot size
FALLBACK_MODE=0
FALLBACK_REASON=""
SAVED_STTY=""
DRAWN_ONCE=0
VIEW_MODE="splash"   # splash | text
ESC_COOLDOWN=0
FRAME_COUNT=0
SP_POS=0
PREV_BOXES=""        # "x1 y1 w1 h1 x2 y2 w2 h2 ..."
TTY_FD=""
CURSOR_BLINK_SAVED=""
TTY_ROWS=25
TTY_COLS=80

# Spinner: 12 positions, cos/sin *1000
COS_TABLE="1000 866 500 0 -500 -866 -1000 -866 -500 0 500 866"
SIN_TABLE="0 500 866 1000 866 500 0 -500 -866 -1000 -866 -500"

# Blue shades (BGRA bytes, alpha=255, NO zero bytes so shell vars can hold them)
# Head: near-white cyan  (B=255, G=255, R=220, A=255) -> \377\377\334\377
# Trail1: bright cyan    (B=255, G=255, R=100, A=255) -> \377\377\144\377
# Trail2: blue           (B=255, G=180, R=10,  A=255) -> \377\264\012\377
# Trail3: deep blue      (B=255, G=100, R=10,  A=255) -> \377\144\012\377
# Trail4: darker blue    (B=200, G=60,  R=10,  A=255) -> \310\074\012\377
SHADE_HEAD=$(printf '\377\377\334\377')
SHADE_T1=$(printf '\377\377\144\377')
SHADE_T2=$(printf '\377\264\012\377')
SHADE_T3=$(printf '\377\144\012\377')
SHADE_T4=$(printf '\310\074\012\377')

# Navy fill pixel (BGRA) = 25,12,4,255 = \031\014\004\377
NAVY_PIXEL=$(printf '\031\014\004\377')

# ESC character for poll_esc
ESC=$(printf '\033')

# ============================================================================
# Logging
# ============================================================================
log_msg() {
    local msg="$1"
    local logdir
    case "$LOG_FILE" in */*) logdir="${LOG_FILE%/*}"; mkdir -p "$logdir" 2>/dev/null || true;; esac
    printf '%s\n' "$msg" >>"$LOG_FILE" 2>/dev/null || true
    [ -c /dev/ttyS0 ] && printf '%s\n' "$msg" >/dev/ttyS0 2>/dev/null || true
}

# ============================================================================
# Utility: read sysfs file
# ============================================================================
read_sysfs() {
    local file="$1"
    [ -r "$file" ] && cat "$file" 2>/dev/null || printf ''
}

# ============================================================================
# Utility: parse "W,H" from virtual_size
# ============================================================================
parse_virtual_size() {
    local vs=$(read_sysfs "${FB_SYSFS}/virtual_size")
    vs=$(printf '%s' "$vs" | tr -d '\n\r ')
    [ -z "$vs" ] && return 1
    FB_W="${vs%,*}"
    FB_H="${vs#*,}"
    case "$FB_W" in *[!0-9]*) return 1;; esac
    case "$FB_H" in *[!0-9]*) return 1;; esac
    [ "$FB_W" -ge 320 -a "$FB_W" -le 7680 -a "$FB_H" -ge 200 -a "$FB_H" -le 7680 ] || return 1
    return 0
}

# ============================================================================
# Utility: read stride, bpp, pixel order
# ============================================================================
read_fb_params() {
    local stride bpp roff
    stride=$(read_sysfs "${FB_SYSFS}/stride")
    bpp=$(read_sysfs "${FB_SYSFS}/bits_per_pixel")
    roff=$(read_sysfs "${FB_SYSFS}/red")

    stride=$(printf '%s' "$stride" | tr -d '\n\r ')
    bpp=$(printf '%s' "$bpp" | tr -d '\n\r ')
    case "$stride" in *[!0-9]*) return 1;; esac
    case "$bpp" in *[!0-9]*) return 1;; esac
    [ "$bpp" -eq 32 ] || return 1
    [ "$stride" -ge $((FB_W * 4)) ] || return 1

    FB_STRIDE=$stride
    FB_BPP=$bpp

    # red offset
    roff="${roff%%,*}"
    roff=$(printf '%s' "$roff" | tr -d '\n\r ')
    case "$roff" in *[!0-9]*) return 1;; esac
    if [ "$roff" -eq 16 ]; then
        FB_ORDER="BGRA"
    elif [ "$roff" -eq 0 ]; then
        FB_ORDER="RGBA"
    else
        return 1
    fi
    return 0
}

# ============================================================================
# Build a row of N pixels from a 4-byte pixel string (actual bytes, not escapes)
# Result stored in variable named by $1 (eval)
# ============================================================================
build_row_bytes() {
    local varname="$1" pixel="$2" count="$3"
    local row="" i=0
    while [ $i -lt $count ]; do
        row="${row}${pixel}"
        i=$((i + 1))
    done
    eval "${varname}=\${row}"
}

# ============================================================================
# Prepare frame: try cached, ffmpeg, pre-rendered, fallback
# Sets FRAME_FILE, PADDED_FRAME, SRC_W, SRC_H, SRC_OX, SRC_OY, FALLBACK_MODE, FALLBACK_REASON
# ============================================================================
prepare_frame() {
    local expected_size=$((FB_W * FB_H * 4))
    local cached="${FRAME_DIR}/boot-${FB_W}x${FB_H}-${FB_ORDER}.raw"

    # 1. Cached exact frame
    if [ -f "$cached" ]; then
        local sz
        set -- $(ls -l "$cached" 2>/dev/null) && sz=$5
        if [ "$sz" -eq "$expected_size" ]; then
            FRAME_FILE="$cached"
            SRC_W=$FB_W; SRC_H=$FB_H; SRC_OX=0; SRC_OY=0
            log_msg "Using cached frame: ${FB_W}x${FB_H} (${FB_ORDER})"
            return 0
        fi
    fi

    # 2. ffmpeg + JPEG (rootfs)
    if [ -x /usr/bin/ffmpeg ] && [ -f "$JPEG_FILE" ]; then
        local tmp="${cached}.tmp"
        local pixfmt="bgra"
        [ "$FB_ORDER" = "RGBA" ] && pixfmt="rgba"
        if /usr/bin/ffmpeg -v error -y -i "$JPEG_FILE" \
            -vf "scale=${FB_W}:${FB_H}:force_original_aspect_ratio=decrease,pad=${FB_W}:${FB_H}:(ow-iw)/2:(oh-ih)/2:color=0x040C19" \
            -frames:v 1 -pix_fmt "$pixfmt" -f rawvideo "$tmp" 2>/dev/null; then
            local sz
            set -- $(ls -l "$tmp" 2>/dev/null) && sz=$5
            if [ "$sz" -eq "$expected_size" ]; then
                cat "$tmp" >"$cached" 2>/dev/null && rm -f "$tmp"
                FRAME_FILE="$cached"
                SRC_W=$FB_W; SRC_H=$FB_H; SRC_OX=0; SRC_OY=0
                log_msg "Generated frame via ffmpeg: ${FB_W}x${FB_H} (${FB_ORDER})"
                return 0
            fi
            rm -f "$tmp"
        fi
    fi

    # 3. Pre-rendered exact size
    local prerendered="${ASSET_DIR}/boot-${FB_W}x${FB_H}.bgra.gz"
    if [ -f "$prerendered" ] && [ "$FB_ORDER" = "BGRA" ]; then
        if gunzip -c "$prerendered" >"$cached" 2>/dev/null; then
            local sz
            set -- $(ls -l "$cached" 2>/dev/null) && sz=$5
            if [ "$sz" -eq "$expected_size" ]; then
                FRAME_FILE="$cached"
                SRC_W=$FB_W; SRC_H=$FB_H; SRC_OX=0; SRC_OY=0
                log_msg "Using pre-rendered exact frame: ${FB_W}x${FB_H}"
                return 0
            fi
            rm -f "$cached"
        fi
    fi

    # 4. Largest pre-rendered that fits within FB_W x FB_H (BGRA only)
    if [ "$FB_ORDER" = "BGRA" ]; then
        local best="" best_w=0 best_h=0 best_area=0 f w h area
        for f in "${ASSET_DIR}"/boot-*.bgra.gz; do
            [ -f "$f" ] || continue
            f="${f##*/boot-}"; f="${f%.bgra.gz}"
            w="${f%x*}"; h="${f#*x}"
            case "$w" in *[!0-9]*) continue;; esac
            case "$h" in *[!0-9]*) continue;; esac
            [ "$w" -le "$FB_W" -a "$h" -le "$FB_H" ] || continue
            area=$((w * h))
            [ "$area" -gt "$best_area" ] && { best_area=$area; best_w=$w; best_h=$h; best="${ASSET_DIR}/boot-${w}x${h}.bgra.gz"; }
        done
        if [ -n "$best" ]; then
            local pw=$best_w ph=$best_h
            local ox=$(( (FB_W - pw) / 2 ))
            local oy=$(( (FB_H - ph) / 2 ))
            local row_bytes=$((pw * 4))
            local frame_row_bytes=$((FB_W * 4))
            local sub_raw="${FRAME_DIR}/sub.raw"

            # gunzip ONCE to sub.raw
            if ! gunzip -c "$best" >"$sub_raw" 2>/dev/null; then
                rm -f "$sub_raw"
                log_msg "Failed to gunzip pre-rendered ${pw}x${ph}"
            else
                # verify size
                local sz
                set -- $(ls -l "$sub_raw" 2>/dev/null) && sz=$5
                if [ "$sz" -eq $((pw * ph * 4)) ]; then
                    # Build navy row strings ONCE
                    local navy_row=""
                    build_row_bytes navy_row "$NAVY_PIXEL" "$FB_W"
                    local left_row="" right_row=""
                    [ $ox -gt 0 ] && build_row_bytes left_row "$NAVY_PIXEL" "$ox"
                    local right_w=$((FB_W - ox - pw))
                    [ $right_w -gt 0 ] && build_row_bytes right_row "$NAVY_PIXEL" "$right_w"

                    # Build frame sequentially
                    : >"$cached"
                    local i=0
                    while [ $i -lt $oy ]; do
                        printf '%s' "$navy_row" >>"$cached"
                        i=$((i + 1))
                    done
                    i=0
                    while [ $i -lt $ph ]; do
                        [ $ox -gt 0 ] && printf '%s' "$left_row" >>"$cached"
                        dd if="$sub_raw" bs=$row_bytes skip=$i count=1 2>/dev/null >>"$cached"
                        [ $right_w -gt 0 ] && printf '%s' "$right_row" >>"$cached"
                        i=$((i + 1))
                    done
                    i=$((oy + ph))
                    while [ $i -lt $FB_H ]; do
                        printf '%s' "$navy_row" >>"$cached"
                        i=$((i + 1))
                    done

                    sz=0
                    set -- $(ls -l "$cached" 2>/dev/null) && sz=$5
                    if [ "$sz" -eq "$expected_size" ]; then
                        FRAME_FILE="$cached"
                        SRC_W=$pw; SRC_H=$ph; SRC_OX=$ox; SRC_OY=$oy
                        log_msg "Composed frame from pre-rendered ${pw}x${ph} centered in ${FB_W}x${FB_H}"
                        rm -f "$sub_raw"
                        return 0
                    fi
                fi
                rm -f "$sub_raw" "$cached"
            fi
        fi
    fi

    # 5. Text fallback
    FALLBACK_MODE=1
    FALLBACK_REASON="${1:-no suitable frame source (fb=${FB_W}x${FB_H} order=${FB_ORDER})}"
    log_msg "FALLBACK: $FALLBACK_REASON"
    return 0
}

# ============================================================================
# Compute displayed art rect (letterboxed 1344x756 inside source SRC_W x SRC_H)
# and spinner params. Uses SRC_W, SRC_H, SRC_OX, SRC_OY.
# ============================================================================
compute_rect_and_spinner() {
    # Letterbox 1344x756 into SRC_W x SRC_H
    # Compare SRC_W * 756 vs SRC_H * 1344
    local cmp=$((SRC_W * 756 - SRC_H * 1344))
    if [ $cmp -le 0 ]; then
        # Width limited: rect_w = SRC_W, rect_h = SRC_W * 756 / 1344
        RECT_W=$SRC_W
        RECT_H=$((SRC_W * 756 / 1344))
        RECT_X=$SRC_OX
        RECT_Y=$((SRC_OY + (SRC_H - RECT_H) / 2))
    else
        # Height limited: rect_h = SRC_H, rect_w = SRC_H * 1344 / 756
        RECT_H=$SRC_H
        RECT_W=$((SRC_H * 1344 / 756))
        RECT_X=$((SRC_OX + (SRC_W - RECT_W) / 2))
        RECT_Y=$SRC_OY
    fi

    # Spinner center at 50%, 74% of displayed rect
    SP_CX=$((RECT_X + RECT_W / 2))
    SP_CY=$((RECT_Y + RECT_H * 740 / 1000))

    # Radius = rect_h * 55 / 756, min 18
    SP_R=$((RECT_H * 55 / 756))
    [ $SP_R -lt 18 ] && SP_R=18

    # Dot size = rect_h / 90, clamp 6..16
    SP_D=$((RECT_H / 90))
    [ $SP_D -lt 6 ] && SP_D=6
    [ $SP_D -gt 16 ] && SP_D=16

    log_msg "Rect: ${RECT_W}x${RECT_H} at (${RECT_X},${RECT_Y})  Spinner: center=(${SP_CX},${SP_CY}) R=${SP_R} D=${SP_D}"
}

# ============================================================================
# Build padded frame if stride > W*4
# ============================================================================
build_padded_frame() {
    [ -z "$FRAME_FILE" ] && return 1
    [ "$FB_STRIDE" -eq $((FB_W * 4)) ] && return 0

    local row_bytes=$((FB_W * 4))
    local pad=$((FB_STRIDE - row_bytes))
    PADDED_FRAME="${FRAME_DIR}/boot-${FB_W}x${FB_H}-${FB_ORDER}.padded"
    : >"$PADDED_FRAME"

    local y=0
    while [ $y -lt $FB_H ]; do
        dd if="$FRAME_FILE" bs=$row_bytes skip=$y count=1 2>/dev/null >>"$PADDED_FRAME"
        dd if=/dev/zero bs=1 count=$pad 2>/dev/null >>"$PADDED_FRAME"
        y=$((y + 1))
    done

    local expected=$((FB_STRIDE * FB_H))
    local sz
    set -- $(ls -l "$PADDED_FRAME" 2>/dev/null) && sz=$5
    [ "$sz" -eq "$expected" ] || { log_msg "Padded frame size mismatch"; PADDED_FRAME=""; return 1; }
    return 0
}

# ============================================================================
# Blit frame to framebuffer
# ============================================================================
blit_frame() {
    local src_file="$1"
    local bs=65536
    if dd if="$src_file" of="$FB_DEV" bs=$bs 2>/dev/null; then
        return 0
    fi
    return 1
}

# ============================================================================
# Restore a rectangular region from frame_file to fb
# frame_file stride = FB_W*4, fb stride = FB_STRIDE
# ============================================================================
restore_region() {
    local x="$1" y="$2" w="$3" h="$4"
    local src_row_bytes=$((FB_W * 4))
    local dst_row_bytes=$FB_STRIDE
    local run_bytes=$((w * 4))
    local i=0 src_off dst_off

    while [ $i -lt $h ]; do
        src_off=$(( (y + i) * src_row_bytes + x * 4 ))
        dst_off=$(( (y + i) * dst_row_bytes + x * 4 ))
        dd if="$FRAME_FILE" bs=1 skip=$src_off count=$run_bytes of="$FB_DEV" seek=$dst_off conv=notrunc 2>/dev/null || return 1
        i=$((i + 1))
    done
    return 0
}

# ============================================================================
# Precompute dot run strings for each shade and width
# Dot drawn as 3 horizontal runs: widths d/2, d, d/2; heights d/4, d/2, d/4
# Total height = d. We'll store 3 run-byte strings per shade.
# ============================================================================
precompute_dot_runs() {
    local d=$SP_D
    local w1=$((d / 2))
    local w2=$d
    local run_bytes1=$((w1 * 4))
    local run_bytes2=$((w2 * 4))

    local shade var
    for shade in HEAD T1 T2 T3 T4; do
        eval "pixel=\$SHADE_${shade}"
        build_row_bytes "RUN_${shade}_1" "$pixel" "$w1"
        build_row_bytes "RUN_${shade}_2" "$pixel" "$w2"
        build_row_bytes "RUN_${shade}_3" "$pixel" "$w1"
    done
}

# ============================================================================
# Draw a single dot at (cx, cy) with given shade (HEAD/T1/T2/T3/T4)
# Clips to screen bounds.
# ============================================================================
draw_dot() {
    local cx="$1" cy="$2" shade="$3"
    local d=$SP_D
    local w1=$((d / 2))
    local w2=$d
    local h1=$((d / 4))
    local h2=$((d / 2))
    local h3=$((d - h1 - h2))

    local run1 run2 run3
    eval "run1=\$RUN_${shade}_1"
    eval "run2=\$RUN_${shade}_2"
    eval "run3=\$RUN_${shade}_3"

    local y_start=$((cy - h1 - h2 / 2))
    local x1=$((cx - w1 / 2))
    local x2=$((cx - w2 / 2))
    local x3=$((cx - w1 / 2))
    local fb_h=$FB_H
    local fb_w=$FB_W
    local stride=$FB_STRIDE
    local i y off

    # Run 1 (top thin)
    i=0
    while [ $i -lt $h1 ]; do
        y=$((y_start + i))
        [ $y -ge 0 -a $y -lt $fb_h ] && [ $x1 -ge 0 -a $x1 -lt $fb_w ] && {
            off=$((y * stride + x1 * 4))
            printf '%s' "$run1" | dd of="$FB_DEV" bs=1 seek=$off conv=notrunc 2>/dev/null || true
        }
        i=$((i + 1))
    done

    # Run 2 (middle thick)
    i=0
    while [ $i -lt $h2 ]; do
        y=$((y_start + h1 + i))
        [ $y -ge 0 -a $y -lt $fb_h ] && [ $x2 -ge 0 -a $x2 -lt $fb_w ] && {
            off=$((y * stride + x2 * 4))
            printf '%s' "$run2" | dd of="$FB_DEV" bs=1 seek=$off conv=notrunc 2>/dev/null || true
        }
        i=$((i + 1))
    done

    # Run 3 (bottom thin)
    i=0
    while [ $i -lt $h3 ]; do
        y=$((y_start + h1 + h2 + i))
        [ $y -ge 0 -a $y -lt $fb_h ] && [ $x3 -ge 0 -a $x3 -lt $fb_w ] && {
            off=$((y * stride + x3 * 4))
            printf '%s' "$run3" | dd of="$FB_DEV" bs=1 seek=$off conv=notrunc 2>/dev/null || true
        }
        i=$((i + 1))
    done
}

# ============================================================================
# Get bounding box of a dot (for restore)
# ============================================================================
dot_bbox() {
    local cx="$1" cy="$2"
    local d=$SP_D
    local h1=$((d / 4))
    local h2=$((d / 2))
    local y1=$((cy - h1 - h2 / 2))
    local y2=$((y1 + d - 1))
    local x1=$((cx - d / 2))
    local x2=$((cx + d / 2))
    # Clamp
    [ $x1 -lt 0 ] && x1=0
    [ $y1 -lt 0 ] && y1=0
    [ $x2 -ge $FB_W ] && x2=$((FB_W - 1))
    [ $y2 -ge $FB_H ] && y2=$((FB_H - 1))
    [ $x1 -le $x2 -a $y1 -le $y2 ] && printf '%d %d %d %d' "$x1" "$y1" "$((x2 - x1 + 1))" "$((y2 - y1 + 1))"
}

# ============================================================================
# Spinner step: restore previous 5 dots, draw new 5 dots
# ============================================================================
spinner_step() {
    # Restore previous boxes (PREV_BOXES restored before any set -- clobbering)
    if [ -n "$PREV_BOXES" ]; then
        set -- $PREV_BOXES
        while [ $# -ge 4 ]; do
            restore_region "$1" "$2" "$3" "$4"
            shift 4
        done
    fi

    # Compute new positions and draw
    local boxes=""
    local idx=$SP_POS
    local shade_idx=0
    local shades="HEAD T1 T2 T3 T4"
    local i=0

    while [ $i -lt 5 ]; do
        local cos_val sin_val
        set -- $COS_TABLE; eval "cos_val=\${$(( (idx % 12) + 1 ))}"
        set -- $SIN_TABLE; eval "sin_val=\${$(( (idx % 12) + 1 ))}"

        local dot_x=$((SP_CX + cos_val * SP_R / 1000))
        local dot_y=$((SP_CY + sin_val * SP_R / 1000))

        local shade
        set -- $shades; eval "shade=\${$((shade_idx + 1))}"

        draw_dot "$dot_x" "$dot_y" "$shade"
        local bbox=$(dot_bbox "$dot_x" "$dot_y")
        [ -n "$bbox" ] && boxes="${boxes} ${bbox}"

        idx=$(( (idx - 1) % 12 ))
        [ $idx -lt 0 ] && idx=$((idx + 12))
        shade_idx=$((shade_idx + 1))
        i=$((i + 1))
    done

    # Build PREV_BOXES without leading space
    PREV_BOXES=""
    for box in $boxes; do
        PREV_BOXES="${PREV_BOXES} ${box}"
    done
    PREV_BOXES="${PREV_BOXES# }"
    SP_POS=$(( (SP_POS + 1) % 12 ))
}

# ============================================================================
# Text fallback draw (when FALLBACK_MODE=1)
# ============================================================================
draw_fallback() {
    [ -z "$TTY_FD" ] && return
    local cols=$TTY_COLS rows=$TTY_ROWS
    local title="I N F I N I T Y   L I N U X"
    local hint="Press Esc to show boot messages"
    local spinner_chars="|/-\\"
    local sp_char
    case $((FRAME_COUNT % 4)) in
        0) sp_char='|';;
        1) sp_char='/';;
        2) sp_char='-';;
        *) sp_char='\\';;
    esac

    if [ -z "$FALLBACK_DRAWN" ]; then
        # Full draw
        printf '\033[H\033[2J' >&3

        local title_row=10
        local title_col=$(( (cols - ${#title}) / 2 + 1 ))
        [ $title_col -lt 1 ] && title_col=1
        printf '\033[%d;%dH%s' "$title_row" "$title_col" "$title" >&3

        local spin_row=$((title_row + 2))
        local spin_text="Loading $sp_char"
        local spin_col=$(( (cols - ${#spin_text}) / 2 + 1 ))
        [ $spin_col -lt 1 ] && spin_col=1
        printf '\033[%d;%dH%s' "$spin_row" "$spin_col" "$spin_text" >&3

        local hint_row=$((rows - 2))
        local hint_col=$(( (cols - ${#hint}) / 2 + 1 ))
        [ $hint_col -lt 1 ] && hint_col=1
        printf '\033[%d;%dH%s' "$hint_row" "$hint_col" "$hint" >&3

        FALLBACK_DRAWN=1
        FALLBACK_SPIN_ROW=$spin_row
        FALLBACK_SPIN_COL=$spin_col
        FALLBACK_SPIN_TEXT="Loading $sp_char"
    else
        # Update only spinner char at its position
        local spin_text="Loading $sp_char"
        printf '\033[%d;%dH%s' "$FALLBACK_SPIN_ROW" "$FALLBACK_SPIN_COL" "$spin_text" >&3
    fi
}

# ============================================================================
# Text view: show boot messages
# ============================================================================
draw_text_view() {
    [ -z "$TTY_FD" ] && return
    local cols=$TTY_COLS rows=$TTY_ROWS
    printf '\033[H\033[2J' >&3
    printf '\033[1;1HInfinity OS - boot messages (Esc to return to splash)' >&3
    printf '\033[2;1H' >&3

    local content=""
    if [ -f "$LOG_FILE" ]; then
        content=$(tail -n $((rows - 3)) "$LOG_FILE" 2>/dev/null)
    else
        content=$(dmesg 2>/dev/null | tail -n $((rows - 3)))
    fi

    # Avoid IFS word-splitting/globbing: pipe through while read loop
    printf '%s\n' "$content" | {
        while IFS= read -r line; do
            printf '%.*s\n' "$cols" "$line" >&3
        done
    }
}

# ============================================================================
# Poll Esc key (non-blocking, background dd + sleep + kill)
# ============================================================================
poll_esc() {
    [ -z "$TTY_FD" ] && return 1
    local keyfile="${FRAME_DIR}/key.$$"
    : >"$keyfile"
    dd if="$TTY_DEV" bs=1 count=1 of="$keyfile" 2>/dev/null &
    local dd_pid=$!
    sleep "$FRAME_DELAY"
    kill $dd_pid 2>/dev/null
    wait $dd_pid 2>/dev/null
    local key=$(cat "$keyfile" 2>/dev/null)
    rm -f "$keyfile"
    [ "$key" = "$ESC" ] && return 0
    return 1
}

# ============================================================================
# Drain pending input (background dd bs=128)
# ============================================================================
drain_input() {
    [ -z "$TTY_FD" ] && return
    local drain_file="${FRAME_DIR}/drain.$$"
    : >"$drain_file"
    dd if="$TTY_DEV" bs=128 count=1 of="$drain_file" 2>/dev/null &
    local dd_pid=$!
    sleep 0.05
    kill $dd_pid 2>/dev/null
    wait $dd_pid 2>/dev/null
    rm -f "$drain_file"
}

# ============================================================================
# Cleanup handler
# ============================================================================
cleanup() {
    trap '' EXIT INT TERM HUP
    # Restore stty
    [ -n "$SAVED_STTY" ] && [ -c "$TTY_DEV" ] && stty "$SAVED_STTY" <"$TTY_DEV" 2>/dev/null || true
    # Restore cursor blink if we disabled it AND file writable
    [ -n "$CURSOR_BLINK_SAVED" ] && [ -w /sys/class/graphics/fbcon/cursor_blink ] && echo "$CURSOR_BLINK_SAVED" >/sys/class/graphics/fbcon/cursor_blink 2>/dev/null || true
    # ANSI reset, clear, show cursor on TTY
    [ -n "$TTY_FD" ] && printf '\033[0m\033[H\033[2J\033[?25h' >&3 2>/dev/null || true
    # Remove pidfile if ours
    if [ -f "$PID_FILE" ]; then
        local pid
        pid=$(cat "$PID_FILE" 2>/dev/null)
        [ "$pid" = "$$" ] && rm -f "$PID_FILE" 2>/dev/null || true
    fi
    # Remove ready file
    rm -f "${PID_FILE}.ready" 2>/dev/null || true
    exit 0
}

# ============================================================================
# enabled subcommand
# ============================================================================
cmd_enabled() {
    local cmdline="$CMDLINE_OVERRIDE"
    [ -z "$cmdline" ] && cmdline=$(cat /proc/cmdline 2>/dev/null)
    # Whole word match for infinity.splash=0, infinity.debug=1, nosplash
    case " $cmdline " in
        *' infinity.splash=0 '*|*' infinity.debug=1 '*|*' nosplash '*)
            return 1
            ;;
    esac
    # TTY must be readable+writable char device
    [ -c "$TTY_DEV" -a -r "$TTY_DEV" -a -w "$TTY_DEV" ] || return 1
    return 0
}

# ============================================================================
# stop subcommand
# ============================================================================
cmd_stop() {
    [ -f "$PID_FILE" ] || return 0
    local pid
    pid=$(cat "$PID_FILE" 2>/dev/null)
    case "$pid" in *[!0-9]*) return 0;; esac
    [ -d "/proc/$pid" ] || { rm -f "$PID_FILE" "${PID_FILE}.ready"; return 0; }
    local cmdline
    cmdline=$(tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null)
    case "$cmdline" in *infinity-splash*) ;;
    *) return 0;;
    esac
    kill -TERM "$pid" 2>/dev/null || true
    local i=0
    while [ $i -lt 20 ] && [ -d "/proc/$pid" ]; do
        sleep 0.1
        i=$((i + 1))
    done
    [ -d "/proc/$pid" ] && kill -KILL "$pid" 2>/dev/null || true
    rm -f "$PID_FILE" "${PID_FILE}.ready" 2>/dev/null || true
    return 0
}

# ============================================================================
# run subcommand
# ============================================================================
cmd_run() {
    local src
    # Check enabled
    if ! cmd_enabled; then
        log_msg "Splash disabled by cmdline or TTY not available"
        return 0
    fi

    # Prevent double-run
    if [ -f "$PID_FILE" ]; then
        local pid
        pid=$(cat "$PID_FILE" 2>/dev/null)
        case "$pid" in *[!0-9]*) ;;
        *)
            [ -d "/proc/$pid" ] && {
                local cmdline
                cmdline=$(tr '\0' ' ' <"/proc/$pid/cmdline" 2>/dev/null)
                case "$cmdline" in *infinity-splash*)
                    log_msg "Splash already running (pid $pid)"
                    return 0
                    ;;
            esac
            }
        esac
    fi

    # Write pidfile
    mkdir -p "${PID_FILE%/*}" 2>/dev/null || true
    printf '%s\n' "$$" >"$PID_FILE"

    # Traps
    trap cleanup EXIT INT TERM HUP
    trap '' TTIN TTOU

    # Open TTY on fd 3
    exec 3>"$TTY_DEV" || { log_msg "Cannot open TTY $TTY_DEV"; return 0; }
    TTY_FD=3

    # Save stty
    SAVED_STTY=$(stty -g <"$TTY_DEV" 2>/dev/null || printf '')

    # Disable cursor blink if possible
    CURSOR_BLINK_SAVED=$(cat /sys/class/graphics/fbcon/cursor_blink 2>/dev/null || printf '')
    [ -n "$CURSOR_BLINK_SAVED" ] && echo 0 >/sys/class/graphics/fbcon/cursor_blink 2>/dev/null || true

    # Raw-ish TTY for Esc polling
    stty -echo -icanon min 0 time 1 <"$TTY_DEV" 2>/dev/null || true

    # Determine rows/cols
    local size
    size=$(stty size <"$TTY_DEV" 2>/dev/null || printf '25 80')
    set -- $size
    TTY_ROWS=$1
    TTY_COLS=$2
    case "$TTY_ROWS" in *[!0-9]*) TTY_ROWS=25;; esac
    case "$TTY_COLS" in *[!0-9]*) TTY_COLS=80;; esac
    [ $TTY_ROWS -lt 10 ] && TTY_ROWS=25
    [ $TTY_COLS -lt 40 ] && TTY_COLS=80

    # Hide cursor
    printf '\033[?25l' >&3

    # Read FB geometry
    if ! parse_virtual_size || ! read_fb_params; then
        FALLBACK_MODE=1
        FALLBACK_REASON="FB geometry/params unreadable or not 32bpp"
        log_msg "FALLBACK: $FALLBACK_REASON"
    fi

    # Validate FB device
    if [ $FALLBACK_MODE -eq 0 ]; then
        if [ "$ALLOW_FB_FILE" = "1" ]; then
            [ -e "$FB_DEV" ] || { FALLBACK_MODE=1; FALLBACK_REASON="FB device not found"; }
        else
            [ -c "$FB_DEV" -a -w "$FB_DEV" ] || { FALLBACK_MODE=1; FALLBACK_REASON="FB device not writable char device"; }
        fi
    fi

    # Prepare frame (unless fallback)
    if [ $FALLBACK_MODE -eq 0 ]; then
        prepare_frame
        [ -z "$FRAME_FILE" ] && { FALLBACK_MODE=1; FALLBACK_REASON="Frame preparation failed"; }
    fi

    # Validate MAX_FRAMES numeric
    case "$MAX_FRAMES" in *[!0-9]*) MAX_FRAMES=0;; esac
    # Validate FRAME_DELAY non-empty
    [ -z "$FRAME_DELAY" ] && FRAME_DELAY=0.08

    # If image mode, compute rect/spinner and build padded frame if needed
    if [ $FALLBACK_MODE -eq 0 ]; then
        compute_rect_and_spinner
        precompute_dot_runs
        build_padded_frame
        # Blit initial frame
        src="$FRAME_FILE"
        [ -n "$PADDED_FRAME" ] && src="$PADDED_FRAME"
        if blit_frame "$src"; then
            DRAWN_ONCE=1
            log_msg "Splash started: image mode ${FB_W}x${FB_H} (src ${SRC_W}x${SRC_H}@${SRC_OX},${SRC_OY})"
            # Write ready file after first successful draw
            printf '%s\n' "$$" >"${PID_FILE}.ready"
        else
            log_msg "Blit failed, falling back to text"
            FALLBACK_MODE=1
            FALLBACK_REASON="Framebuffer blit failed"
        fi
    fi

    if [ $FALLBACK_MODE -eq 1 ]; then
        log_msg "Splash started: text fallback - $FALLBACK_REASON"
        draw_fallback
        DRAWN_ONCE=1
        printf '%s\n' "$$" >"${PID_FILE}.ready"
    fi

    # Main loop
    while [ $MAX_FRAMES -eq 0 -o $FRAME_COUNT -lt $MAX_FRAMES ]; do
        FRAME_COUNT=$((FRAME_COUNT + 1))

        # Poll Esc
        if poll_esc; then
            if [ $ESC_COOLDOWN -eq 0 ]; then
                if [ "$VIEW_MODE" = "splash" ]; then
                    VIEW_MODE="text"
                    draw_text_view
                    FALLBACK_DRAWN=""  # reset fallback flag when leaving splash
                else
                    VIEW_MODE="splash"
                    # Redraw full frame
                    if [ $FALLBACK_MODE -eq 0 ]; then
                        src="$FRAME_FILE"
                        [ -n "$PADDED_FRAME" ] && src="$PADDED_FRAME"
                        blit_frame "$src"
                        PREV_BOXES=""  # reset after full blit (dots erased)
                        spinner_step
                    else
                        FALLBACK_DRAWN=""  # reset fallback flag when re-entering fallback
                        draw_fallback
                    fi
                fi
                ESC_COOLDOWN=3
                drain_input
            fi
        fi

        if [ $ESC_COOLDOWN -gt 0 ]; then
            ESC_COOLDOWN=$((ESC_COOLDOWN - 1))
        fi

        # Periodic full redraw in splash view (every 50 frames)
        if [ "$VIEW_MODE" = "splash" -a $FALLBACK_MODE -eq 0 ]; then
            if [ $((FRAME_COUNT % 50)) -eq 0 ]; then
                src="$FRAME_FILE"
                [ -n "$PADDED_FRAME" ] && src="$PADDED_FRAME"
                blit_frame "$src"
                PREV_BOXES=""  # reset after full blit (dots erased)
            fi
            spinner_step
        elif [ "$VIEW_MODE" = "text" ]; then
            # Refresh text view every 10 frames
            [ $((FRAME_COUNT % 10)) -eq 0 ] && draw_text_view
        else
            # Fallback mode: redraw fallback each frame for spinner animation
            draw_fallback
        fi

        # Small sleep if frame_delay not consumed by poll_esc
        # poll_esc already sleeps FRAME_DELAY, so we're paced.
    done

    return 0
}

# ============================================================================
# Main
# ============================================================================
usage() {
    cat <<EOF
Usage: infinity-splash {run|stop|enabled} [--tty DEV] [--log FILE] [--pidfile FILE]
       infinity-splash -h|--help

Environment overrides:
  INFINITY_SPLASH_FB           Framebuffer device (default /dev/fb0)
  INFINITY_SPLASH_FB_SYSFS     Sysfs path (default /sys/class/graphics/fb0)
  INFINITY_SPLASH_ASSET_DIR    Asset directory (default /usr/share/infinity/boot)
  INFINITY_SPLASH_FRAME_DIR    Frame cache directory (default /run/infinity-splash)
  INFINITY_SPLASH_TTY          TTY device (default /dev/tty0)
  INFINITY_SPLASH_LOG          Log file (default /run/infinity-boot.log)
  INFINITY_SPLASH_PIDFILE      PID file (default /run/infinity-splash.pid)
  INFINITY_SPLASH_FRAME_DELAY  Frame delay seconds (default 0.08)
  INFINITY_SPLASH_MAX_FRAMES   Max frames (0=forever, default 0)
  INFINITY_SPLASH_CMDLINE      Kernel cmdline content for testing
  INFINITY_SPLASH_FB_ALLOW_FILE=1  Allow regular file for FB (testing)
EOF
}

# Parse args
CMD=""
while [ $# -gt 0 ]; do
    case "$1" in
        run|stop|enabled) CMD="$1"; shift;;
        -h|--help) usage; exit 0;;
        --tty) TTY_DEV="$2"; shift 2;;
        --log) LOG_FILE="$2"; shift 2;;
        --pidfile) PID_FILE="$2"; shift 2;;
        *) printf 'Unknown option: %s\n' "$1" >&2; usage >&2; exit 1;;
    esac
done

[ -z "$CMD" ] && { usage >&2; exit 1; }

# Ensure frame dir exists
mkdir -p "$FRAME_DIR" 2>/dev/null || true

case "$CMD" in
    enabled) cmd_enabled; exit $?;;
    stop) cmd_stop; exit 0;;
    run) cmd_run; exit 0;;
esac

exit 0