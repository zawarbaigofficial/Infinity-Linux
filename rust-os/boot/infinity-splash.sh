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
PROC_FB="${INFINITY_SPLASH_PROC_FB:-/proc/fb}"
SYSFS_ROOT="${INFINITY_SPLASH_SYSFS_ROOT:-/sys/class/graphics}"
FB_WAIT_TRIES="${INFINITY_SPLASH_FB_WAIT_TRIES:-20}"
FFMPEG_BIN="${INFINITY_SPLASH_FFMPEG:-}"
FBSET_BIN="${INFINITY_SPLASH_FBSET:-fbset}"
LAST_FB_DIAG=""
FB_CANDIDATES=""
FB_PROC_NAMES=""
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
# Framebuffer geometry detection (robust for efifb/simpledrm: missing
# stride/bits_per_pixel/red, mode-only geometry, fb1 vs fb0, fbset fallback)
# ============================================================================
is_uint() {
	case "$1" in
		''|*[!0-9]*) return 1 ;;
		*) return 0 ;;
	esac
}

parse_wxh() {
	local str="$1"
	# Strip all whitespace first
	str=$(printf '%s' "$str" | tr -d ' \n\r\t')
	# Strip leading non-digits one by one
	while true; do
		case "$str" in
			[0-9]*) break ;;
			?*) str=${str#?} ;;
			*) return 1 ;;
		esac
	done
	local w h
	# Split on comma or x
	case "$str" in
		*,*) w="${str%%,*}"; h="${str#*,}" ;;
		*x*) w="${str%%x*}"; h="${str#*x}" ;;
		*) return 1 ;;
	esac
	# Strip trailing non-digits from width and height
	w="${w%%[!0-9]*}"
	h="${h%%[!0-9]*}"
	is_uint "$w" && is_uint "$h" || return 1
	[ "$w" -ge 320 ] && [ "$w" -le 7680 ] && [ "$h" -ge 200 ] && [ "$h" -le 7680 ] || return 1
	FB_W="$w"
	FB_H="$h"
	return 0
}

_fb_add_candidate() {
	local path="$1"
	case " $FB_CANDIDATES " in
		*" $path "*) ;;
		*) FB_CANDIDATES="$FB_CANDIDATES $path" ;;
	esac
}

detect_fb_geometry() {
	FB_W=0
	FB_H=0
	FB_STRIDE=0
	FB_BPP=0
	FB_ORDER=""
	LAST_FB_DIAG=""
	FB_CANDIDATES=""
	FB_PROC_NAMES=""

	# Candidate 1: FB_SYSFS verbatim
	_fb_add_candidate "$FB_SYSFS"

	# Candidate 2: SYSFS_ROOT/${FB_DEV##*/}
	_fb_add_candidate "$SYSFS_ROOT/${FB_DEV##*/}"

	# Candidate 3: fb0 fb1 fb2 under SYSFS_ROOT
	_fb_add_candidate "$SYSFS_ROOT/fb0"
	_fb_add_candidate "$SYSFS_ROOT/fb1"
	_fb_add_candidate "$SYSFS_ROOT/fb2"

	# Candidate 4: from /proc/fb
	if [ -r "$PROC_FB" ]; then
		local line num name
		while IFS= read -r line; do
			case "$line" in
				'') continue ;;
				*)
					set -- $line
					num="$1"
					name="$2"
					case "$num" in
						''|*[!0-9]*) continue ;;
					esac
					_fb_add_candidate "$SYSFS_ROOT/fb$num"
					FB_PROC_NAMES="$FB_PROC_NAMES $num:$name"
					;;
			esac
		done < "$PROC_FB"
	fi

	local cand vs_val mode_val modes_val bpp_val stride_val red_val name_val
	local first_mode w1 h1 w2 h2 driver fb_base fb_cur pair
	for cand in $FB_CANDIDATES; do
		[ -d "$cand" ] || continue
		vs_val=$(read_sysfs "$cand/virtual_size")
		mode_val=$(read_sysfs "$cand/mode")
		modes_val=$(read_sysfs "$cand/modes")
		bpp_val=$(read_sysfs "$cand/bits_per_pixel")
		stride_val=$(read_sysfs "$cand/stride")
		red_val=$(read_sysfs "$cand/red")
		name_val=$(read_sysfs "$cand/name")

		# Strip whitespace
		vs_val=$(printf '%s' "$vs_val" | tr -d ' \n\r\t')
		mode_val=$(printf '%s' "$mode_val" | tr -d ' \n\r\t')
		bpp_val=$(printf '%s' "$bpp_val" | tr -d ' \n\r\t')
		stride_val=$(printf '%s' "$stride_val" | tr -d ' \n\r\t')
		red_val=$(printf '%s' "$red_val" | tr -d ' \n\r\t')
		name_val=$(printf '%s' "$name_val" | tr -d ' \n\r\t')

		# Parse geometry from virtual_size
		if parse_wxh "$vs_val"; then
			w1=$FB_W; h1=$FB_H
			# Try mode as alternative
			if parse_wxh "$mode_val"; then
				w2=$FB_W; h2=$FB_H
				if [ "$w2" = "$w1" ] && [ "$h2" -lt "$h1" ] && [ $((h1 % h2)) -eq 0 ] && [ $((h1 / h2)) -gt 1 ]; then
					FB_W=$w2; FB_H=$h2
				else
					FB_W=$w1; FB_H=$h1
				fi
			else
				FB_W=$w1; FB_H=$h1
			fi
		elif parse_wxh "$mode_val"; then
			# already set
			:
		elif [ -n "$modes_val" ]; then
			first_mode=$modes_val
			case "$first_mode" in
				*"
