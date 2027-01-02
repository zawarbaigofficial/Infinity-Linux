#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Infinity OS Contributors
# Infinity OS live boot: stage 1 (initramfs).
#
# Searches partitions only (never whole disks such as /dev/sda or /dev/nvme0n1):
#   * Direct flash / CD-ROM:  <partition>/LiveOS/squashfs.img
#   * Ventoy / ISO file:      <partition>/.../infinity-os*.iso (or the ISO named
#                             by iso-scan/filename= / findiso= on the kernel
#                             command line), loop-mounted, then
#                             LiveOS/squashfs.img inside the ISO.
# Then it mounts the squashfs read-only, builds a writable overlay in RAM and
# switches to the real root. /sbin/init is infinity-init, which starts
# /usr/bin/infinity-session (Infinity DE) directly, so no systemd target or
# TTY login is needed.

PATH=/bin:/sbin:/usr/bin:/usr/sbin
export PATH

# /dev/console points at the last "console=" on the kernel command line. On a
# laptop that can be ttyS0, which has no screen. Write to every console that
# exists so messages always reach the built-in screen and the serial port.
# Splash state variables and helpers (Plymouth-like boot splash; Esc toggles log view)
SPLASH_ACTIVE=0
SPLASH_LOG=/run/infinity-boot.log
SPLASH_PIDFILE=/run/infinity-splash.pid
SPLASH_PID=""

start_splash() {
  if [ -x /bin/infinity-splash ] && /bin/infinity-splash enabled && [ -c /dev/tty0 ]; then
    mkdir -p /run
    rm -f "$SPLASH_PIDFILE" "${SPLASH_PIDFILE}.ready"
    : >> "$SPLASH_LOG" 2>/dev/null || true
    
    if command -v setsid >/dev/null 2>&1; then
      setsid /bin/infinity-splash run --tty /dev/tty0 --log "$SPLASH_LOG" --pidfile "$SPLASH_PIDFILE" </dev/null >> "$SPLASH_LOG" 2>&1 &
    else
      /bin/infinity-splash run --tty /dev/tty0 --log "$SPLASH_LOG" --pidfile "$SPLASH_PIDFILE" </dev/null >> "$SPLASH_LOG" 2>&1 &
    fi
    SPLASH_PID=$!

    local i=0
    while [ $i -lt 150 ]; do
      if [ -f "${SPLASH_PIDFILE}.ready" ]; then
        read -r _splash_pid < "$SPLASH_PIDFILE" 2>/dev/null || _splash_pid=""
        if [ -n "$_splash_pid" ] && kill -0 "$_splash_pid" 2>/dev/null; then
          SPLASH_ACTIVE=1
          quiet_console
          echo "infinity-boot: splash started successfully" >> "$SPLASH_LOG" 2>/dev/null || true
          echo "infinity-boot: splash started successfully" > /dev/ttyS0 2>/dev/null || true
          return 0
        fi
      fi
      if ! kill -0 "$SPLASH_PID" 2>/dev/null; then
        break
      fi
      sleep 0.1
      i=$((i + 1))
    done

    # If splash process still alive after timeout, adopt it (keep SPLASH_ACTIVE=1)
    if kill -0 "$SPLASH_PID" 2>/dev/null; then
        SPLASH_ACTIVE=1
        quiet_console
        echo "infinity-boot: splash still running after timeout, adopting existing splash" >> "$SPLASH_LOG" 2>/dev/null || true
        echo "infinity-boot: splash still running after timeout, adopting existing splash" > /dev/ttyS0 2>/dev/null || true
        return 0
    fi
    SPLASH_ACTIVE=0
    restore_console
    /bin/infinity-splash stop --pidfile "$SPLASH_PIDFILE" >/dev/null 2>&1 || true
    rm -f "$SPLASH_PIDFILE" "${SPLASH_PIDFILE}.ready"
    echo "infinity-boot: splash failed to start, falling back to text console" >> "$SPLASH_LOG" 2>/dev/null || true
    echo "infinity-boot: splash failed to start, falling back to text console" > /dev/ttyS0 2>/dev/null || true
    if [ -c /dev/tty0 ]; then
      echo "infinity-boot: splash failed to start, falling back to text console" > /dev/tty0 2>/dev/null || true
    fi
  fi
}

