#!/usr/bin/env bash
# division of labour (target-setup chroot script owns user/sudoers/live-strip/setuid/NM-polkit/hostname/locale/keyboard/timezone/skel/splash/GRUB cmdline/update-initramfs -u; this script only remainder, runs after it, before grubcfg/bootloader; deliberately no sudoers/apt/ufw/hostname/locale/keyboard/timezone/user changes because old version conflicted: full sudoers overwrote narrow allowlist, apt upgrade needed network, ufw disable, host /proc hostname write, locale/keyboard clobber, wrong polkit filename).

set -euo pipefail

ROOT="${1:-}"

if [ -z "${ROOT}" ] || [ ! -d "${ROOT}" ] || [ "${ROOT}" = "/" ]; then
    echo "Error: Invalid or unsafe ROOT directory provided: '${ROOT}'" >&2
    exit 1
fi

echo "infinity-final: Checking NetworkManager polkit rules..."
if [ -d "${ROOT}/etc/NetworkManager/system-connections" ]; then
    find "${ROOT}/etc/NetworkManager/system-connections" -type f -exec sed -i '/^auth-polkit=false$/d' {} + 2>/dev/null || true
fi

HAS_INITRD=0
if [ -n "$(find "${ROOT}/boot" -maxdepth 1 \( -name 'initrd.img-*' -o -name 'initramfs-*' \) -size +0c 2>/dev/null)" ]; then
    HAS_INITRD=1
fi

if [ "${HAS_INITRD}" -eq 0 ]; then
    echo "infinity-final: Generating initramfs (this can take a long time on slow hardware/TCG)..."
    if ! chroot "${ROOT}" update-initramfs -c -k all; then
        echo "Error: failed to generate initramfs via update-initramfs." >&2
        exit 1
    fi
else
    echo "infinity-final: Valid initrd already exists, skipping generation."
fi

echo "infinity-final: Verifying kernel and initrd images..."
if [ -z "$(find "${ROOT}/boot" -maxdepth 1 -name 'vmlinuz-*' -size +0c 2>/dev/null)" ] || \
   [ -z "$(find "${ROOT}/boot" -maxdepth 1 \( -name 'initrd.img-*' -o -name 'initramfs-*' \) -size +0c 2>/dev/null)" ]; then
    echo "Error: Missing valid kernel or initrd image in ${ROOT}/boot." >&2
    exit 1
fi

# Verify /etc/fstab exists and contains a root mount line
echo "infinity-final: Verifying /etc/fstab..."
if [ ! -s "${ROOT}/etc/fstab" ]; then
    echo "Error: ${ROOT}/etc/fstab is missing or empty." >&2
    exit 1
fi
if ! awk '$2 == "/" {found=1} END {exit !found}' "${ROOT}/etc/fstab"; then
    echo "Error: ${ROOT}/etc/fstab does not contain a root mount line (field 2 == /)." >&2
    exit 1
fi

echo "infinity-final: Syncing filesystems..."
sync
# Install-time daemon block ends here: grubcfg/bootloader start no
# services, and the installed system must not ship policy-rc.d.
rm -f "${ROOT}/usr/sbin/policy-rc.d"
echo "infinity-final script completed successfully."