"*) first_mode=${first_mode%%"
"*} ;;
			esac
			if ! parse_wxh "$first_mode"; then
				LAST_FB_DIAG="candidate $cand rejected: cannot parse geometry raw vs='$vs_val' mode='$mode_val' bpp='$bpp_val' stride='$stride_val' red='$red_val'"
				continue
			fi
		else
			LAST_FB_DIAG="candidate $cand rejected: no geometry raw vs='$vs_val' mode='$mode_val' bpp='$bpp_val' stride='$stride_val' red='$red_val'"
			continue
		fi

		# bpp
		if [ -n "$bpp_val" ]; then
			is_uint "$bpp_val" || { LAST_FB_DIAG="candidate $cand rejected: bpp not uint raw vs='$vs_val' mode='$mode_val' bpp='$bpp_val' stride='$stride_val' red='$red_val'"; continue; }
			[ "$bpp_val" -eq 32 ] || { LAST_FB_DIAG="candidate $cand rejected: bpp not 32 raw vs='$vs_val' mode='$mode_val' bpp='$bpp_val' stride='$stride_val' red='$red_val'"; continue; }
			FB_BPP=32
		else
			FB_BPP=32
		fi

		# stride
		if [ -n "$stride_val" ]; then
			is_uint "$stride_val" || { LAST_FB_DIAG="candidate $cand rejected: stride not uint raw vs='$vs_val' mode='$mode_val' bpp='$bpp_val' stride='$stride_val' red='$red_val'"; continue; }
			[ "$stride_val" -ge $((FB_W * 4)) ] || { LAST_FB_DIAG="candidate $cand rejected: stride too small raw vs='$vs_val' mode='$mode_val' bpp='$bpp_val' stride='$stride_val' red='$red_val'"; continue; }
			FB_STRIDE=$stride_val
		else
			FB_STRIDE=$((FB_W * 4))
		fi

		# red
		red_val="${red_val%%,*}"
		case "$red_val" in
			''|*[!0-9]*) FB_ORDER=BGRA ;;
			16) FB_ORDER=BGRA ;;
			0) FB_ORDER=RGBA ;;
			*) { LAST_FB_DIAG="candidate $cand rejected: red unexpected value raw vs='$vs_val' mode='$mode_val' bpp='$bpp_val' stride='$stride_val' red='$red_val'"; continue; } ;;
		esac

		# driver
		driver="$name_val"
		if [ -z "$driver" ]; then
			local num="${cand##*/fb}"
			case "$num" in
				*[!0-9]*) driver=unknown ;;
				*)
					driver=unknown
					for pair in $FB_PROC_NAMES; do
						case "$pair" in
							"$num":*) driver=${pair#*:}; break ;;
						esac
					done
					;;
			esac
		fi

		fb_base=${cand##*/}
		case $fb_base in fb[0-9]*)
			case $FB_DEV in /dev/fb*)
				fb_cur=${FB_DEV##*/}
				if [ "$fb_base" != "$fb_cur" ] && [ -c "/dev/$fb_base" ]; then
					log_msg "Switching FB_DEV from $FB_DEV to /dev/$fb_base (geometry from sysfs $cand)"
					FB_DEV="/dev/$fb_base"
				fi
				;;
			esac
			;;
		esac
		LAST_FB_DIAG="sysfs:$cand ${FB_W}x${FB_H} stride=$FB_STRIDE bpp=$FB_BPP order=$FB_ORDER driver=$driver raw vs='$vs_val' mode='$mode_val' bpp='$bpp_val' stride='$stride_val' red='$red_val'"
		log_msg "FB geometry OK via $LAST_FB_DIAG"
		return 0
	done

	# fbset fallback
	if [ -x "$FBSET_BIN" ] || command -v "$FBSET_BIN" >/dev/null 2>&1; then
		if [ -e "$FB_DEV" ]; then
			local geo_line rgba_line
			local w h vw vh bpp stride rgba r_off g_off b_off a_off
			local geometry_parsed=0
			# Use heredoc to avoid subshell
			while IFS= read -r geo_line; do
				case "$geo_line" in
					*geometry*)
						set -- $geo_line
						shift
						w=$1; h=$2; vw=$3; vh=$4; bpp=$5
						is_uint "$w" && is_uint "$h" && is_uint "$bpp" || continue
						[ "$bpp" -eq 32 ] || continue
						[ "$w" -ge 320 ] && [ "$w" -le 7680 ] && [ "$h" -ge 200 ] && [ "$h" -le 7680 ] || continue
						FB_W=$w; FB_H=$h; FB_BPP=32; FB_STRIDE=$((w * 4))
						geometry_parsed=1
						;;
					*rgba*)
						if [ $geometry_parsed -eq 0 ]; then
							continue
						fi
						set -- $geo_line
						shift
						rgba=$1
						r_off="${rgba%%,*}"; rgba="${rgba#*,}"
						g_off="${rgba%%,*}"; rgba="${rgba#*,}"
						b_off="${rgba%%,*}"; rgba="${rgba#*,}"
						a_off="$rgba"
						# Extract offset after slash
						r_off="${r_off#*/}"; g_off="${g_off#*/}"; b_off="${b_off#*/}"; a_off="${a_off#*/}"
						case "$r_off" in
							16) FB_ORDER=BGRA ;;
							0) FB_ORDER=RGBA ;;
							*) FB_ORDER=BGRA ;;
						esac
						driver="fbset"
						LAST_FB_DIAG="fbset:$FB_DEV ${FB_W}x${FB_H} stride=$FB_STRIDE bpp=$FB_BPP order=$FB_ORDER driver=$driver raw geometry='$geo_line' rgba='$rgba_line'"
						log_msg "FB geometry OK via $LAST_FB_DIAG"
						return 0
						;;
				esac
			done <<-EOF
			$("$FBSET_BIN" -fb "$FB_DEV" 2>/dev/null)
			EOF
			# If geometry parsed but no rgba line, accept with default BGRA
			if [ $geometry_parsed -eq 1 ]; then
				FB_ORDER=BGRA
				driver="fbset"
				LAST_FB_DIAG="fbset:$FB_DEV ${FB_W}x${FB_H} stride=$FB_STRIDE bpp=$FB_BPP order=$FB_ORDER driver=$driver (no rgba line)"
				log_msg "FB geometry OK via $LAST_FB_DIAG"
				return 0
			fi
		fi
	fi

	if [ -z "$LAST_FB_DIAG" ]; then
		LAST_FB_DIAG="no candidate dirs existed: $FB_CANDIDATES"
	fi
	return 1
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
# Locate ffmpeg (rootfs phase: PATH, /usr/bin, /newroot during initramfs)
# ============================================================================
find_ffmpeg() {
	local bin
	for bin in "$FFMPEG_BIN" $(command -v ffmpeg 2>/dev/null) /usr/bin/ffmpeg /bin/ffmpeg /usr/local/bin/ffmpeg /newroot/usr/bin/ffmpeg; do
		[ -x "$bin" ] && { echo "$bin"; return 0; }
	done
	return 1
}