stop_splash() {
  if [ "${SPLASH_ACTIVE:-0}" = 1 ] || [ -f "$SPLASH_PIDFILE" ] || [ -f "${SPLASH_PIDFILE}.ready" ]; then
    /bin/infinity-splash stop --pidfile "$SPLASH_PIDFILE" >/dev/null 2>&1 || true
    rm -f "$SPLASH_PIDFILE" "${SPLASH_PIDFILE}.ready"
    SPLASH_ACTIVE=0
  fi
}

say() {
  local wrote=0
  if [ "${SPLASH_ACTIVE:-0}" = 1 ]; then
    if [ ! -f "${SPLASH_PIDFILE}.ready" ] || ( [ -n "$SPLASH_PID" ] && ! kill -0 "$SPLASH_PID" 2>/dev/null ); then
      SPLASH_ACTIVE=0
    fi
  fi

  echo "$*" >> "$SPLASH_LOG" 2>/dev/null || true

  if [ -c /dev/ttyS0 ]; then
    echo "$*" > /dev/ttyS0 2>/dev/null && wrote=1
  fi
  if [ "${SPLASH_ACTIVE:-0}" = 0 ] && { [ "${SPLASH_FORCE_TEXT:-0}" = 1 ] || ! /bin/infinity-splash enabled 2>/dev/null; } && [ -c /dev/tty0 ]; then
    echo "$*" > /dev/tty0 2>/dev/null && wrote=1
  fi
  if [ "$wrote" = 0 ] && [ "${SPLASH_ACTIVE:-0}" = 0 ] && { [ "${SPLASH_FORCE_TEXT:-0}" = 1 ] || ! /bin/infinity-splash enabled 2>/dev/null; }; then
    echo "$*" > /dev/console 2>/dev/null || true
  fi
}

msg() { say "infinity-boot: $*"; }

saved_printk=""
quiet_console() {
  if [ -r /proc/sys/kernel/printk ] && [ -w /proc/sys/kernel/printk ]; then
    [ -z "$saved_printk" ] && saved_printk="$(cat /proc/sys/kernel/printk 2>/dev/null || true)"
    # Only emergencies on the console while probing filesystem types, so
    # wrong-type mount attempts do not flood the laptop screen.
    echo "1 4 1 7" > /proc/sys/kernel/printk 2>/dev/null || true
  fi
}

restore_console() {
  if [ -n "$saved_printk" ] && [ -w /proc/sys/kernel/printk ]; then
    echo "$saved_printk" > /proc/sys/kernel/printk 2>/dev/null || true
  fi
  saved_printk=""
}

# Never let PID 1 return or exit: the kernel panics with
# "Attempted to kill init!" when PID 1 exits, even with code 0.
rescue_shell() {
  stop_splash
  SPLASH_FORCE_TEXT=1
  SPLASH_ACTIVE=0
  restore_console
  msg "dropping to an interactive rescue shell (/bin/sh)"
  # The serial console gets a root shell only with infinity.debug=1 on the
  # kernel command line; the local screen keeps the rescue shell so a failed
  # live boot is still recoverable at the machine.
  debug_shell=0
  case " $(cat /proc/cmdline 2>/dev/null) " in
    *" infinity.debug=1 "*) debug_shell=1 ;;
  esac
  while :; do
    if [ -c /dev/tty0 ]; then
      sh -i </dev/tty0 >/dev/tty0 2>&1 || true
    fi
    if [ "$debug_shell" = 1 ] && [ -c /dev/ttyS0 ]; then
      sh -i </dev/ttyS0 >/dev/ttyS0 2>&1 || true
    fi
    sleep 1
  done
}

