#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# infinity-setup - target chroot configuration after Calamares user creation
# Runs as root in the installed system chroot.

set -u

PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
export PATH
umask 022

log() { printf '[infinity-setup] %s\n' "$*"; }
warn() { printf '[infinity-setup] WARNING: %s\n' "$*" >&2; }
die() { printf '[infinity-setup] ERROR: %s\n' "$*" >&2; exit 1; }

USERNAME_ARG="${1:-}"
HOSTNAME_ARG="${2:-}"

# --- Username detection / validation ---
validate_username() {
    [ ${#1} -ge 1 ] && [ ${#1} -le 31 ] || return 1
    case "$1" in
        [a-z]*) ;;
        *) return 1 ;;
    esac
    case "$1" in
        *[!a-z0-9_-]*) return 1 ;;
    esac
    case "$1" in
        live|root) return 1 ;;
    esac
    return 0
}

if [ -n "$USERNAME_ARG" ]; then
    validate_username "$USERNAME_ARG" || die "Invalid username argument: $USERNAME_ARG"
    USERNAME="$USERNAME_ARG"
else
    log "No username argument; detecting target desktop user..."
    DETECTED_UID=""
    USERNAME=""
    while IFS=: read -r name _ uid _ _ home shell; do
        case "$uid" in
            ''|*[!0-9]*) continue ;;
        esac
        [ "$uid" -ge 1000 ] && [ "$uid" -le 59999 ] || continue
        [ "$name" = "live" ] && continue
        case "$shell" in
            */nologin|*/false|"") continue ;;
        esac
        validate_username "$name" || continue
        if [ -z "$DETECTED_UID" ] || [ "$uid" -lt "$DETECTED_UID" ]; then
            DETECTED_UID="$uid"
            USERNAME="$name"
            USER_HOME="$home"
            USER_SHELL="$shell"
        fi
    done < /etc/passwd
    [ -n "$USERNAME" ] || die "No suitable desktop user found (uid 1000-59999, not live, valid shell)."
    log "Detected user: $USERNAME (uid $DETECTED_UID)"
fi

# Get user details
entry=$(getent passwd "$USERNAME") || die "User $USERNAME not found in /etc/passwd"
USER_UID=$(printf '%s' "$entry" | cut -d: -f3)
USER_GID=$(printf '%s' "$entry" | cut -d: -f4)
USER_HOME=$(printf '%s' "$entry" | cut -d: -f6)
USER_SHELL=$(printf '%s' "$entry" | cut -d: -f7)

case "$USER_UID" in
    ''|*[!0-9]*) die "UID for $USERNAME is not numeric: $USER_UID" ;;
esac
[ "$USER_UID" -ge 1000 ] || die "User $USERNAME has uid $USER_UID < 1000"

case "$USER_HOME" in
    /home|/home/|/home/..|*/../*) die "User $USERNAME home directory is invalid: $USER_HOME" ;;
    /home/*) ;;
    *) die "User $USERNAME home directory not under /home: $USER_HOME" ;;
esac

# Fix shell if needed
case "$USER_SHELL" in
    */nologin|*/false|"")
        log "Fixing shell for $USERNAME to /bin/bash"
        usermod -s /bin/bash "$USERNAME" || warn "usermod -s /bin/bash failed for $USERNAME"
        ;;
esac

# --- Hostname ---
validate_hostname() {
    [ ${#1} -ge 1 ] && [ ${#1} -le 31 ] || return 1
    case "$1" in
        [A-Za-z0-9]*) ;;
        *) return 1 ;;
    esac
    case "$1" in
        *[!A-Za-z0-9-]*) return 1 ;;
    esac
    # last char alphanumeric
    last_char="${1#"${1%?}"}"
    case "$last_char" in
        [A-Za-z0-9]) ;;
        *) return 1 ;;
    esac
    return 0
}

HOSTNAME=""
if [ -n "$HOSTNAME_ARG" ]; then
    if validate_hostname "$HOSTNAME_ARG"; then
        HOSTNAME="$HOSTNAME_ARG"
    else
        warn "Invalid hostname argument: $HOSTNAME_ARG; falling back"
    fi
fi

if [ -z "$HOSTNAME" ]; then
    if [ -f /etc/hostname ]; then
        HOSTNAME=$(head -n1 /etc/hostname | tr -d ' \t\r\n')
        validate_hostname "$HOSTNAME" || HOSTNAME=""
    fi
fi
[ -n "$HOSTNAME" ] || HOSTNAME="Infinitylinux"