# ============================================================================
# Prepare frame order: (1) cached, (2) pre-rendered exact-size .bgra.gz
# (BGRA only, no ffmpeg needed in initramfs), (3) ffmpeg + JPEG,
# (4) largest pre-rendered that fits, (5) text fallback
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

    # 2. Pre-rendered exact-size .bgra.gz (BGRA only; gunzip is in busybox)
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

    # 3. ffmpeg + JPEG (rootfs; exact-size pre-render above wins so
    # initramfs shows the frame without waiting for / probing ffmpeg)
    local ffmpeg_bin
    ffmpeg_bin=$(find_ffmpeg)
    if [ -n "$ffmpeg_bin" ] && [ -f "$JPEG_FILE" ]; then
        log_msg "preparing frame with $ffmpeg_bin"
        local tmp="${cached}.tmp"
        local pixfmt="bgra"
        [ "$FB_ORDER" = "RGBA" ] && pixfmt="rgba"
        if "$ffmpeg_bin" -v error -y -i "$JPEG_FILE" \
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
    [ -n "$CURSOR_BLINK_SAVED" ] && [ -w /sys/class/graphics/fbcon/cursor_blink ] && echo "$CURSOR_BLINK_SAVED" 2>/dev/null >/sys/class/graphics/fbcon/cursor_blink || true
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
    [ -n "$CURSOR_BLINK_SAVED" ] && echo 0 2>/dev/null >/sys/class/graphics/fbcon/cursor_blink || true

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

    # Read FB geometry (retry: efifb/simpledrm may probe late)
    local fb_ok=0 fb_try=0 fb_max=$FB_WAIT_TRIES
    is_uint "$fb_max" || fb_max=20
    [ "$fb_max" -lt 1 ] && fb_max=1
    while [ $fb_try -lt $fb_max ]; do
        fb_try=$((fb_try + 1))
        if detect_fb_geometry; then
            fb_ok=1
            break
        fi
        [ $fb_try -lt $fb_max ] && sleep 0.1
    done
    if [ $fb_ok -eq 0 ]; then
        FALLBACK_MODE=1
        FALLBACK_REASON="FB geometry/params unreadable or not 32bpp: $LAST_FB_DIAG"
        log_msg "FALLBACK: $FALLBACK_REASON"
    fi

    # Validate FB device. Rootfs phase: bochs-drm re-registers fb0 after the
    # initramfs simpledrm phase and devtmpfs node creation is async, so the
    # node can be missing/not-yet-writable on first check (geometry via sysfs
    # already OK). Wait, then mknod from sysfs major:minor if still missing.
    if [ $FALLBACK_MODE -eq 0 ]; then
        if [ "$ALLOW_FB_FILE" = "1" ]; then
            [ -e "$FB_DEV" ] || { FALLBACK_MODE=1; FALLBACK_REASON="FB device not found"; }
        else
            # Wait for devtmpfs to create the char device and make it writable
            _fb_retry=0
            while [ $_fb_retry -lt 20 ]; do
                if [ -c "$FB_DEV" ] && [ -w "$FB_DEV" ]; then
                    break
                fi
                _fb_retry=$((_fb_retry + 1))
                sleep 0.1
            done

            if [ -c "$FB_DEV" ] && [ -w "$FB_DEV" ]; then
                # Device ready
                :
            else
                # Try to create/fix device node if it matches /dev/fb* and we have sysfs major:minor
                case "$FB_DEV" in
                    /dev/fb*)
                        _fb_dev_info=""
                        if [ -n "$FB_SYSFS" ] && [ -r "$FB_SYSFS/dev" ]; then
                            _fb_dev_info=$(read_sysfs "$FB_SYSFS/dev")
                        fi
                        if [ -z "$_fb_dev_info" ] && [ -n "$SYSFS_ROOT" ]; then
                            _fb_name=${FB_DEV##*/}
                            if [ -r "$SYSFS_ROOT/$_fb_name/dev" ]; then
                                _fb_dev_info=$(read_sysfs "$SYSFS_ROOT/$_fb_name/dev")
                            fi
                        fi

                        if [ -n "$_fb_dev_info" ]; then
                            _fb_major=${_fb_dev_info%:*}
                            _fb_minor=${_fb_dev_info#*:}
                            if is_uint "$_fb_major" && is_uint "$_fb_minor" && command -v mknod >/dev/null 2>&1; then
                                # Remove non-char device node if present
                                if [ -e "$FB_DEV" ] && [ ! -c "$FB_DEV" ]; then
                                    log_msg "Removing non-char device at $FB_DEV"
                                    rm -f "$FB_DEV" 2>/dev/null || true
                                fi
                                log_msg "Creating FB device $FB_DEV with mknod c $_fb_major $_fb_minor"
                                mknod "$FB_DEV" c "$_fb_major" "$_fb_minor" 2>/dev/null || true
                                if command -v chmod >/dev/null 2>&1; then
                                    chmod 0660 "$FB_DEV" 2>/dev/null || true
                                fi
                            else
                                log_msg "Invalid major/minor from sysfs: $_fb_dev_info"
                            fi
                        else
                            log_msg "Could not read major:minor from sysfs for $FB_DEV"
                        fi
                        ;;
                esac

                # Re-check after potential mknod/chmod
                if [ -c "$FB_DEV" ] && [ -w "$FB_DEV" ]; then
                    # Device ready now
                    :
                else
                    # If char device exists but not writable, try chmod once
                    if [ -c "$FB_DEV" ] && [ ! -w "$FB_DEV" ] && command -v chmod >/dev/null 2>&1; then
                        log_msg "Attempting chmod 0660 on $FB_DEV"
                        chmod 0660 "$FB_DEV" 2>/dev/null || true
                        if [ -w "$FB_DEV" ]; then
                            # Fixed by chmod
                            :
                        else
                            FALLBACK_MODE=1
                            _fb_exists="no"; [ -e "$FB_DEV" ] && _fb_exists="yes"
                            _fb_is_char="no"; [ -c "$FB_DEV" ] && _fb_is_char="yes"
                            _fb_writable="no"; [ -w "$FB_DEV" ] && _fb_writable="yes"
                            FALLBACK_REASON="FB device not writable char device: path=$FB_DEV exists=$_fb_exists char=$_fb_is_char writable=$_fb_writable"
                        fi
                    else
                        FALLBACK_MODE=1
                        _fb_exists="no"; [ -e "$FB_DEV" ] && _fb_exists="yes"
                        _fb_is_char="no"; [ -c "$FB_DEV" ] && _fb_is_char="yes"
                        _fb_writable="no"; [ -w "$FB_DEV" ] && _fb_writable="yes"
                        FALLBACK_REASON="FB device not writable char device: path=$FB_DEV exists=$_fb_exists char=$_fb_is_char writable=$_fb_writable"
                    fi
                fi
            fi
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
  INFINITY_SPLASH_PROC_FB          /proc/fb
  INFINITY_SPLASH_SYSFS_ROOT       /sys/class/graphics
  INFINITY_SPLASH_FB_WAIT_TRIES    20
  INFINITY_SPLASH_FFMPEG           auto-detect
  INFINITY_SPLASH_FBSET            fbset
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