die() {
  stop_splash
  SPLASH_FORCE_TEXT=1
  SPLASH_ACTIVE=0
  restore_console
  msg "ERROR: $*"
  if [ -s /tmp/scan.log ]; then
    msg "scanned partitions and ISO files:"
    while IFS= read -r line; do
      msg "  $line"
    done < /tmp/scan.log
  fi
  msg "block devices: $(ls /dev/sd* /dev/sr* /dev/nvme* /dev/vd* /dev/mmcblk* 2>/dev/null | tr '\n' ' ')"
  msg "cmdline: $(cat /proc/cmdline 2>/dev/null)"
  rescue_shell
}

mount -t proc proc /proc
mount -t sysfs sysfs /sys
mount -t devtmpfs devtmpfs /dev 2>/dev/null || true
mkdir -p /dev/pts /dev/shm /run /tmp
chmod 1777 /tmp 2>/dev/null || true
mount -t devpts devpts /dev/pts 2>/dev/null || true
mount -t tmpfs -o size=256m tmpfs /dev/shm 2>/dev/null || true
mount -t tmpfs -o size=128m tmpfs /run 2>/dev/null || true

# Keep the init stream and the rescue shell on the real laptop screen.
if [ -c /dev/tty0 ]; then
  exec </dev/tty0 >/dev/tty0 2>&1
fi

if /bin/infinity-splash enabled 2>/dev/null; then
  quiet_console
fi

# Start the splash before the long module loop so the icon is up for most
# of boot; fbcon/efifb/sysfb are loaded in the loop right after.
start_splash || true

for module in zram lz4 squashfs overlay loop zstd isofs udf sr_mod cdrom nls_base nls_cp437 nls_iso8859-1 nls_utf8 usb-storage uas sd_mod xhci-hcd xhci-pci ahci nvme virtio_blk virtio_pci ext4 vfat fat exfat serio i8042 atkbd psmouse usbhid hid_generic drm simpledrm i915 bochs virtio-gpu efifb fbcon sysfb drm_kms_helper; do
  modprobe "$module" 2>/dev/null || true
done

# Ask the SCSI layer to look again for disks (slow USB bridges, optical drives).
rescan_disks() {
  local host
  for host in /sys/class/scsi_host/host*/scan; do
    [ -w "$host" ] && echo '- - -' > "$host" 2>/dev/null || true
  done
}

# ISO path from the kernel command line, e.g. iso-scan/filename=/infinity.iso
# or findiso=/infinity.iso. Ventoy usually passes neither; the scan below
# finds the ISO file on the Ventoy data partition by name.
CMDLINE_ISO=""
parse_cmdline() {
  local arg
  for arg in $(cat /proc/cmdline 2>/dev/null); do
    case "$arg" in
      iso-scan/filename=*|findiso=*)
        CMDLINE_ISO="${arg#*=}"
        ;;
    esac
  done
  while [ "${CMDLINE_ISO#/}" != "$CMDLINE_ISO" ]; do
    CMDLINE_ISO="${CMDLINE_ISO#/}"
  done
}

# Mount a partition read-only. Wrong filesystem types fail silently.
mount_partition_ro() {
  local dev="$1"
  mount -t iso9660 -o ro "$dev" /mnt/dev 2>/dev/null && return 0
  mount -t udf -o ro "$dev" /mnt/dev 2>/dev/null && return 0
  mount -o ro "$dev" /mnt/dev 2>/dev/null && return 0
  umount /mnt/dev 2>/dev/null || true
  return 1
}

# Loop-mount an ISO file read-only on /mnt/iso. The partition that holds the
# ISO stays mounted read-only, so the ISO file stays available for the whole
# live session (also after switch_root).
ISO_LOOPDEV=""
mount_iso_ro() {
  local iso_file="$1" ld
  ISO_LOOPDEV=""
  if mount -t iso9660 -o ro,loop "$iso_file" /mnt/iso 2>/dev/null; then
    return 0
  fi
  umount /mnt/iso 2>/dev/null || true
  ld="$(losetup -f 2>/dev/null || true)"
  [ -n "$ld" ] || return 1
  losetup -r "$ld" "$iso_file" 2>/dev/null || return 1
  if mount -t iso9660 -o ro "$ld" /mnt/iso 2>/dev/null ||
     mount -t udf -o ro "$ld" /mnt/iso 2>/dev/null; then
    ISO_LOOPDEV="$ld"
    return 0
  fi
  losetup -d "$ld" 2>/dev/null || true
  return 1
}