# Write /etc/hostname
printf '%s\n' "$HOSTNAME" > /etc/hostname || die "Failed to write /etc/hostname"

# --- /etc/hosts ---
HOSTS_TMP=$(mktemp) || die "mktemp failed for hosts"
chmod 0644 "$HOSTS_TMP" || die "chmod hosts tmp failed"
{
    printf '127.0.0.1\tlocalhost\n'
    printf '127.0.1.1\t%s\n' "$HOSTNAME"
    if [ -f /etc/hosts ]; then
        grep -v -E '^127\.0\.0\.1[[:space:]]|^127\.0\.1\.1[[:space:]]' /etc/hosts || true
    fi
} > "$HOSTS_TMP"
mv "$HOSTS_TMP" /etc/hosts || die "Failed to update /etc/hosts"

# --- Groups ---
for grp in plugdev netdev; do
    getent group "$grp" >/dev/null || groupadd "$grp" || warn "groupadd $grp failed"
done

EXISTING_GROUPS=""
for grp in video input audio render netdev plugdev sudo; do
    getent group "$grp" >/dev/null && EXISTING_GROUPS="${EXISTING_GROUPS:+$EXISTING_GROUPS,}$grp"
done
getent group sudo >/dev/null || die "sudo group does not exist; critical"

if [ -n "$EXISTING_GROUPS" ]; then
    usermod -aG "$EXISTING_GROUPS" "$USERNAME" || warn "usermod -aG failed for $USERNAME"
fi

# --- Sudoers ---
rm -f /etc/sudoers.d/live
SUDOERS_FILE="/etc/sudoers.d/$USERNAME"
mkdir -p /etc/sudoers.d
cat > "$SUDOERS_FILE" <<EOF
$USERNAME ALL=(root) NOPASSWD: /usr/bin/tee /etc/hostname, /usr/bin/tee /etc/hosts, /usr/bin/tee /etc/timezone, /usr/bin/tee /etc/default/locale, /usr/bin/tee /etc/default/keyboard, /usr/bin/tee /etc/infinity/privacy.conf, /usr/bin/tee /proc/sys/kernel/hostname
$USERNAME ALL=(root) NOPASSWD: /usr/bin/ln -sf /usr/share/zoneinfo/Etc/UTC /etc/localtime, /usr/bin/ln -sf /usr/share/zoneinfo/Asia/Dhaka /etc/localtime, /usr/bin/ln -sf /usr/share/zoneinfo/Asia/Kolkata /etc/localtime, /usr/bin/ln -sf /usr/share/zoneinfo/Asia/Karachi /etc/localtime, /usr/bin/ln -sf /usr/share/zoneinfo/Asia/Dubai /etc/localtime, /usr/bin/ln -sf /usr/share/zoneinfo/Asia/Singapore /etc/localtime, /usr/bin/ln -sf /usr/share/zoneinfo/Asia/Tokyo /etc/localtime, /usr/bin/ln -sf /usr/share/zoneinfo/Europe/London /etc/localtime, /usr/bin/ln -sf /usr/share/zoneinfo/Europe/Berlin /etc/localtime, /usr/bin/ln -sf /usr/share/zoneinfo/Europe/Paris /etc/localtime, /usr/bin/ln -sf /usr/share/zoneinfo/America/New_York /etc/localtime, /usr/bin/ln -sf /usr/share/zoneinfo/America/Chicago /etc/localtime, /usr/bin/ln -sf /usr/share/zoneinfo/America/Los_Angeles /etc/localtime, /usr/bin/ln -sf /usr/share/zoneinfo/Australia/Sydney /etc/localtime
$USERNAME ALL=(root) NOPASSWD: /usr/sbin/ufw --force enable, /usr/sbin/ufw disable
$USERNAME ALL=(root) NOPASSWD: /usr/bin/apt-get update, /usr/bin/apt-get -y upgrade
$USERNAME ALL=(root) NOPASSWD: /usr/bin/infinity-power poweroff, /usr/bin/infinity-power reboot
EOF
chmod 0440 "$SUDOERS_FILE" || die "chmod sudoers failed"
chown root:root "$SUDOERS_FILE" || die "chown sudoers failed"
if command -v visudo >/dev/null 2>&1; then
    visudo -cf "$SUDOERS_FILE" || { rm -f "$SUDOERS_FILE"; die "visudo validation failed for $SUDOERS_FILE"; }
