#!/bin/sh
set -eu

target="${1:-}"

# Self-resolving guard: handle unexpanded or missing placeholders gracefully
case "$target" in
    ""|*"@""@"*|'${ROOT}'|'$ROOT'|'{ROOT}')
        echo "WARNING: Target argument '$target' is empty or an unexpanded placeholder. Auto-detecting target from /proc/mounts..." >&2

        resolved_target=""
        seen_mnts=""
        resolved_count=0

        while read -r dev mnt fstype rest; do
            case "$mnt" in
                /tmp/calamares-root-?*)
                    relative="${mnt#/tmp/calamares-root-}"
                    case "$relative" in */*) continue ;; esac

                    case "$dev" in
                        /dev/*)
                            case "$fstype" in
                                ext4|btrfs|xfs)
                                    case " $seen_mnts " in
                                        *" $mnt "*) continue ;;
                                    esac
                                    seen_mnts="$seen_mnts $mnt"
                                    resolved_target="$mnt"
                                    resolved_count=$((resolved_count + 1))
                                    ;;
                            esac
                            ;;
                    esac
                    ;;
            esac
        done < /proc/mounts

        if [ "$resolved_count" -eq 1 ] && [ -n "$resolved_target" ]; then
            echo "INFO: Successfully auto-resolved target mountpoint to '$resolved_target'" >&2
            target="$resolved_target"
        else
            echo "ERROR: Auto-detection failed: found $resolved_count candidate mountpoints (expected exactly 1)" >&2
            exit 1
        fi
        ;;
esac

if [ "$target" = "/" ]; then
    echo "ERROR: Target path cannot be root filesystem '/' when running installation guard" >&2
    exit 1
fi

case "$target" in
    */) target="${target%?}" ;;
esac

if [ ! -d "$target" ]; then
    echo "ERROR: Target path '$target' is not a directory" >&2
    exit 1
fi

target_src=""
target_fstype=""
while read -r dev mnt fstype rest; do
    if [ "$mnt" = "$target" ]; then
        target_src="$dev"
        target_fstype="$fstype"
    fi
done < /proc/mounts

if [ -z "$target_src" ]; then
    echo "ERROR: Target mountpoint '$target' not found in /proc/mounts" >&2
    exit 1
fi

case "$target_src" in
    /dev/*) ;;
    *)
        echo "ERROR: Mount source '$target_src' for '$target' is not a block device under /dev/" >&2
        exit 1
        ;;
esac

case "$target_fstype" in
    tmpfs|ramfs|overlay|squashfs|aufs)
        echo "ERROR: Invalid memory/overlay filesystem '$target_fstype' detected on '$target'" >&2
        exit 1
        ;;
    ext4|btrfs|xfs)
        ;;
    *)
        echo "WARNING: Unexpected filesystem type '$target_fstype' on '$target'"
        ;;
esac

avail_kb=$(df -Pk "$target" | awk 'NR==2 {print $4}')
case "$avail_kb" in
    ''|*[!0-9]*)
        echo "ERROR: Failed to determine numeric available space on '$target'" >&2
        exit 1
        ;;
esac

if [ "$avail_kb" -lt 4194304 ]; then
    avail_mib=$((avail_kb / 1024))
    echo "ERROR: Insufficient free space on '$target': ${avail_mib} MiB available, 4096 MiB required" >&2
    exit 1
fi

avail_mib=$((avail_kb / 1024))
echo "OK: Target '$target' mounted from $target_src ($target_fstype) with ${avail_mib} MiB available"
exit 0