release_iso() {
  umount /mnt/iso 2>/dev/null || true
  if [ -n "$ISO_LOOPDEV" ]; then
    losetup -d "$ISO_LOOPDEV" 2>/dev/null || true
    ISO_LOOPDEV=""
  fi
}

# Mount one ISO file and look for LiveOS/squashfs.img inside it. On success the
# ISO stays mounted on /mnt/iso and IMAGE_FILE points at the squashfs image.
try_iso() {
  local iso_file="$1"
  mount_iso_ro "$iso_file" || return 1
  if [ -f /mnt/iso/LiveOS/squashfs.img ]; then
    IMAGE_FILE="/mnt/iso/LiveOS/squashfs.img"
    return 0
  fi
  release_iso
  return 1
}

# Scan partitions only. Whole disks (/dev/sda, /dev/nvme0n1, /dev/vda,
# /dev/mmcblk0) are never mounted: they have no filesystem and their mount
# errors only spam the screen.
scan_partitions() {
  : > /tmp/scan.log
  echo "partitions only; whole disks skipped" >> /tmp/scan.log
  [ -n "$CMDLINE_ISO" ] && echo "kernel cmdline ISO: /${CMDLINE_ISO}" >> /tmp/scan.log

  local dev contents iso iso_list
  for dev in /dev/sr* /dev/sd*[0-9] /dev/hd*[0-9] /dev/vd*[0-9] \
             /dev/xvd*[0-9] /dev/nvme*p*[0-9]* /dev/mmcblk*p*[0-9]*; do
    [ -b "$dev" ] || continue

    if ! mount_partition_ro "$dev"; then
      echo "$dev: cannot mount read-only" >> /tmp/scan.log
      continue
    fi

    # Standard direct-written USB / DVD / disk boot: squashfs at partition root.
    if [ -f /mnt/dev/LiveOS/squashfs.img ]; then
      echo "$dev: LiveOS/squashfs.img found directly" >> /tmp/scan.log
      BOOT_DEV="$dev"
      IMAGE_FILE="/mnt/dev/LiveOS/squashfs.img"
      IMAGE_SOURCE="direct"
      return 0
    fi

    contents="$(ls /mnt/dev 2>/dev/null | tr '\n' ' ')"
    echo "$dev: no LiveOS/squashfs.img at root; contents: ${contents}" >> /tmp/scan.log

    # ISO named on the kernel command line (iso-scan/filename= / findiso=).
    if [ -n "$CMDLINE_ISO" ] && [ -f "/mnt/dev/${CMDLINE_ISO}" ]; then
      if try_iso "/mnt/dev/${CMDLINE_ISO}"; then
        BOOT_DEV="$dev"
        IMAGE_SOURCE="ISO /${CMDLINE_ISO} from kernel cmdline"
        return 0
      fi
      echo "$dev: kernel cmdline ISO /${CMDLINE_ISO} has no usable LiveOS/squashfs.img" >> /tmp/scan.log
    fi

    # Ventoy data partition: ISO files sit on the partition (often at root).
    iso_list=""
    find /mnt/dev -type f -iname 'infinity-os*.iso' 2>/dev/null > /tmp/iso.list
    while IFS= read -r iso; do
      [ -f "$iso" ] || continue
      iso_list="${iso_list}${iso#/mnt/dev/} "
      if try_iso "$iso"; then
        BOOT_DEV="$dev"
        IMAGE_SOURCE="ISO ${iso#/mnt/dev/} (loop-mounted)"
        return 0
      fi
      echo "$dev: ISO ${iso#/mnt/dev/} has no usable LiveOS/squashfs.img" >> /tmp/scan.log
    done < /tmp/iso.list
    if [ -n "$iso_list" ]; then
      echo "$dev: ISOs on partition: ${iso_list}" >> /tmp/scan.log
    else
      echo "$dev: no infinity-os*.iso files" >> /tmp/scan.log
    fi

    umount /mnt/dev 2>/dev/null || true
  done
  return 1
}