fi
# Ensure includedir
if [ -f /etc/sudoers ]; then
    grep -qE '^@includedir /etc/sudoers.d|^#includedir /etc/sudoers.d' /etc/sudoers || echo '@includedir /etc/sudoers.d' >> /etc/sudoers
fi

# --- Desktop-user file ---
mkdir -p /etc/infinity
printf '%s\n' "$USERNAME" > /etc/infinity/desktop-user
chmod 0644 /etc/infinity/desktop-user

# --- Seed home from skel ---
if [ -d /etc/skel ]; then
    cp -a -n /etc/skel/. "$USER_HOME"/ 2>/dev/null || warn "cp -a -n /etc/skel failed"
fi
for d in Desktop Documents Downloads Pictures Music Videos Templates; do
    mkdir -p "$USER_HOME/$d" || warn "mkdir $USER_HOME/$d failed"
done
# cp -a preserves root ownership/modes from skel; .cache must exist and be
# user-writable or first-boot font/Mesa/egui caches fail and the panel
# may never paint. Fail the install loudly here, not at first boot.
mkdir -p "$USER_HOME/.cache" "$USER_HOME/.config" "$USER_HOME/.local/share" \
    || die "mkdir XDG dirs in $USER_HOME failed"
chown -R "$USERNAME:$USER_GID" "$USER_HOME" || die "chown -R home failed"
chmod 0750 "$USER_HOME" || die "chmod home failed"
chmod 0700 "$USER_HOME/.cache" || die "chmod .cache failed"
chmod -R u+rwX "$USER_HOME/.cache" "$USER_HOME/.config" "$USER_HOME/.local" \
    || die "chmod XDG dirs failed"
if command -v setpriv >/dev/null 2>&1; then
    setpriv --reuid="$USER_UID" --regid="$USER_GID" --clear-groups \
        sh -c 'touch "$1/.cache/.infinity-write-test" "$1/.config/.infinity-write-test"' \
        sh "$USER_HOME" || die "home XDG dirs not writable by $USERNAME"
    rm -f "$USER_HOME/.cache/.infinity-write-test" \
          "$USER_HOME/.config/.infinity-write-test"
fi

# --- Locale / Keyboard / Timezone sync ---
strip_quotes() { sed "s/^[\"']//; s/[\"']$//"; }

LANG_VAL=$(grep '^LANG=' /etc/default/locale 2>/dev/null | head -n1 | cut -d= -f2- | strip_quotes)
[ -n "$LANG_VAL" ] || LANG_VAL="en_US.UTF-8"
case "$LANG_VAL" in
    *[!A-Za-z0-9_./+-]*) LANG_VAL="en_US.UTF-8" ;;
esac

XKBLAYOUT_VAL=$(grep '^XKBLAYOUT=' /etc/default/keyboard 2>/dev/null | head -n1 | cut -d= -f2- | strip_quotes)
[ -n "$XKBLAYOUT_VAL" ] || XKBLAYOUT_VAL="us"
case "$XKBLAYOUT_VAL" in
    *[!A-Za-z0-9_./+-]*) XKBLAYOUT_VAL="us" ;;
esac

TZ_VAL=$(head -n1 /etc/timezone 2>/dev/null | tr -d ' \t\r\n')
[ -n "$TZ_VAL" ] || TZ_VAL="Etc/UTC"
case "$TZ_VAL" in
    *[!A-Za-z0-9_./+-]*) TZ_VAL="Etc/UTC" ;;
esac

# settings.conf
SETTINGS_DIR="$USER_HOME/.config/infinity-desktop"
mkdir -p "$SETTINGS_DIR"
SETTINGS_FILE="$SETTINGS_DIR/settings.conf"
SETTINGS_TMP=$(mktemp) || die "mktemp settings failed"
chmod 0644 "$SETTINGS_TMP" || die "chmod settings tmp failed"
if [ -f "$SETTINGS_FILE" ]; then
    grep -v -E '^(language|keyboard_layout|timezone)=' "$SETTINGS_FILE" > "$SETTINGS_TMP" || true
else
    : > "$SETTINGS_TMP"
fi
{
    printf 'language=%s\n' "$LANG_VAL"
    printf 'keyboard_layout=%s\n' "$XKBLAYOUT_VAL"
    printf 'timezone=%s\n' "$TZ_VAL"
} >> "$SETTINGS_TMP"
mv "$SETTINGS_TMP" "$SETTINGS_FILE" || die "mv settings.conf failed"

