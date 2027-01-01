#!/bin/sh
# infinity-umount - last Calamares exec step (dontChroot), replaces the
# stock umount module. Kills processes still living in the target chroot,
# syncs after the bootloader writes, unmounts nested extraMounts
# deepest-first, lazy-unmounts only as a last resort. set -u, not -e:
# every path must still try to reach the Finish page.
set -u

ROOT="${1:-}"
log() { printf 'infinity-umount: %s\n' "$*"; }
warn() { printf 'infinity-umount: WARNING: %s\n' "$*" >&2; }

case "$ROOT" in
    /tmp/calamares-root-?*) ;;
    *) echo "infinity-umount: ERROR: unsafe ROOT '${ROOT}'" >&2; exit 1 ;;
esac
case "$ROOT" in */) ROOT="${ROOT%?}" ;; esac
mountpoint -q "$ROOT" 2>/dev/null || {
    echo "infinity-umount: ERROR: '${ROOT}' is not a mountpoint" >&2; exit 1; }

# Belt-and-braces: install-time policy-rc.d must not ship (final removes
# it too; if final was skipped the target still boots service-capable).
rm -f "${ROOT}/usr/sbin/policy-rc.d" 2>/dev/null || true

mounts_under() {
    awk -v t="$ROOT" '$2 == t || substr($2, 1, length(t) + 1) == t "/" { print $2 }' \
        /proc/mounts | awk '{ print length($0), $0 }' | sort -rn | cut -d' ' -f2-
}
log "mounts under ${ROOT} (deepest first):"
mounts_under | while IFS= read -r mp; do log "  ${mp}"; done

# Exclude self + ancestors (Calamares itself) + PID 1 from any kill.
exclude=" $$ 1 "
curr="$$"
while [ "$curr" -gt 1 ]; do
    ppid="$(awk '$1 == "PPid:" { print $2 }' "/proc/${curr}/status" 2>/dev/null)"
    case "$ppid" in ''|*[!0-9]*) break ;; esac
    exclude="${exclude}${ppid} "
    curr="$ppid"
done

# Strong holders only: chrooted into ROOT, or executing from ROOT.
# cwd/fd-only holders may be Calamares/live apps: log, never kill.
holders=""
for pdir in /proc/[0-9]*; do
    pid="${pdir#/proc/}"
    case "$exclude" in *" ${pid} "*) continue ;; esac
    [ "$(awk '{ print $3 }' "${pdir}/stat" 2>/dev/null)" = "Z" ] && continue
    proot="$(readlink "${pdir}/root" 2>/dev/null || true)"
    pexe="$(readlink "${pdir}/exe" 2>/dev/null || true)"
    strong=0
    [ "$proot" = "$ROOT" ] && strong=1
    case "$pexe" in "${ROOT}"/*) strong=1 ;; esac
    if [ "$strong" -eq 1 ]; then
        holders="${holders} ${pid}"
        log "holder pid=${pid} root=${proot} exe=${pexe} cmd=$(tr '\0' ' ' < "${pdir}/cmdline" 2>/dev/null)"
    else
        pcwd="$(readlink "${pdir}/cwd" 2>/dev/null || true)"
        case "$pcwd" in
            "$ROOT"|"${ROOT}"/*) log "cwd-only holder (not killed) pid=${pid} cwd=${pcwd}" ;;
        esac
    fi
done

if [ -n "$holders" ]; then
    log "terminating target holders:${holders}"
    # shellcheck disable=SC2086
    kill -TERM $holders 2>/dev/null || true
    i=0
    while [ "$i" -lt 5 ]; do
        alive=""
        for pid in $holders; do
            [ -d "/proc/${pid}" ] && \
            [ "$(awk '{ print $3 }' "/proc/${pid}/stat" 2>/dev/null)" != "Z" ] && \
                alive="${alive} ${pid}"
        done
        [ -z "$alive" ] && break
        sleep 1; i=$((i + 1))
    done
    if [ -n "${alive:-}" ]; then
        warn "killing surviving holders:${alive}"
        # shellcheck disable=SC2086
        kill -KILL $alive 2>/dev/null || true
        sleep 2
    fi
fi

sync
mount --make-rprivate "$ROOT" 2>/dev/null || true

lazy_used=0
unmount_one() {
    mp="$1"
    mountpoint -q "$mp" 2>/dev/null || return 0
    try=0
    while [ "$try" -lt 3 ]; do
        umount "$mp" 2>/dev/null && { log "unmounted ${mp}"; return 0; }
        try=$((try + 1)); sleep 1
    done
    warn "busy, lazy-unmounting ${mp} (holders above; already synced)"
    lazy_used=1
    umount -l "$mp" 2>/dev/null || warn "lazy unmount failed for ${mp}"
}

# Known nested order first, then anything else deepest-first, then ROOT.
for rel in sys/firmware/efi/efivars run/udev dev/pts boot/efi run dev sys proc; do
    unmount_one "${ROOT}/${rel}"
done
guard=0
while [ "$guard" -lt 32 ]; do
    guard=$((guard + 1))
    next="$(mounts_under | grep -vx "$ROOT" | head -n1)"
    [ -z "$next" ] && break
    unmount_one "$next"
done
unmount_one "$ROOT"
sync

if mountpoint -q "$ROOT" 2>/dev/null; then
    echo "infinity-umount: ERROR: ${ROOT} still mounted" >&2
    mounts_under >&2
    exit 1
fi
[ "$lazy_used" -eq 1 ] && warn "finished with lazy unmount(s); install data was synced first"
log "target unmounted cleanly"
exit 0