# ==============================================================================
# INFINITY LINUX LIVE USB PERSISTENCE SETUP GUIDE
# ==============================================================================
#
# Infinity Linux live boot supports persistent storage on ext4 filesystems.
# FAT, exFAT, and NTFS are NOT supported for overlay persistence because overlayfs
# requires POSIX attributes (extended attributes, hard links, d_type support).
#
# ------------------------------------------------------------------------------
# 1. OPTION A: Single USB Drive Setup (ISO + Persistence Partition)
# ------------------------------------------------------------------------------
# Write the Infinity Linux ISO image to a USB flash drive (e.g., /dev/sdX):
#   sudo dd if=infinity-linux.iso of=/dev/sdX bs=4M status=progress conv=fsync
#
# Create a second partition on the remaining unallocated space of /dev/sdX:
#   sudo fdisk /dev/sdX
#     (Create partition 2 or 3 using remaining space, set type to Linux)
#
# Format the persistence partition as ext4 with label 'INFINITY_PERSIST':
#   sudo mkfs.ext4 -L INFINITY_PERSIST /dev/sdX2
#
# ------------------------------------------------------------------------------
# 2. OPTION B: Dual Drive Setup (ISO on USB 1, Persistence on USB 2/Disk)
# ------------------------------------------------------------------------------
# Insert a secondary USB drive or use a secondary disk partition (e.g., /dev/sdY1):
#   sudo mkfs.ext4 -L INFINITY_PERSIST /dev/sdY1
#
# ------------------------------------------------------------------------------
# 3. CUSTOM PERSISTENCE LABEL SUPPORT
# ------------------------------------------------------------------------------
# If you prefer a custom label (e.g., MY_DATA):
#   sudo mkfs.ext4 -L MY_DATA /dev/sdX2
#
# Append parameter to kernel cmdline in GRUB / bootloader:
#   infinity.persistence.label=MY_DATA
#
# ------------------------------------------------------------------------------
# 4. GRUB BOOT MENU CONFIGURATION (grub.cfg)
# ------------------------------------------------------------------------------
# menuentry "Infinity Linux Live (with Persistence)" {
#     linux /boot/vmlinuz iso-scan/filename=/infinity.iso infinity.persistence=1 quiet
#     initrd /boot/initramfs.img
# }
# ==============================================================================

# Function to parse persistence parameters from /proc/cmdline
# Supported flags:
#   infinity.persistence=1 or infinity.persistence (enables persistence with default label INFINITY_PERSIST)
#   infinity.persistence.label=NAME (enables persistence with custom filesystem label NAME)
parse_persistence_cmdline() {
    PERSIST=0
    PERSIST_LABEL="INFINITY_PERSIST"

    set -- $(cat /proc/cmdline 2>/dev/null)
    for arg in "$@"; do
        case "$arg" in
            infinity.persistence=1|infinity.persistence)
                PERSIST=1
                ;;
            infinity.persistence.label=*)
                PERSIST=1
                PERSIST_LABEL="${arg#infinity.persistence.label=}"
                ;;
        esac
    done
}