# labwc environment
LABWC_DIR="$USER_HOME/.config/labwc"
mkdir -p "$LABWC_DIR"
LABWC_ENV="$LABWC_DIR/environment"
LABWC_TMP=$(mktemp) || die "mktemp labwc failed"
chmod 0644 "$LABWC_TMP" || die "chmod labwc tmp failed"
if [ -f "$LABWC_ENV" ]; then
    grep -v -E '^(XKB_DEFAULT_LAYOUT|XCURSOR_SIZE|XCURSOR_THEME)=' "$LABWC_ENV" > "$LABWC_TMP" || true
else
    : > "$LABWC_TMP"
fi
{
    printf 'XKB_DEFAULT_LAYOUT=%s\n' "$XKBLAYOUT_VAL"
    printf 'XCURSOR_SIZE=24\n'
    printf 'XCURSOR_THEME=Adwaita\n'
} >> "$LABWC_TMP"
mv "$LABWC_TMP" "$LABWC_ENV" || die "mv labwc environment failed"

chown -R "$USERNAME:$USER_GID" "$USER_HOME/.config" || die "chown .config failed"

# --- Remove live user ---
if [ "$USERNAME" != "live" ] && getent passwd live >/dev/null 2>&1; then
    log "Removing live user..."
    userdel --remove live 2>/dev/null || true
    # Clean passwd/shadow/group/gshadow
    for f in /etc/passwd /etc/shadow /etc/group /etc/gshadow; do
        [ -f "$f" ] || continue
        TMP=$(mktemp) || die "mktemp $f failed"
        chmod 0644 "$TMP" || die "chmod $f tmp failed"
        grep -v '^live:' "$f" > "$TMP" || true
        # Remove live from group member lists
        sed -i -e 's/,live,/,/g' -e 's/,live$//' -e 's/:live,/:/' -e 's/:live$//' "$TMP"
        mv "$TMP" "$f" || die "mv $f failed"
    done
    rm -rf /home/live
    rm -f /etc/sudoers.d/live
    if getent passwd live >/dev/null 2>&1 || grep -q '^live:' /etc/passwd; then
        die "live user still present after cleanup"
    fi
    log "live user removed"
fi

# --- Polkit ---
rm -f /etc/polkit-1/rules.d/49-infinity-live.rules
mkdir -p /etc/polkit-1/rules.d
POLKIT_FILE="/etc/polkit-1/rules.d/50-infinity-udisks-mount.rules"
if [ ! -f "$POLKIT_FILE" ]; then
    cat > "$POLKIT_FILE" <<'POLKITEOF'
polkit.addRule(function(action, subject) {
    // Mount-class only (exact ids): mount/unmount/eject/unlock/loop-setup.
    // Format/erase/partition/modify/resize stay admin-authenticated.
    if ((subject.user == "live" || subject.isInGroup("plugdev") ||
         subject.isInGroup("sudo")) &&
        (action.id == "org.freedesktop.udisks2.filesystem-mount" ||
         action.id == "org.freedesktop.udisks2.filesystem-mount-system" ||
         action.id == "org.freedesktop.udisks2.filesystem-unmount-others" ||
         action.id == "org.freedesktop.udisks2.encrypted-unlock" ||
         action.id == "org.freedesktop.udisks2.encrypted-unlock-system" ||
         action.id == "org.freedesktop.udisks2.eject-media" ||
         action.id == "org.freedesktop.udisks2.power-off-drive" ||
         action.id == "org.freedesktop.udisks2.loop-setup")) {
        return polkit.Result.YES;
    }
});
POLKITEOF
    chmod 0644 "$POLKIT_FILE" || warn "chmod polkit rule failed"
fi

