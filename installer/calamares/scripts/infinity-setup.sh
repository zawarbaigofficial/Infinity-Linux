#!/usr/bin/env bash
set -euo pipefail

# Infinity OS setup script executed as root inside the live target system ($1 = @@ROOT@@)
# Prior to user creation and cleanup stages, this script prepares the skeleton user environment
# and preserves live-session configurations for newly provisioned user accounts.

ROOT="${1:-}"

if [ -z "${ROOT}" ]; then
    echo "Error: ROOT path argument is missing." >&2
    exit 1
fi

if [ ! -d "${ROOT}" ]; then
    echo "Error: ROOT path '${ROOT}' is not a valid directory." >&2
    exit 1
fi

if [ "${ROOT}" = "/" ]; then
    echo "Error: ROOT path cannot be root '/'." >&2
    exit 1
fi

# Ensure required system groups exist in target root environment
chroot "${ROOT}" groupadd -f plugdev || echo "Warning: failed to ensure group plugdev exists" >&2
chroot "${ROOT}" groupadd -f netdev || echo "Warning: failed to ensure group netdev exists" >&2

# Prepare skeleton configuration directory
mkdir -p "${ROOT}/etc/skel/.config"

# Carry over live session configuration if present (non-critical)
if [ -d "${ROOT}/home/live/.config" ]; then
    if ! rsync -a --exclude="Trash/" "${ROOT}/home/live/.config/" "${ROOT}/etc/skel/.config/" 2>&1; then
        echo "Warning: rsync of live config failed; continuing." >&2
    fi
    if [ -z "$(ls -A "${ROOT}/etc/skel/.config" 2>/dev/null)" ]; then
        echo "Warning: /etc/skel/.config is empty after carryover; continuing." >&2
    fi
else
    echo "Warning: /home/live/.config does not exist; skipping live config carryover." >&2
    if [ -f "${ROOT}/etc/xdg/mimeapps.list" ]; then
        mkdir -p "${ROOT}/etc/skel/.config"
        if ! cp -a "${ROOT}/etc/xdg/mimeapps.list" "${ROOT}/etc/skel/.config/" 2>&1; then
            echo "Warning: cp of mimeapps.list failed; continuing." >&2
        fi
    fi
fi
mkdir -p "${ROOT}/etc/skel/.config/labwc"

# Copy shell initialization if present
if [ -f "${ROOT}/home/live/.bashrc" ]; then
    cp -f "${ROOT}/home/live/.bashrc" "${ROOT}/etc/skel/.bashrc"
fi

# Ensure standard XDG user directories exist within skel
mkdir -p "${ROOT}/etc/skel/Desktop" \
         "${ROOT}/etc/skel/Documents" \
         "${ROOT}/etc/skel/Downloads" \
         "${ROOT}/etc/skel/Music" \
         "${ROOT}/etc/skel/Pictures" \
         "${ROOT}/etc/skel/Public" \
         "${ROOT}/etc/skel/Templates" \
         "${ROOT}/etc/skel/Videos"

# Set ownership of skel to root
chown -R root:root "${ROOT}/etc/skel" || true
