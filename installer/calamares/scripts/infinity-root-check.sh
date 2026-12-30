#!/bin/sh
set -eu

target="${1:-}"
if [ -z "$target" ]; then
    echo "ERROR: Missing required target mountpoint argument" >&2
    exit 1
fi

if [ "$target" != "/" ]; then
    case "$target" in
        */) target="${target%?}" ;;
    esac
fi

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
        echo "WARNING: Unexpected filesystem type '$target_fstype' on '$target'" >&2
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