# Function to locate and mount an ext4 persistence partition, replacing RAM tmpfs with persistent storage
# Returns 0 on success, 1 on any failure (triggering RAM tmpfs fallback)
setup_persistence() {
    local dev persist_dev="" attempt=1
    local upper_dir work_dir info

    if [ "$PERSIST" != "1" ]; then
        return 1
    fi

    [ -n "$PERSIST_LABEL" ] || PERSIST_LABEL="INFINITY_PERSIST"

    msg "Searching for persistence partition (LABEL: $PERSIST_LABEL, TYPE: ext4)..."

    # Retry loop for USB devices that enumerate late
    while [ $attempt -le 10 ]; do
        for dev in /dev/sr* /dev/sd*[0-9] /dev/hd*[0-9] /dev/vd*[0-9] /dev/xvd*[0-9] \
                   /dev/nvme*p*[0-9]* /dev/mmcblk*p*[0-9]*; do
            [ -b "$dev" ] || continue

            # Skip the current boot source partition to avoid conflicting mounts
            if [ -n "$BOOT_DEV" ] && [ "$dev" = "$BOOT_DEV" ]; then
                continue
            fi

            # Read device metadata using blkid
            info=$(blkid "$dev" 2>/dev/null)
            case "$info" in
                *LABEL=\"$PERSIST_LABEL\"*TYPE=\"ext4\"*|*TYPE=\"ext4\"*LABEL=\"$PERSIST_LABEL\"*)
                    persist_dev="$dev"
                    break 2
                    ;;
            esac
        done

        # Rescan storage devices every 3rd attempt if helper is available
        if [ $((attempt % 3)) -eq 0 ] && type rescan_disks >/dev/null 2>&1; then
            rescan_disks
        fi

        sleep 1
        attempt=$((attempt + 1))
    done

    if [ -z "$persist_dev" ]; then
        msg "WARNING: Persistence partition '$PERSIST_LABEL' (ext4) not found."
        return 1
    fi

    msg "Found persistence partition: $persist_dev"

    mkdir -p /mnt/persist

    if ! mount -t ext4 -o rw,noatime "$persist_dev" /mnt/persist 2>/dev/null; then
        msg "WARNING: Failed to mount persistence device $persist_dev."
        return 1
    fi

    # Verify write capability (creates and removes temporary marker file)
    if ! echo "1" > /mnt/persist/.persist_test 2>/dev/null || ! rm -f /mnt/persist/.persist_test 2>/dev/null; then
        msg "WARNING: Persistence filesystem on $persist_dev is not writable."
        umount /mnt/persist 2>/dev/null
        return 1
    fi

    upper_dir="/mnt/persist/infinity-persistence/upper"
    work_dir="/mnt/persist/infinity-persistence/work"

    # Work directory must be clean for overlayfs to mount correctly
    rm -rf "$work_dir" 2>/dev/null
    mkdir -p "$upper_dir" "$work_dir"

    if ! mount -t overlay overlay -o lowerdir=/mnt/ro,upperdir="$upper_dir",workdir="$work_dir" /newroot 2>/dev/null; then
        msg "WARNING: Overlay mount with persistent storage upperdir failed."
        umount /mnt/persist 2>/dev/null
        return 1
    fi

    # Expose persistent partition inside root filesystem for user inspection/backup
    mkdir -p /newroot/mnt/persistence
    if ! mount --bind /mnt/persist /newroot/mnt/persistence 2>/dev/null; then
        msg "WARNING: Could not bind-mount /mnt/persist to /newroot/mnt/persistence."
    fi

    # Mark active persistence in target mount
    echo "$persist_dev" > /newroot/mnt/persistence/.infinity-persistence-active 2>/dev/null

    msg "Persistence active: $persist_dev successfully mounted."
    return 0
}

mkdir -p /mnt/dev /mnt/iso /mnt/ro /mnt/rw /mnt/persist /newroot /tmp

parse_cmdline
parse_persistence_cmdline
rescan_disks
sleep 1

quiet_console
tries=0
found=""
# Bounded wait: 15 attempts, about 15 seconds in total.
while [ "$tries" -lt 15 ]; do
  tries=$((tries + 1))
  [ $((tries % 3)) -eq 1 ] && rescan_disks
  msg "searching partitions for the live image (attempt ${tries}/15)"
  if scan_partitions; then
    found=1
    break
  fi
  sleep 1