# --- NetworkManager auth-polkit=false ---
for f in /etc/NetworkManager/NetworkManager.conf /etc/NetworkManager/conf.d/*.conf; do
    [ -f "$f" ] || continue
    TMP=$(mktemp) || die "mktemp NM failed"
    chmod 0644 "$TMP" || die "chmod NM tmp failed"
    grep -v '^auth-polkit=false$' "$f" > "$TMP" || true
    mv "$TMP" "$f" || die "mv NM config failed"
done

# --- Remove installer entries from target (keep calamares packages) ---
rm -f /usr/share/applications/infinity-installer.desktop
rm -f /usr/share/applications/calamares.desktop
rm -f /usr/share/applications/*calamares*.desktop 2>/dev/null || true
rm -rf /etc/calamares
if [ -d "$USER_HOME/Desktop" ]; then
    rm -f "$USER_HOME/Desktop"/*install*.desktop "$USER_HOME/Desktop"/*calamares*.desktop 2>/dev/null || true
fi

# --- Machine-id ---
if [ ! -s /etc/machine-id ] || [ -z "$(cat /etc/machine-id | tr -d ' \t\n\r')" ]; then
    : > /etc/machine-id
    if command -v systemd-machine-id-setup >/dev/null 2>&1; then
        systemd-machine-id-setup || warn "systemd-machine-id-setup failed"
    else
        uuid=$(cat /proc/sys/kernel/random/uuid 2>/dev/null | tr -d '-')
        [ -n "$uuid" ] && printf '%s\n' "$uuid" > /etc/machine-id
    fi
fi
if [ -s /etc/machine-id ]; then
    mkdir -p /var/lib/dbus
    cp /etc/machine-id /var/lib/dbus/machine-id 2>/dev/null || warn "copy machine-id to dbus failed"
    chmod 0444 /etc/machine-id /var/lib/dbus/machine-id 2>/dev/null || warn "chmod machine-id failed"
fi

# --- Setuid reassert ---
# sudo (critical)
if [ -f /usr/bin/sudo ]; then
    chown root:root /usr/bin/sudo && chmod 4755 /usr/bin/sudo || die "sudo setuid failed"
    [ -u /usr/bin/sudo ] || die "sudo missing setuid bit after chmod"
else
    die "/usr/bin/sudo missing"
fi

# infinity-power (warn if missing)
if [ -f /usr/bin/infinity-power ]; then
    getent group sudo >/dev/null && chown root:sudo /usr/bin/infinity-power && chmod 4750 /usr/bin/infinity-power || warn "infinity-power setuid failed"
else
    warn "/usr/bin/infinity-power not found"
fi

# chrome-sandbox (warn if missing)
if [ -f /opt/brave.com/brave/chrome-sandbox ]; then
    chown root:root /opt/brave.com/brave/chrome-sandbox && chmod 4755 /opt/brave.com/brave/chrome-sandbox || warn "chrome-sandbox setuid failed"
else
    warn "/opt/brave.com/brave/chrome-sandbox not found"
fi

# polkit-agent-helper-1
for p in /usr/lib/polkit-1/polkit-agent-helper-1 /usr/lib/policykit-1/polkit-agent-helper-1 /usr/libexec/polkit-agent-helper-1; do
    if [ -f "$p" ]; then
        chown root:root "$p" && chmod 4755 "$p" || warn "polkit-agent-helper-1 setuid failed for $p"
    fi
done

# --- /sbin/init check ---
[ -x /sbin/init ] || die "/sbin/init missing or not executable"
case "$(readlink -f /sbin/init 2>/dev/null)" in
    *systemd*) warn "/sbin/init points to systemd; Infinity uses infinity-init as PID 1" ;;
esac
grep -aq infinity /sbin/init 2>/dev/null || warn "/sbin/init does not contain 'infinity' string (soft check)"

# --- Splash initramfs hooks ---
for rel in hooks/infinity-splash scripts/init-top/infinity-splash scripts/init-bottom/infinity-splash; do
    src="/usr/share/infinity/initramfs-tools/$rel"
    dst="/etc/initramfs-tools/$rel"
    if [ -f "$src" ]; then
        mkdir -p "$(dirname "$dst")"
        cp "$src" "$dst" && chmod 0755 "$dst" || warn "install $rel failed"
    else
        warn "splash hook source missing: $src"
    fi
done
[ -x /usr/bin/infinity-splash ] || warn "/usr/bin/infinity-splash not executable"

# --- GRUB cmdline ---
GRUB_FILE="/etc/default/grub"
DESIRED_PARAMS="quiet splash loglevel=3 udev.log_priority=3 rd.udev.log_priority=3 vt.global_cursor_default=0 consoleblank=0"
GRUB_UNSAFE=0

if [ -f "$GRUB_FILE" ]; then
    GRUB_TMP=$(mktemp) || die "mktemp grub failed"
    chmod 0644 "$GRUB_TMP" || die "chmod grub tmp failed"
    LINE_FOUND=0
    while IFS= read -r line; do
        case "$line" in
            GRUB_CMDLINE_LINUX_DEFAULT=*)
                LINE_FOUND=1
                value="${line#GRUB_CMDLINE_LINUX_DEFAULT=}"
                # Strip surrounding quotes (single or double)
                value="${value%\"}"; value="${value#\"}"
                value="${value%\'}"; value="${value#\'}"
                # Validate charset
                case "$value" in
                    *[!A-Za-z0-9\ =._:/-]*)
                        GRUB_UNSAFE=1
                        ;;
                esac
                if [ "$GRUB_UNSAFE" -eq 0 ]; then
                    # Replace loglevel=4 with loglevel=3
                    value=$(printf '%s' "$value" | sed 's/loglevel=4/loglevel=3/g')
                    # Ensure each desired param present (token check)
                    for param in $DESIRED_PARAMS; do
                        case " $value " in
                            *" $param "*) ;;
                            *) value="$value $param" ;;
                        esac
                    done
                    printf 'GRUB_CMDLINE_LINUX_DEFAULT="%s"\n' "$value" >> "$GRUB_TMP"
                else
                    # Leave file untouched
                    rm -f "$GRUB_TMP"
                    break
                fi
                ;;
            *)
                printf '%s\n' "$line" >> "$GRUB_TMP"
                ;;
        esac
    done < "$GRUB_FILE"
    if [ "$GRUB_UNSAFE" -eq 0 ]; then
        if [ "$LINE_FOUND" -eq 0 ]; then
            printf 'GRUB_CMDLINE_LINUX_DEFAULT="%s"\n' "$DESIRED_PARAMS" >> "$GRUB_TMP"
        fi
        mv "$GRUB_TMP" "$GRUB_FILE" || die "mv grub config failed"
    else
        warn "GRUB_CMDLINE_LINUX_DEFAULT contains unsafe characters; leaving untouched"
    fi
else
    # Create file with the line
    printf 'GRUB_CMDLINE_LINUX_DEFAULT="%s"\n' "$DESIRED_PARAMS" > "$GRUB_FILE" || die "create grub config failed"
fi

# NOTE: runs before Calamares grubcfg/bootloader; do not verify grub.cfg here.
# Align GRUB configuration, theme, and entry scripts inside chroot target
log "Aligning GRUB configuration and theme in chroot..."

# Ensure theme files exist in /boot/grub/themes/infinity
if [ ! -d "/boot/grub/themes/infinity" ]; then
    mkdir -p "/boot/grub/themes/infinity"
fi

if [ ! -f "/boot/grub/themes/infinity/theme.txt" ]; then
    if [ -d "/usr/share/infinity/grub-theme" ]; then
        log "Restoring GRUB theme files from /usr/share/infinity/grub-theme..."
        cp -a "/usr/share/infinity/grub-theme/." "/boot/grub/themes/infinity/"
    else
        warn "GRUB theme backup not found; proceeding without custom theme."
    fi
fi

# Ensure 09_infinity is executable and stock 10_linux is disabled (0644)
if [ -f "/etc/grub.d/09_infinity" ]; then
    chmod 0755 "/etc/grub.d/09_infinity"
fi
for stock_script in 10_linux 20_linux_xen 30_os-prober; do
    if [ -f "/etc/grub.d/$stock_script" ]; then
        chmod 0644 "/etc/grub.d/$stock_script"
    fi
done

# Helper to merge GRUB settings in chroot
set_chroot_grub_key() {
    local key="$1"
    local val="$2"
    local file="/etc/default/grub"
    [ -f "$file" ] || touch "$file"
    if grep -q "^[[:space:]]*${key}=" "$file"; then
        sed -i "s|^[[:space:]]*${key}=.*|${key}=\"${val}\"|" "$file"
    else
        echo "${key}=\"${val}\"" >> "$file"
    fi
}

set_chroot_grub_key "GRUB_TIMEOUT" "5"
set_chroot_grub_key "GRUB_TIMEOUT_STYLE" "menu"
set_chroot_grub_key "GRUB_DISTRIBUTOR" "Infinity Linux"
set_chroot_grub_key "GRUB_GFXMODE" "auto"
set_chroot_grub_key "GRUB_THEME" "/boot/grub/themes/infinity/theme.txt"
set_chroot_grub_key "GRUB_DISABLE_OS_PROBER" "true"

# --- Initramfs BEFORE grub config ---
command -v update-initramfs >/dev/null 2>&1 || die "update-initramfs not found"
update-initramfs -u -k all || die "update-initramfs failed"

# --- GRUB config (only if /boot/grub exists) ---
if [ -d /boot/grub ] && command -v grub-mkconfig >/dev/null 2>&1; then
    grub-mkconfig -o /boot/grub/grub.cfg || die "grub-mkconfig failed"
else
    log "/boot/grub not present; bootloader module owns grub.cfg generation"
fi

sync
log "Setup complete for user=$USERNAME hostname=$HOSTNAME"
exit 0