done
if [ "${SPLASH_ACTIVE:-0}" = 0 ]; then
  restore_console
fi

if [ -z "$found" ]; then
  die "live image not found on any partition after ${tries} attempts"
fi

if [ "$IMAGE_SOURCE" = "direct" ]; then
  msg "live image found on ${BOOT_DEV}: ${IMAGE_FILE}"
else
  msg "live image found on ${BOOT_DEV} (${IMAGE_SOURCE}): ${IMAGE_FILE}"
fi

# The partition, the loop-mounted ISO (when used) and the squashfs mount stay
# active from here on. They are never unmounted, so the overlay lower layer
# stays valid after switch_root.
if ! mount -t squashfs -o ro,loop "$IMAGE_FILE" /mnt/ro 2>/dev/null; then
  loopdev="$(losetup -f 2>/dev/null || true)"
  [ -n "$loopdev" ] || die "cannot mount squashfs image (no free loop device)"
  losetup -r "$loopdev" "$IMAGE_FILE" || die "losetup failed for ${IMAGE_FILE}"
  mount -t squashfs -o ro "$loopdev" /mnt/ro || die "cannot mount squashfs image ${IMAGE_FILE}"
fi

# Persistence With USB (infinity.persistence=1): overlay upper/work on an
# ext4 partition labelled INFINITY_PERSIST; any failure falls back to the
# RAM tmpfs overlay below (60% cap: on 3.2GB RAM leave room for apps+zram).
# Integrated overlay setup replacing standard tmpfs block in initramfs-init.sh
# Attempts persistent overlay first if PERSIST=1; falls back seamlessly to RAM tmpfs overlay on failure.

PERSIST_SUCCESS=0

if [ "$PERSIST" = "1" ]; then
    if setup_persistence; then
        PERSIST_SUCCESS=1
    else
        msg "Falling back to RAM-based tmpfs overlay (non-persistent)."
    fi
fi

if [ "$PERSIST_SUCCESS" -ne 1 ]; then
    msg "Setting up RAM-based tmpfs overlay..."
    mkdir -p /mnt/rw
    if ! mount -t tmpfs -o size=60% tmpfs /mnt/rw 2>/dev/null; then
        die "Failed to mount tmpfs overlay storage on /mnt/rw"
    fi

    mkdir -p /mnt/rw/upper /mnt/rw/work
    if ! mount -t overlay overlay -o lowerdir=/mnt/ro,upperdir=/mnt/rw/upper,workdir=/mnt/rw/work /newroot 2>/dev/null; then
        die "Failed to mount overlay on /newroot"
    fi
fi

# /sbin/init is infinity-init (PID 1). It starts /usr/bin/infinity-session,
# which starts labwc + infinity-desktop (Infinity OS desktop) directly. Do not fall
# back to a TTY login when either piece is missing: stop with a rescue shell.
if [ ! -f /newroot/sbin/init ]; then
  mkdir -p /newroot/sbin
  if [ -f /newroot/usr/bin/infinity-init ]; then
    ln -sf /usr/bin/infinity-init /newroot/sbin/init
  else
    die "/sbin/init (infinity-init) is missing from the live root"
  fi
fi
[ -x /newroot/sbin/init ] || die "/sbin/init is not executable in the live root"
[ -x /newroot/usr/bin/infinity-session ] || \
  die "/usr/bin/infinity-session (Infinity DE) is missing from the live root"
[ -x /bin/switch_root ] || die "switch_root is missing from the initramfs"

# Expose the read-only squashfs lower layer at /mnt/live-ro in the live
# system. The installer uses it as a clean source for the disk copy, so
# changes made in RAM never end up on the installed system.
mkdir -p /newroot/mnt/live-ro
mount --bind /mnt/ro /newroot/mnt/live-ro 2>/dev/null || true

stop_splash || true
msg "switching to the live root (Infinity DE starts from /sbin/init)"
exec switch_root /newroot /sbin/init

# Reached only when switch_root could not run.
die "switch_root failed"
