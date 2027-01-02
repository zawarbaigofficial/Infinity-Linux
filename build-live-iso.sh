#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 Infinity OS Contributors
# Infinity OS 1.0 Beta — fast x86_64 live ISO builder on Ubuntu 26.04 LTS.
#
# Builds a bootable UEFI + BIOS ISO in a few minutes instead of bootstrapping
# and apt-installing a full Ubuntu system:
#   1. unpack pinned Ubuntu Base 26.04.1 tarball,
#   2. copy the desktop binaries, the Rust userland and every shared library
#      they need from the build host,
#   3. download the Ubuntu mainline kernel (image + modules .deb) and take
#      the firmware from the build host,
#   4. pack LiveOS/squashfs.img and a module aware initramfs,
#   5. write the ISO with GRUB (UEFI + BIOS hybrid) and xorriso.
#
# Environment:
#   ISO_NAME        output file name
#   DISTRO_SUITE    Ubuntu suite (must be resolute, Ubuntu 26.04 LTS)
#   MIRROR          apt mirror (default: https://archive.ubuntu.com/ubuntu)
#   MAINLINE_KERNEL pinned Ubuntu mainline kernel version such as "7.3.9",
#                   or "none" to copy the build host kernel (default: 7.3.9)
#   KERNEL_BASE_URL mainline kernel mirror (default: kernel.ubuntu.com/mainline)
#   APPS_DIR        extra apps, e.g. <APPS_DIR>/infinity-task-manager (Infinity Task Manager)
#   SKIP_ROOTFS=1   reuse build/rootfs
#   SKIP_RUST_BUILD=1  reuse rust-os/target/release

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RUST_DIR="${ROOT_DIR}/rust-os"
BUILD_DIR="${BUILD_DIR:-${ROOT_DIR}/build}"
ROOTFS="${BUILD_DIR}/rootfs"
INITRAMFS_DIR="${BUILD_DIR}/initramfs"
ISO_ROOT="${BUILD_DIR}/iso_root"
APPS_DIR="${APPS_DIR:-${BUILD_DIR}/apps}"
DISTRO_SUITE="${DISTRO_SUITE:-resolute}"
MIRROR="${MIRROR:-https://archive.ubuntu.com/ubuntu}"
ISO_NAME="${ISO_NAME:-infinity-os-1.0.0-beta-x86_64-live.iso}"
MAINLINE_KERNEL="${MAINLINE_KERNEL:-7.3.9}"
KERNEL_BASE_URL="${KERNEL_BASE_URL:-https://kernel.ubuntu.com/mainline}"

START_TIME=${SECONDS}
log() { printf '\033[1;36m[infinity-build %4ds]\033[0m %s\n' "$((SECONDS - START_TIME))" "$*"; }
warn() { printf '\033[1;33m[warning]\033[0m %s\n' "$*" >&2; }
die() { printf '\033[1;31m[error]\033[0m %s\n' "$*" >&2; exit 1; }

report_failure() {
  local code=$?
  printf '::error file=build-live-iso.sh,line=%s::%s failed with exit code %s\n' \
    "${BASH_LINENO[0]:-?}" "${BASH_COMMAND}" "${code}" >&2
  exit "${code}"
}
trap report_failure ERR

# Validate environment values that end up in paths and generated config.
case "${ISO_NAME}" in
  */*|*..*|'') die "ISO_NAME must be a plain file name (got '${ISO_NAME}')" ;;
esac
printf '%s' "${DISTRO_SUITE}" | grep -qE '^[a-z][a-z0-9-]*$' ||
  die "DISTRO_SUITE must be a suite name such as resolute (got '${DISTRO_SUITE}')"
case "${BUILD_DIR}" in
  /|/usr|/etc|/home|"${HOME:-/nonexistent}")
    die "BUILD_DIR '${BUILD_DIR}' is too broad; refusing to build there"
    ;;
esac

check_deps() {
  local missing=() bins=(mksquashfs xorriso cpio gzip git make gcc tar sha256sum \
    chroot depmod ldd busybox find ldconfig curl dpkg-deb mmd mcopy mkfs.vfat)
  if [ "${SKIP_RUST_BUILD:-0}" != "1" ]; then
    bins+=(cargo)
  fi
  for bin in "${bins[@]}"; do
    command -v "${bin}" >/dev/null 2>&1 || missing+=("${bin}")
  done
  [ "${#missing[@]}" -eq 0 ] || die "missing tools: ${missing[*]}"
  [ "$(id -u)" -eq 0 ] || die "run as root (sudo)"
}

build_rust() {
  if [ "${SKIP_RUST_BUILD:-0}" = "1" ]; then
    log "reusing rust-os/target/release"
    return
  fi
  log "building the Rust userland"
  ( cd "${RUST_DIR}" && cargo build --workspace --release )
}

mount_rootfs() {
  for fs in proc sys dev dev/pts; do
    mkdir -p "${ROOTFS}/${fs}"
    mountpoint -q "${ROOTFS}/${fs}" 2>/dev/null ||
      mount --bind "/${fs}" "${ROOTFS}/${fs}" 2>/dev/null || true
  done
}

unmount_rootfs() {
  for fs in dev/pts dev sys proc; do
    mountpoint -q "${ROOTFS}/${fs}" 2>/dev/null && umount -l "${ROOTFS}/${fs}" 2>/dev/null || true
  done
}

# Always drop the bind mounts, even on failure: a stale bind of the host
# /dev or /sys under the rootfs would make the next run's rm -rf traverse
# into the host, or pack host content into the squashfs.
cleanup_mounts() {
  unmount_rootfs
}
trap cleanup_mounts EXIT

assert_no_rootfs_mounts() {
  local fs
  for fs in proc sys dev dev/pts; do
    if mountpoint -q "${ROOTFS}/${fs}" 2>/dev/null; then
      die "${ROOTFS}/${fs} is still a mountpoint; refusing to delete or pack the rootfs"
    fi
  done
}

bootstrap_rootfs() {
  [ "${DISTRO_SUITE}" = "resolute" ] || die "DISTRO_SUITE must be resolute for Ubuntu Base 26.04.1"
  if [ "${SKIP_ROOTFS:-0}" = "1" ] && [ -x "${ROOTFS}/bin/sh" ]; then
    log "reusing existing rootfs"
    return
  fi
  log "bootstrapping Ubuntu Base 26.04.1"
  assert_no_rootfs_mounts
  
  local base_tar="ubuntu-base-26.04.1-base-amd64.tar.gz"
  local base_url="https://cdimage.ubuntu.com/ubuntu-base/releases/26.04/release/${base_tar}"
  local base_sha256="a496a960472ce474a59590b8987d3a1135d3cbef1991f3b1abe8cacfea8bf85a"
  local cache_dir="${BUILD_DIR}/cache"
  local cached_tar="${cache_dir}/${base_tar}"
  
  mkdir -p "${cache_dir}"
  if [ -f "${cached_tar}" ]; then
    log "verifying cached Ubuntu Base tarball"
    echo "${base_sha256}  ${cached_tar}" | sha256sum -c --strict || die "cached Ubuntu Base tarball sha256 mismatch"
  else
    log "downloading Ubuntu Base tarball"
    curl -fL --retry 3 "${base_url}" -o "${cached_tar}.part" || die "failed to download Ubuntu Base tarball"
    echo "${base_sha256}  ${cached_tar}.part" | sha256sum -c --strict || die "downloaded Ubuntu Base tarball sha256 mismatch"
    mv "${cached_tar}.part" "${cached_tar}"
  fi

  rm -rf "${ROOTFS}"
  mkdir -p "${ROOTFS}"
  
  log "extracting Ubuntu Base tarball"
  tar -xpf "${cached_tar}" -C "${ROOTFS}" --numeric-owner || die "failed to extract Ubuntu Base tarball"

  mkdir -p "${ROOTFS}"/{proc,sys,dev,run,tmp,media,mnt,root,etc/infinity,opt}
  chmod 1777 "${ROOTFS}/tmp"
  # Real DNS file: a systemd-resolved stub copied from the build host would
  # break DNS inside the live system. NetworkManager rewrites this file.
  rm -f "${ROOTFS}/etc/resolv.conf"
  printf 'nameserver 1.1.1.1\nnameserver 8.8.8.8\n' > "${ROOTFS}/etc/resolv.conf"
  printf 'Infinitylinux\n' > "${ROOTFS}/etc/hostname"
  printf '127.0.0.1 localhost\n127.0.1.1 Infinitylinux\n::1 localhost ip6-localhost ip6-loopback\n' > "${ROOTFS}/etc/hosts"

  seed_ca_certificates || true
  write_apt_sources
}

# Ubuntu Base ships no CA bundle and lacks hashed cert directories, so the
# first https apt-get update fails cert verification before ca-certificates
# can install. Seed the host bundle and hashed cert links (dereferencing)
# so CApath lookups succeed inside the chroot.
seed_ca_certificates() {
  local f links_seeded=0
  if [ -s /etc/ssl/certs/ca-certificates.crt ]; then
    mkdir -p "${ROOTFS}/etc/ssl/certs"
    install -m 0644 /etc/ssl/certs/ca-certificates.crt \
      "${ROOTFS}/etc/ssl/certs/ca-certificates.crt"
    log "seeded host CA bundle into the rootfs for apt https"
  fi

  if [ -d /etc/ssl/certs ]; then
    mkdir -p "${ROOTFS}/etc/ssl/certs"
    for f in /etc/ssl/certs/*.[0-9]; do
      if [ -e "$f" ]; then
        cp -Lf --remove-destination "$f" "${ROOTFS}/etc/ssl/certs/" 2>/dev/null && links_seeded=1 || true
      fi
    done
    if [ "$links_seeded" -eq 1 ]; then
      log "seeded host hashed CA cert links into the rootfs"
    fi
  fi

  if [ -s "${ROOTFS}/etc/ssl/certs/ca-certificates.crt" ]; then
    return 0
  else
    return 1
  fi
}

# Link the live system to the Ubuntu 26.04 LTS archive so `sudo apt update`,
# `sudo apt upgrade`, `sudo apt install ...` and GNOME Software all work.
write_apt_sources() {
  local suite="${DISTRO_SUITE}"
  local scheme="${1:-https}"
  local security="${scheme}://security.ubuntu.com/ubuntu/"
  mkdir -p "${ROOTFS}/etc/apt/sources.list.d"
  rm -f "${ROOTFS}/etc/apt/sources.list"
  cat > "${ROOTFS}/etc/apt/sources.list.d/ubuntu.sources" <<EOF
Types: deb
URIs: ${scheme}://archive.ubuntu.com/ubuntu/
Suites: ${suite} ${suite}-updates ${suite}-backports
Components: main restricted universe multiverse
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg

Types: deb
URIs: ${security}
Suites: ${suite}-security
Components: main restricted universe multiverse
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg
EOF
  if [ -f /usr/share/keyrings/ubuntu-archive-keyring.gpg ] &&
     [ ! -f "${ROOTFS}/usr/share/keyrings/ubuntu-archive-keyring.gpg" ]; then
    mkdir -p "${ROOTFS}/usr/share/keyrings"
    cp /usr/share/keyrings/ubuntu-archive-keyring.gpg \
      "${ROOTFS}/usr/share/keyrings/ubuntu-archive-keyring.gpg"
  fi
  log "APT sources linked to Ubuntu ${suite} (${suite}-updates, ${suite}-security)"
}

# Install the real Ubuntu runtime packages inside the rootfs. These provide
# NetworkManager + wpa_supplicant, D-Bus policies, sudo, ufw firewall, grim
# screenshots, XWayland (Wine), timezone data and apt package lists.
install_rootfs_packages() {
  if [ "${SKIP_ROOTFS:-0}" = "1" ] && [ -f "${ROOTFS}/etc/infinity/packages-ready-v3" ]; then
    log "reusing installed rootfs packages"
    return
  fi
  log "installing Ubuntu runtime packages inside the ${DISTRO_SUITE} rootfs"
  mkdir -p "${ROOTFS}/usr/sbin" "${ROOTFS}/etc/infinity"
  printf '#!/bin/sh\nexit 101\n' > "${ROOTFS}/usr/sbin/policy-rc.d"
  chmod 0755 "${ROOTFS}/usr/sbin/policy-rc.d"
  if seed_ca_certificates; then
    write_apt_sources
    chroot "${ROOTFS}" env DEBIAN_FRONTEND=noninteractive \
      apt-get -o Acquire::https::CaInfo=/etc/ssl/certs/ca-certificates.crt update -qq ||
      die "apt-get update failed inside the rootfs"
  else
    warn "no CA bundle in rootfs or on host; bootstrapping ca-certificates over http"
    write_apt_sources http
    chroot "${ROOTFS}" env DEBIAN_FRONTEND=noninteractive apt-get update -qq ||
      die "apt-get update (http bootstrap) failed inside the rootfs"
    chroot "${ROOTFS}" env DEBIAN_FRONTEND=noninteractive \
      apt-get install -y --no-install-recommends ca-certificates ||
      die "installing ca-certificates (http bootstrap) failed"
    write_apt_sources
    chroot "${ROOTFS}" env DEBIAN_FRONTEND=noninteractive apt-get update -qq ||
      die "apt-get update failed inside the rootfs"
  fi
  chroot "${ROOTFS}" env DEBIAN_FRONTEND=noninteractive \
    apt-get -o Acquire::https::CaInfo=/etc/ssl/certs/ca-certificates.crt \
    install -y --no-install-recommends \
    sudo ufw grim xwayland network-manager wpasupplicant dbus wl-clipboard xclip xsel \
    xdg-desktop-portal-gtk librsvg2-bin inotify-tools \
    curl ca-certificates rfkill iw pciutils usbutils tzdata \
    fonts-dejavu-core \
    libpam0g libpam-runtime libpam-modules \
    whiptail rsync \
    udev xdg-desktop-portal xdg-desktop-portal-wlr upower brightnessctl wireless-regdb bash-completion nano \
    gdisk parted dosfstools fdisk efibootmgr initramfs-tools grub-common grub2-common grub-efi-amd64-bin grub-pc-bin ||
    die "installing the Ubuntu runtime packages failed"
  # Software center and package backends. Install one by one so an optional
  # package that is missing from the archive cannot stop the ISO build.
  local pkg
  # Snap is not part of Infinity OS: only Ubuntu APT packages and Flatpak
  # (Flathub) are supported. Audio (PipeWire) and Bluetooth (bluez) are
  # installed so sound and Bluetooth work like on Ubuntu.
  # Core packages: the desktop, disks and GTK theme sync break without
  # these, so a failure must fail the build instead of shipping broken.
  # Calamares GUI installer + disk/boot tools are core: a broken installer
  # must fail the build, not ship. Do NOT add calamares-settings-ubuntu-common
  # (pulls kdialog/automirror/systemd assumptions Infinity OS does not have).
  # Explicit Calamares runtime pieces (apt is --no-install-recommends, so
  # Recommends are skipped): smartmontools (smartctl disk probe; already a
  # calamares Depends, kept explicit), libqt6svg6 (Qt SVG icon engine for
  # theme icons; not a calamares Depends), qml6-module-qtquick{,-window}
  # (slideshow/QML UI; calamares-data Depends, kept explicit), xkb-data
  # (real package instead of host-copy fallback), console-setup (ckbcomp
  # keyboard preview picture), btrfs-progs (calamares Recommends, skipped
  # above, so manual btrfs installs would lack mkfs.btrfs). The
  # org.freedesktop.locale1 warning is non-fatal: no systemd-localed by
  # design, locale/keyboard fall back to xkb-data + /etc/default/keyboard.
  for pkg in libgl1-mesa-dri libegl1 libgles2 libgbm1 \
    mesa-vulkan-drivers mesa-va-drivers \
    labwc cage seatd udisks2 ntfs-3g exfatprogs \
    gvfs gvfs-backends \
    libglib2.0-bin gsettings-desktop-schemas dconf-service \
    libgtk-4-1 libadwaita-1-0 polkitd pkexec calamares qt6-wayland \
    squashfs-tools e2fsprogs locales smartmontools libqt6svg6 \
    qml6-module-qtquick qml6-module-qtquick-window xkb-data \
    console-setup btrfs-progs xdg-utils desktop-file-utils shared-mime-info ffmpeg; do
    chroot "${ROOTFS}" env DEBIAN_FRONTEND=noninteractive \
      apt-get install -y --no-install-recommends "${pkg}" >/dev/null 2>&1 ||
      die "core package ${pkg} failed to install in ${DISTRO_SUITE}"
  done
  # ffmpeg is core: the Infinity photo viewer needs the ffmpeg binary in
  # PATH (/usr/bin/ffmpeg) for simple video playback and thumbnails, so a
  # missing binary must fail the build instead of shipping without it.
  chroot "${ROOTFS}" sh -c 'command -v ffmpeg >/dev/null 2>&1' ||
    die "ffmpeg binary missing from PATH in rootfs"
  log "ffmpeg in PATH: $(chroot "${ROOTFS}" ffmpeg -version 2>/dev/null | head -n1)"
  [ -x "${ROOTFS}/usr/bin/pkexec" ] ||
    die "pkexec binary missing from rootfs: usr/bin/pkexec"
  # Filesystem helpers udisks2 shells out to / users format with. Missing
  # one = "wrong fs type ... missing helper program" on real hardware.
  for helper in usr/sbin/mkfs.exfat usr/sbin/exfatlabel usr/sbin/mkfs.vfat \
      usr/sbin/fsck.vfat; do
    [ -x "${ROOTFS}/${helper}" ] ||
      die "filesystem helper missing from rootfs: ${helper}"
  done
  [ -x "${ROOTFS}/usr/sbin/mount.ntfs-3g" ] || [ -x "${ROOTFS}/usr/sbin/mount.ntfs" ] ||
    die "filesystem helper missing from rootfs: usr/sbin/mount.ntfs-3g"
  [ -x "${ROOTFS}/usr/libexec/udisks2/udisksd" ] ||
    [ -x "${ROOTFS}/usr/lib/udisks2/udisksd" ] ||
    die "filesystem helper missing from rootfs: udisksd"
  # Verify the schema GTK/libadwaita dark-mode sync depends on is present.
  chroot "${ROOTFS}" gsettings list-schemas 2>/dev/null |
    grep -qx 'org.gnome.desktop.interface' ||
    die "org.gnome.desktop.interface schema missing in rootfs"
  
  local labwc_ver
  labwc_ver="$(chroot "${ROOTFS}" dpkg-query -W -f='${Version}' labwc 2>/dev/null || true)"
  log "labwc version in rootfs: ${labwc_ver} (expected 0.9.x)"
  case "${labwc_ver}" in
    0.9.*) ;;
    *) die "labwc version check failed: expected 0.9.x, got '${labwc_ver}'" ;;
  esac

  for pkg in gnome-software packagekit flatpak gnome-software-plugin-flatpak \
    libgtk-3-0t64 libcairo2 libpangocairo-1.0-0 \
    libudev1 libdrm2 \
    intel-media-va-driver libvte-2.91-0 \
    wlopm \
    pipewire pipewire-pulse pipewire-alsa wireplumber alsa-utils bluez \
    eog evince mpv file-roller libfuse2t64 \
    libreoffice-writer libreoffice-calc libreoffice-impress; do
    if ! chroot "${ROOTFS}" env DEBIAN_FRONTEND=noninteractive \
        apt-get install -y --no-install-recommends "${pkg}" >/dev/null 2>&1; then
      warn "optional package ${pkg} is not available in ${DISTRO_SUITE}; continuing"
    fi
  done
  # Flathub remote for Flatpak apps in GNOME Software. This needs network; the
  # build host normally has it, and failure is not fatal.
  if chroot "${ROOTFS}" sh -c 'command -v flatpak >/dev/null 2>&1'; then
    for i in 1 2 3; do
      chroot "${ROOTFS}" flatpak remote-add --if-not-exists flathub \
        https://dl.flathub.org/repo/flathub.flatpakrepo >/dev/null 2>&1 && break || sleep 2
    done
    if chroot "${ROOTFS}" flatpak remotes --columns=name 2>/dev/null | grep -qx flathub; then
      log "Flathub remote added successfully."
    else
      warn "could not add the Flathub remote at build time"
    fi
  fi
  # Refresh the lists so Software has package names before Wi-Fi connects.
  chroot "${ROOTFS}" env DEBIAN_FRONTEND=noninteractive apt-get update -qq || true
  chroot "${ROOTFS}" apt-get clean || true
  rm -f "${ROOTFS}/usr/sbin/policy-rc.d" || true
  rm -f "${ROOTFS}/etc/infinity/packages-ready" \
    "${ROOTFS}/etc/infinity/packages-ready-v2" || true
  touch "${ROOTFS}/etc/infinity/packages-ready-v3"
  log "Ubuntu runtime packages installed (apt, NetworkManager, ufw, grim, XWayland)"
}

write_package_manifest() {
  log "writing package manifest"
  mkdir -p "${ROOTFS}/etc/infinity"
  local tmp_manifest="${BUILD_DIR}/package-manifest.tmp"
  if ! chroot "${ROOTFS}" dpkg-query -W -f='${Package}\t${Version}\t${Architecture}\n' | sort > "${tmp_manifest}"; then
    die "dpkg-query failed generating package manifest"
  fi
  [ -s "${tmp_manifest}" ] || die "generated package manifest is empty"
  mv "${tmp_manifest}" "${ROOTFS}/etc/infinity/package-manifest.txt"
}

# --- shared library closure -------------------------------------------------

copy_lib_tree() {
  local file="$1"
  local libs
  libs="$(ldd "${file}" 2>/dev/null | awk '/=> \//{print $3} /^\t\//{print $1}')" || return 0
  local lib target
  while IFS= read -r lib; do
    [ -n "${lib}" ] && [ -f "${lib}" ] || continue
    target="${ROOTFS}${lib}"
    if [ ! -f "${target}" ]; then
      mkdir -p "$(dirname "${target}")"
      cp -L "${lib}" "${target}"
      copy_lib_tree "${lib}"
    fi
  done <<< "${libs}"
}

install_binary() {
  local bin="$1" dest="$2"
  if [ ! -x "${bin}" ]; then
    warn "skipping missing binary ${bin}"
    return 0
  fi
  install -Dm0755 "${bin}" "${ROOTFS}${dest}"
  copy_lib_tree "${bin}"
}

copy_dir() {
  local src="$1" dest="$2"
  [ -d "${src}" ] || return 0
  mkdir -p "${ROOTFS}${dest}"
  # No-clobber: rootfs package files always win over host copies, so apt
  # upgrades are not silently reverted by stale host trees; host files only
  # fill gaps the packages did not provide.
  cp -an "${src}/." "${ROOTFS}${dest}/" 2>/dev/null || true
}

install_runtime() {
  log "copying desktop binaries and libraries from the build host"

  # The dynamic loader MUST match the rootfs glibc. Ubuntu 26.04 binaries
  # segfault if the older build-host loader is copied over them.
  for loader in /lib64/ld-linux-x86-64.so.2 /lib/x86_64-linux-gnu/ld-linux-x86-64.so.2; do
    if [ -f "${loader}" ] && [ ! -e "${ROOTFS}${loader}" ]; then
      install -Dm0755 "${loader}" "${ROOTFS}${loader}"
    fi
  done

  local bin path
  for bin in cage labwc seatd dbus-daemon dbus-launch \
    dbus-update-activation-environment NetworkManager nmcli wpa_supplicant wl-paste curl \
    grim Xwayland ufw sudo rfkill; do
    # Packages installed inside the rootfs come from Ubuntu 26.04 LTS and are
    # kept; the build host copy is only a fallback.
    if [ -x "${ROOTFS}/usr/bin/${bin}" ] || [ -x "${ROOTFS}/usr/sbin/${bin}" ]; then
      continue
    fi
    path="$(command -v "${bin}" 2>/dev/null || true)"
    [ -n "${path}" ] || { warn "host is missing ${bin}"; continue; }
    if [ -x "${ROOTFS}/usr/sbin/${bin}" ]; then
      install_binary "${path}" "/usr/sbin/${bin}"
    else
      install_binary "${path}" "/usr/bin/${bin}"
    fi
  done

  # kmod tools: udev-rs /sbin/modprobe loads GPU, input and WiFi drivers
  # from the rootfs after switch_root. Without modprobe no driver loads.
  for bin in modprobe insmod rmmod lsmod; do
    path="$(command -v "${bin}" 2>/dev/null || true)"
    [ -n "${path}" ] || { warn "host is missing ${bin}"; continue; }
    install_binary "${path}" "/usr/bin/${bin}"
  done
  if [ -x "${ROOTFS}/usr/bin/modprobe" ]; then
    mkdir -p "${ROOTFS}/usr/sbin" "${ROOTFS}/sbin"
    ln -sf /usr/bin/modprobe "${ROOTFS}/usr/sbin/modprobe"
    ln -sf /usr/bin/modprobe "${ROOTFS}/sbin/modprobe"
  fi
  # NetworkManager looks for wpa_supplicant in /usr/sbin.
  if [ -x "${ROOTFS}/usr/bin/wpa_supplicant" ]; then
    mkdir -p "${ROOTFS}/usr/sbin"
    ln -sf /usr/bin/wpa_supplicant "${ROOTFS}/usr/sbin/wpa_supplicant"
  fi

  # udev: libinput (labwc input) and DRM need the udev database, so the ISO
  # must run systemd-udevd. Keep the rootfs udev when APT installed it.
  for bin in /usr/lib/systemd/systemd-udevd /usr/bin/udevadm; do
    [ -x "${bin}" ] || { warn "host is missing ${bin}"; continue; }
    [ -e "${ROOTFS}${bin}" ] && continue
    install_binary "${bin}" "${bin}"
  done
  [ -d "${ROOTFS}/usr/lib/udev/rules.d" ] || copy_dir /usr/lib/udev/rules.d /usr/lib/udev/rules.d
  [ -d "${ROOTFS}/etc/udev" ] || copy_dir /etc/udev /etc/udev

  # NetworkManager Wi-Fi support: device plugins and the wpa_supplicant helper
  # come from the Ubuntu rootfs packages; only copy host files as fallback.
  [ -d "${ROOTFS}/usr/lib/NetworkManager" ] || copy_dir /usr/lib/NetworkManager /usr/lib/NetworkManager
  [ -d "${ROOTFS}/usr/lib/x86_64-linux-gnu/NetworkManager" ] || copy_dir /usr/lib/x86_64-linux-gnu/NetworkManager /usr/lib/x86_64-linux-gnu/NetworkManager
  [ -d "${ROOTFS}/usr/libexec/NetworkManager" ] || copy_dir /usr/libexec/NetworkManager /usr/libexec/NetworkManager

  # Data files the desktop needs: icon themes, GTK settings, pixbuf loaders,
  # GL drivers, fonts and terminal data.
  # xkbcommon needs the XKB keymap data or labwc aborts at startup.
  [ -d "${ROOTFS}/usr/share/X11/xkb" ] || copy_dir /usr/share/X11/xkb /usr/share/X11/xkb
  [ -d "${ROOTFS}/usr/share/X11/locale" ] || copy_dir /usr/share/X11/locale /usr/share/X11/locale
  copy_dir /usr/share/glvnd /usr/share/glvnd
  # glvnd loads the EGL driver from /usr/share/egl/egl_vendor.d. Without it
  # EGL reports "EGL_EXT_platform_base not supported".
  copy_dir /usr/share/egl /usr/share/egl
  # Vulkan ICDs (mesa-vulkan-drivers) let browsers and games use the GPU.
  [ -d "${ROOTFS}/usr/share/vulkan" ] || copy_dir /usr/share/vulkan /usr/share/vulkan
  copy_dir /usr/share/libinput /usr/share/libinput
  copy_dir /usr/share/labwc /usr/share/labwc
  copy_dir /usr/share/themes /usr/share/themes
  [ -d "${ROOTFS}/usr/share/dbus-1" ] || copy_dir /usr/share/dbus-1 /usr/share/dbus-1
  [ -d "${ROOTFS}/etc/dbus-1" ] || copy_dir /etc/dbus-1 /etc/dbus-1
  # curl + CA certificates let Infinity Task Manager and APT use HTTPS.
  [ -f "${ROOTFS}/etc/ssl/certs/ca-certificates.crt" ] || copy_dir /etc/ssl/certs /etc/ssl/certs
  [ -d "${ROOTFS}/usr/share/ca-certificates" ] || copy_dir /usr/share/ca-certificates /usr/share/ca-certificates
  copy_dir /usr/share/glib-2.0/schemas /usr/share/glib-2.0/schemas
  [ -d "${ROOTFS}/usr/share/fonts/truetype" ] || copy_dir /usr/share/fonts/truetype /usr/share/fonts/truetype
  # GTK applications and font handling need the fontconfig setup.
  copy_dir /etc/fonts /etc/fonts
  copy_dir /usr/share/mime /usr/share/mime
  copy_dir /usr/share/icons/hicolor /usr/share/icons/hicolor
  copy_dir /usr/share/wayland-protocols /usr/share/wayland-protocols
  copy_dir /usr/lib/x86_64-linux-gnu/gdk-pixbuf-2.0 /usr/lib/x86_64-linux-gnu/gdk-pixbuf-2.0
  copy_dir /usr/lib/x86_64-linux-gnu/gio /usr/lib/x86_64-linux-gnu/gio
  copy_dir /usr/lib/x86_64-linux-gnu/gtk-3.0 /usr/lib/x86_64-linux-gnu/gtk-3.0
  copy_dir /usr/share/gtk-3.0 /usr/share/gtk-3.0
  # EGL / GLES / GBM userspace: wlroots loads these at runtime, not via ldd.
  local gl lib
  for gl in /usr/lib/x86_64-linux-gnu/libEGL.so.1 \
    /usr/lib/x86_64-linux-gnu/libEGL_mesa.so.0 \
    /usr/lib/x86_64-linux-gnu/libwayland-egl.so.1 \
    /usr/lib/x86_64-linux-gnu/libGLESv2.so.2 \
    /usr/lib/x86_64-linux-gnu/libGL.so.1 \
    /usr/lib/x86_64-linux-gnu/libgbm.so.1 \
    /usr/lib/x86_64-linux-gnu/libglapi.so.0 \
    /usr/lib/x86_64-linux-gnu/libvulkan.so.1; do
    [ -f "${gl}" ] || continue
    target="${ROOTFS}${gl}"
    if [ ! -f "${target}" ]; then
      mkdir -p "$(dirname "${target}")"
      cp -L "${gl}" "${target}"
    fi
    copy_lib_tree "${gl}"
  done

  local dri
  for dri in /usr/lib/x86_64-linux-gnu/dri/swrast_dri.so \
    /usr/lib/x86_64-linux-gnu/dri/kms_swrast_dri.so \
    /usr/lib/x86_64-linux-gnu/dri/i915_dri.so \
    /usr/lib/x86_64-linux-gnu/dri/radeonsi_dri.so \
    /usr/lib/x86_64-linux-gnu/dri/amdgpu_dri.so \
    /usr/lib/x86_64-linux-gnu/dri/virtio_gpu_dri.so \
    /usr/lib/x86_64-linux-gnu/dri/vmwgfx_dri.so \
    /usr/lib/x86_64-linux-gnu/dri/bochs_dri.so; do
    [ -f "${dri}" ] || continue
    install -Dm0644 "${dri}" "${ROOTFS}${dri}"
    copy_lib_tree "${dri}"
  done
  copy_dir /usr/share/terminfo /usr/share/terminfo
}

# --- kernel -----------------------------------------------------------------

# Directory that holds the kernel modules inside the rootfs. Ubuntu debs use
# usr/lib/modules (merged /usr); a host kernel copy uses lib/modules.
rootfs_module_root() {
  local d
  for d in "${ROOTFS}/lib/modules" "${ROOTFS}/usr/lib/modules"; do
    if [ -d "${d}" ] && [ -n "$(ls -A "${d}" 2>/dev/null)" ]; then
      printf '%s\n' "${d}"
      return 0
    fi
  done
  return 1
}

# Turn a pinned version such as "7.3.9" (or "v7.3.9") into the mainline
# directory name. Prints it, or fails when the value is not a full version.
mainline_dir_for() {
  local want="${1#v}"
  printf '%s' "${want}" | grep -qE '^[0-9]+\.[0-9]+\.[0-9]+$' || return 1
  printf 'v%s\n' "${want}"
}

# Unpack the Ubuntu mainline linux-image and linux-modules .deb into the rootfs.
# Returns 1 when the download or the layout is not usable, so the caller can
# fall back to the kernel of the build host.
install_mainline_kernel() {
  local want="${MAINLINE_KERNEL:-7.3.9}"
  [ "${want}" = "none" ] && return 1
  command -v dpkg-deb >/dev/null 2>&1 || {
    warn "dpkg-deb is missing; cannot unpack a mainline kernel"
    return 1
  }

  local dir listing base image_deb modules_deb extra_deb
  dir="$(mainline_dir_for "${want}")" || {
    warn "MAINLINE_KERNEL must be a full version such as 7.3.9 (got '${want}')"
    return 1
  }

  base="${KERNEL_BASE_URL}/${dir}/amd64"
  listing="$(curl --proto "=https" --proto-redir "=https" -fsSL "${base}/" 2>/dev/null || true)"
  case "${listing}" in
    *linux-image*) ;;
    *)
      base="${KERNEL_BASE_URL}/${dir}"
      listing="$(curl --proto "=https" --proto-redir "=https" -fsSL "${base}/" 2>/dev/null || true)"
      ;;
  esac

  image_deb="$(printf '%s\n' "${listing}" |
    grep -oE 'linux-image-unsigned-[0-9][A-Za-z0-9._~+-]*_amd64\.deb' | head -n1)"
  modules_deb="$(printf '%s\n' "${listing}" |
    grep -oE 'linux-modules-[0-9][A-Za-z0-9._~+-]*_amd64\.deb' | head -n1)"
  # Optional: older mainline dirs split fs drivers (ntfs3/exfat) into
  # linux-modules-extra; newer Ubuntu merged it into linux-modules.
  extra_deb="$(printf '%s\n' "${listing}" |
    grep -oE 'linux-modules-extra-[0-9][A-Za-z0-9._~+-]*_amd64\.deb' | head -n1 || true)"
  if [ -z "${image_deb}" ] || [ -z "${modules_deb}" ]; then
    warn "no kernel .deb in ${base}"
    return 1
  fi

  local debs="${BUILD_DIR}/kernel-debs" name
  mkdir -p "${debs}"
  log "downloading the Ubuntu mainline kernel ${dir}"
  for name in "${image_deb}" "${modules_deb}" ${extra_deb:+"${extra_deb}"}; do
    if [ ! -f "${debs}/${name}" ]; then
      curl --proto "=https" --proto-redir "=https" -fL --retry 3 --retry-delay 2 -o "${debs}/${name}" \
        "${base}/${name}" || { warn "download failed: ${name}"; return 1; }
    fi
  done

  # Verify the kernel .debs against the CHECKSUMS file published next to
  # them when it is available; a mismatch means a corrupt or tampered
  # download and must not end up in the ISO.
  local checksums
  checksums="$(curl --proto "=https" --proto-redir "=https" -fsSL "${base}/CHECKSUMS" 2>/dev/null || true)"
  if [ -n "${checksums}" ]; then
    for name in "${image_deb}" "${modules_deb}" ${extra_deb:+"${extra_deb}"}; do
      local want
      # CHECKSUMS lists a SHA-1 section before SHA-256; only accept a
      # 64-hex-digit digest so the SHA-1 entry is never picked by mistake.
      want="$(printf '%s\n' "${checksums}" | awk -v n="${name}" 'length($1) == 64 && ($2 == n || $2 == "*" n) {print $1; exit}')"
      if [ -n "${want}" ]; then
        if ! printf '%s  %s\n' "${want}" "${debs}/${name}" | sha256sum -c - >/dev/null 2>&1; then
          warn "SHA-256 mismatch for ${name}; refusing the mainline kernel"
          return 1
        fi
        log "SHA-256 verified for ${name}"
      else
        warn "no CHECKSUMS entry for ${name}"
      fi
    done
  else
    warn "no CHECKSUMS file next to the mainline kernel; cannot verify downloads"
  fi

  for name in "${image_deb}" "${modules_deb}" ${extra_deb:+"${extra_deb}"}; do
    dpkg-deb -x "${debs}/${name}" "${ROOTFS}" || {
      warn "cannot unpack ${name}"
      return 1
    }
  done

  # The .deb puts the modules in usr/lib/modules. Make /lib/modules reach them
  # even when the rootfs has a plain /lib directory.
  if [ -d "${ROOTFS}/usr/lib/modules" ] && [ ! -L "${ROOTFS}/lib" ]; then
    rmdir "${ROOTFS}/lib/modules" 2>/dev/null || true
    if [ ! -e "${ROOTFS}/lib/modules" ]; then
      mkdir -p "${ROOTFS}/lib"
      ln -s ../usr/lib/modules "${ROOTFS}/lib/modules"
    fi
  fi

  local modroot version
  modroot="$(rootfs_module_root)" || {
    warn "the mainline kernel has no modules; not usable"
    return 1
  }
  version="$(ls -1 "${modroot}" | head -n1)"
  depmod -b "${ROOTFS}" "${version}" || die "depmod failed for ${version}"
  for mod in exfat vfat; do
    modprobe -d "${ROOTFS}" -S "${version}" --show-depends "${mod}" >/dev/null 2>&1 ||
      grep -qx "kernel/fs/${mod}/${mod}.ko" \
        "${modroot}/${version}/modules.builtin" 2>/dev/null ||
      die "kernel module ${mod} missing (linux-modules-extra not fetched?)"
  done
  # Kernel >=7.1 may rename ntfs3 to ntfs; accept either, die on neither.
  modprobe -d "${ROOTFS}" -S "${version}" --show-depends ntfs3 >/dev/null 2>&1 ||
    modprobe -d "${ROOTFS}" -S "${version}" --show-depends ntfs >/dev/null 2>&1 ||
    grep -qxE 'kernel/fs/(ntfs3/ntfs3|ntfs/ntfs)\.ko' \
      "${modroot}/${version}/modules.builtin" 2>/dev/null ||
    die "kernel module ntfs3/ntfs missing (linux-modules-extra not fetched?)"
  log "mainline kernel ${version} is in the rootfs (${modroot#${ROOTFS}})"
  return 0
}

# Fallback: use the running kernel of the build host.
install_host_kernel() {
  local version kernel
  version="$(uname -r)"
  [ -d "/lib/modules/${version}" ] || die "no /lib/modules/${version} on this host"

  kernel="$(ls -1 "/boot/vmlinuz-${version}" 2>/dev/null | head -n1 || true)"
  if [ -z "${kernel}" ]; then
    kernel="$(ls -1 /boot/vmlinuz-* 2>/dev/null | head -n1 || true)"
  fi
  [ -n "${kernel}" ] || die "no kernel image in /boot; use MAINLINE_KERNEL or install linux-image-generic"

  cp -L "${kernel}" "${ROOTFS}/boot/vmlinuz-${version}"
  cp -a "/lib/modules/${version}" "${ROOTFS}/lib/modules/" 2>/dev/null || true
}

# Laptop WiFi, GPU and Bluetooth firmware from the build host.
#
# Linux Wi-Fi cards need both the kernel driver module and the matching
# firmware blob at /lib/firmware. The copy below has two passes:
#   1. a broad set of common Wi-Fi/GPU/Bluetooth firmware directories and files;
#   2. every firmware file referenced by wireless, USB-network and Bluetooth
#      kernel modules (read with `modinfo -F firmware`). Pass 2 catches newer
#      cards whose firmware path is not in the fixed list (rt2870.bin, mt7925,
#      rsi, mwifiex, wl12xx, intel/Bluetooth, ...).
# Put one firmware file into the rootfs under its plain name. Ubuntu ships
# firmware compressed (.zst, .xz, .gz); the kernel driver asks for the plain
# name (for example iwlwifi-8265-36.ucode), so compressed copies must be
# decompressed or the driver reports "no suitable firmware found".
copy_firmware_file() {
  local src="$1" rel="$2" dest
  dest="${ROOTFS}/lib/firmware/${rel}"
  [ -e "${dest}" ] && return 0
  [ -e "${src}" ] || return 0
  mkdir -p "$(dirname "${dest}")"
  local suffix=""
  case "${src}" in
    *.zst)
      suffix=".zst"
      if command -v zstd >/dev/null 2>&1 &&
         zstd -d -q -f -o "${dest}" "${src}" 2>/dev/null; then
        return 0
      fi
      ;;
    *.xz)
      suffix=".xz"
      if command -v xz >/dev/null 2>&1 && xz -dc "${src}" > "${dest}" 2>/dev/null; then
        return 0
      fi
      ;;
    *.gz)
      suffix=".gz"
      if command -v gzip >/dev/null 2>&1 && gzip -dc "${src}" > "${dest}" 2>/dev/null; then
        return 0
      fi
      ;;
  esac
  rm -f "${dest}"
  if [ -n "${suffix}" ]; then
    # Never write compressed bytes under the plain firmware name. Keep the
    # compressed file under its real name: the kernel can load .zst/.xz/.gz
    # firmware itself when built with CONFIG_FW_LOADER_COMPRESS.
    dest="${dest}${suffix}"
    [ -e "${dest}" ] && return 0
    mkdir -p "$(dirname "${dest}")"
    warn "could not decompress ${src}; keeping the compressed firmware file"
  fi
  cp -L "${src}" "${dest}" 2>/dev/null || true
}

install_firmware() {
  local fwroot="/lib/firmware"
  [ -d "${fwroot}" ] || fwroot="/usr/lib/firmware"
  mkdir -p "${ROOTFS}/lib/firmware"
  local fw fwdir base
  for fwdir in iwlwifi-*.ucode iwlwifi*.ucode amdgpu radeon i915 xe intel rtw88 rtw89 \
    ath10k ath11k ath12k ath6k ath9k_htc brcm cypress mrvl nxp qca qcom mediatek mt76 \
    rtlwifi rtl_bt rtl_nic rtl8188efw.bin rtl8192e* rtl8712u.bin rtl8762* rtl8821* \
    rt2870.bin rt3070.bin rt73.bin ar9170.fw zd1211* carl9170* rsi mwifiex* \
    wilc* wl1271-nvs.bin wl18xx-conf.bin wl1251* wl12xx* libertas ti-connectivity \
    regulatory.db regulatory.db.p7s; do
    for fw in "${fwroot}"/${fwdir} \
      "${fwroot}"/${fwdir}.zst "${fwroot}"/${fwdir}.xz "${fwroot}"/${fwdir}.gz; do
      [ -e "${fw}" ] || continue
      if [ -d "${fw}" ]; then
        cp -a "${fw}" "${ROOTFS}/lib/firmware/" 2>/dev/null || true
      else
        base="$(basename "${fw}")"
        base="${base%.zst}"; base="${base%.xz}"; base="${base%.gz}"
        copy_firmware_file "${fw}" "${base}"
      fi
    done
  done

  # Pass 2: firmware requested by the installed kernel's network and GPU
  # modules (i915/xe, amdgpu/radeon, ...).
  local modroot version modfw
  if modroot="$(rootfs_module_root)" && command -v modinfo >/dev/null 2>&1; then
    version="$(ls -1 "${modroot}" | head -n1)"
    while IFS= read -r modfw; do
      [ -n "${modfw}" ] || continue
      case "${modfw}" in
        /*|*' '*) continue ;;
      esac
      [ -e "${ROOTFS}/lib/firmware/${modfw}" ] && continue
      for fw in "${fwroot}/${modfw}" "${fwroot}/${modfw}.zst" \
        "${fwroot}/${modfw}.xz" "${fwroot}/${modfw}.gz"; do
        [ -e "${fw}" ] || continue
        copy_firmware_file "${fw}" "${modfw}"
        break
      done
    done < <(find "${modroot}/${version}" \
        \( -path '*/drivers/net/wireless/*' -o -path '*/drivers/net/usb/*' \
           -o -path '*/drivers/bluetooth/*' -o -path '*/drivers/gpu/drm/*' \) \
        -name '*.ko*' -print0 2>/dev/null |
      xargs -0 -r -n1 modinfo -F firmware 2>/dev/null | sort -u)
  fi

  # Decompress firmware files inside copied directories (intel/, mediatek/,
  # rtw88/, ...). Plain files stay as they are.
  local f
  while IFS= read -r f; do
    case "${f}" in *.tar.zst) continue ;; esac
    if zstd -d -q -f -o "${f%.zst}" "${f}" 2>/dev/null; then
      rm -f "${f}"
    fi
  done < <(find "${ROOTFS}/lib/firmware" -type f -name '*.zst' 2>/dev/null)
  while IFS= read -r f; do
    if xz -dc "${f}" > "${f%.xz}" 2>/dev/null; then
      rm -f "${f}"
    else
      rm -f "${f%.xz}"
    fi
  done < <(find "${ROOTFS}/lib/firmware" -type f -name '*.xz' 2>/dev/null)
  while IFS= read -r f; do
    if gzip -dc "${f}" > "${f%.gz}" 2>/dev/null; then
      rm -f "${f}"
    else
      rm -f "${f%.gz}"
    fi
  done < <(find "${ROOTFS}/lib/firmware" -type f -name '*.gz' 2>/dev/null)

  local fw_count iwl_count
  fw_count="$(find "${ROOTFS}/lib/firmware" \( -type f -o -type l \) 2>/dev/null | wc -l)"
  iwl_count="$(find "${ROOTFS}/lib/firmware" -maxdepth 1 -name 'iwlwifi-*' 2>/dev/null | wc -l)"
  [ "${fw_count}" -gt 0 ] || warn "no firmware files copied; Wi-Fi and GPU may not work"
  log "firmware ready (${fw_count} files from ${fwroot}, ${iwl_count} Intel Wi-Fi files)"
}

install_kernel() {
  mkdir -p "${ROOTFS}/boot" "${ROOTFS}/lib/modules"
  # Exactly one kernel: the initramfs builder takes the first modules directory.
  rm -rf "${ROOTFS}"/lib/modules/* "${ROOTFS}"/usr/lib/modules/*
  rm -f "${ROOTFS}"/boot/vmlinuz-*

  if install_mainline_kernel; then
    log "kernel source: Ubuntu mainline (${MAINLINE_KERNEL#v})"
  elif [ "${MAINLINE_KERNEL}" = "none" ]; then
    log "kernel source: build host ($(uname -r))"
    install_host_kernel
  else
    # Fail closed: silently shipping the build host's kernel would break
    # the pinned-kernel promise and can publish an untested ISO as success.
    die "pinned mainline kernel ${MAINLINE_KERNEL} could not be installed; set MAINLINE_KERNEL=none to use the host kernel explicitly"
  fi
  install_firmware
}

configure_rootfs() {
  log "configuring the live system"
  # dbus and seatd need a machine id and their own user.
  mkdir -p "${ROOTFS}/run/dbus" "${ROOTFS}/var/lib/dbus"
  head -c 16 /dev/urandom | od -An -tx1 | tr -d ' \n' > "${ROOTFS}/etc/machine-id"
  cp "${ROOTFS}/etc/machine-id" "${ROOTFS}/var/lib/dbus/machine-id"
  for svc_user in messagebus seatd; do
    chroot "${ROOTFS}" getent passwd "${svc_user}" >/dev/null 2>&1 ||
      chroot "${ROOTFS}" useradd -r -s /usr/sbin/nologin -d /nonexistent \
        "${svc_user}" 2>/dev/null || true
  done
  chroot "${ROOTFS}" getent group polkitd >/dev/null 2>&1 || chroot "${ROOTFS}" groupadd -f polkitd || true
  chroot "${ROOTFS}" getent passwd polkitd >/dev/null 2>&1 || chroot "${ROOTFS}" useradd -r -s /usr/sbin/nologin -d /var/lib/polkit-1 -g polkitd polkitd 2>/dev/null || true
  mkdir -p "${ROOTFS}/var/lib/polkit-1"
  chroot "${ROOTFS}" chown polkitd:polkitd /var/lib/polkit-1 2>/dev/null || true
  chroot "${ROOTFS}" chmod 0700 /var/lib/polkit-1 2>/dev/null || true
  if ! chroot "${ROOTFS}" getent passwd polkitd >/dev/null 2>&1; then
    warn "polkitd user still missing in rootfs after creation attempt"
  fi
  if [ ! -x "${ROOTFS}/usr/lib/polkit-1/polkitd" ] && [ ! -x "${ROOTFS}/usr/libexec/polkitd" ]; then
    warn "polkitd binary missing in rootfs"
  fi
  chown messagebus:messagebus "${ROOTFS}/var/lib/dbus" 2>/dev/null || true

  chroot "${ROOTFS}" getent group netdev >/dev/null 2>&1 ||
    chroot "${ROOTFS}" groupadd -f netdev >/dev/null 2>&1 || true
  # plugdev: udisks2 mount-class polkit rule (50-infinity-udisks-mount.rules).
  # netdev: /dev/rfkill group access (70-infinity-rfkill.rules).
  local groups="" group
  for group in video input audio render sudo plugdev netdev; do
    chroot "${ROOTFS}" getent group "${group}" >/dev/null 2>&1 &&
      groups="${groups:+${groups},}${group}"
  done
  if ! chroot "${ROOTFS}" id live >/dev/null 2>&1; then
    chroot "${ROOTFS}" useradd -m -s /bin/bash ${groups:+-G "${groups}"} live ||
      chroot "${ROOTFS}" useradd -m -s /bin/bash live
    echo 'live:infinity' | chroot "${ROOTFS}" chpasswd
  elif [ -n "${groups}" ]; then
    # Cached rootfs: live may predate plugdev; add groups without resetting pw.
    chroot "${ROOTFS}" usermod -aG "${groups}" live || true
  fi

  cp "${RUST_DIR}/kernel/infinity_x64.config" "${ROOTFS}/etc/infinity/kernel_x64.config"
  mkdir -p "${ROOTFS}/etc/infinity"
  cp "${RUST_DIR}/boot/grub/grub.cfg" "${ROOTFS}/etc/infinity/grub.cfg"

  # The ISO has no distribution udev rule set. Ship the input_id rule so
  # libinput (labwc) can find keyboards, mice and touchpads.
  mkdir -p "${ROOTFS}/etc/udev/rules.d"
  install -Dm0644 "${RUST_DIR}/boot/60-input-id.rules" \
    "${ROOTFS}/etc/udev/rules.d/60-input-id.rules"
  # /dev/rfkill is root-only by default and there is no logind uaccess ACL;
  # give the netdev group (live + installed desktop user) write access so
  # Settings/panel rfkill unblock works without sudo.
  cat <<'EOF' > "${ROOTFS}/etc/udev/rules.d/70-infinity-rfkill.rules"
SUBSYSTEM=="misc", KERNEL=="rfkill", GROUP="netdev", MODE="0660"
EOF
  chmod 0644 "${ROOTFS}/etc/udev/rules.d/70-infinity-rfkill.rules"

  local home="${ROOTFS}/home/live"
  mkdir -p "${home}/.config/labwc" "${home}/.config/infinity-desktop" \
    "${home}/.cache" "${home}/.local/share/Trash/files" \
    "${home}/.local/share/Trash/info" \
    "${home}/Desktop" "${home}/Documents" "${home}/Downloads" \
    "${home}/Music" "${home}/Pictures" "${home}/Public" \
    "${home}/Templates" "${home}/Videos"
  chmod 0700 "${home}/.cache"

  touch "${home}/Templates/Text Document.txt"
  printf '# Markdown Document\n\n' > "${home}/Templates/Markdown Document.md"
  printf '<!DOCTYPE html>\n<html>\n<head><title></title></head>\n<body></body>\n</html>\n' > "${home}/Templates/HTML Document.html"
  printf '#!/bin/sh\nset -eu\n' > "${home}/Templates/Shell Script.sh"
  chmod +x "${home}/Templates/Shell Script.sh"

  cat << 'EOF' > "${home}/.config/user-dirs.dirs"
XDG_DESKTOP_DIR="$HOME/Desktop"
XDG_DOWNLOAD_DIR="$HOME/Downloads"
XDG_TEMPLATES_DIR="$HOME/Templates"
XDG_PUBLICSHARE_DIR="$HOME/Public"
XDG_DOCUMENTS_DIR="$HOME/Documents"
XDG_MUSIC_DIR="$HOME/Music"
XDG_PICTURES_DIR="$HOME/Pictures"
XDG_VIDEOS_DIR="$HOME/Videos"
EOF

  # Green/red "pro Linux" terminal: user@Infinitylinux in red, the rest of the
  # prompt, command output, OSC133 shell integration, exit codes, and history for AI agents.
  mkdir -p "${ROOTFS}/etc/profile.d"
  cat > "${ROOTFS}/etc/profile.d/infinity-shell.sh" <<'SHELLEOF'
# Infinity OS shell look: red user@host, green path and green file colours.
if [ -n "${BASH_VERSION:-}" ]; then
  case $- in
    *i*)
      _inf_started=
      _inf_prompt() {
        local _inf_exit=$?
        hash -r
        history -a 2>/dev/null
        local _inf_r='\[\e[1;31m\]'
        local _inf_g='\[\e[1;32m\]'
        local _inf_0='\[\e[0m\]'
        local _inf_b=""
        if [ "${INFINITY_TERMINAL:-}" = "1" ] || [ "${TERM_PROGRAM:-}" = "InfinityTerminal" ]; then
          if [ -n "$_inf_started" ]; then
            printf '\e]133;D;%s\e\\' "$_inf_exit"
          else
            _inf_started=1
          fi
          local _inf_pwd="$PWD"
          _inf_pwd="${_inf_pwd//\%/%25}"
          _inf_pwd="${_inf_pwd// /%20}"
          _inf_pwd="${_inf_pwd//#/%23}"
          printf '\e]7;file://%s%s\e\\' "${HOSTNAME:-}" "$_inf_pwd"
          local _inf_title="$PWD"
          if [ -n "${HOME:-}" ]; then
            case "$_inf_title" in
              "$HOME") _inf_title="~" ;;
              "$HOME"/*) _inf_title="~${_inf_title#$HOME}" ;;
            esac
          fi
          printf '\e]0;%s\e\\' "$_inf_title"
          printf '\e]133;A\e\\'
          _inf_b='\[\e]133;B\a\]'
        fi
        local _inf_exit_str=""
        if [ "$_inf_exit" -ne 0 ]; then
          _inf_exit_str="${_inf_r} [exit ${_inf_exit}]${_inf_0}"
        fi
        PS1="${_inf_r}\\u@Infinitylinux${_inf_0}:${_inf_g}\\w${_inf_0}${_inf_exit_str}\\$ ${_inf_b}"
      }
      if [ "${INFINITY_TERMINAL:-}" = "1" ] || [ "${TERM_PROGRAM:-}" = "InfinityTerminal" ]; then
        PS0='\[\e]133;C\a\]'
      fi
      shopt -s histappend checkwinsize
      HISTSIZE=50000
      HISTFILESIZE=100000
      HISTCONTROL=ignoredups:ignorespace
      export HISTSIZE HISTFILESIZE HISTCONTROL
      ;;
  esac
fi
export LS_COLORS='di=01;32:ln=01;32:ex=01;32:so=01;32:pi=32:*.txt=32:*.md=32:*.conf=32:*.sh=32:*.rs=32:*.py=32:*.json=32:*.toml=32:*.tar=32:*.gz=32:*.zip=32'
if [ "${INFINITY_TERMINAL:-}" = "1" ] || [ "${TERM_PROGRAM:-}" = "InfinityTerminal" ]; then
  export COLORTERM=truecolor
fi
if [ -z "${LANG:-}" ] && [ -z "${LC_ALL:-}" ] && [ -z "${LC_CTYPE:-}" ]; then
  export LANG=C.UTF-8
fi
alias ls='ls --color=auto'
alias grep='grep --color=auto'
alias ll='ls -lah --color=auto'
alias la='ls -A --color=auto'
alias ip='ip -color=auto'
# User PATH folders from Settings > PATH / Environment
# (~/.config/infinity-desktop/paths.txt), appended after system folders so
# system tools (ffmpeg, ...) cannot be shadowed. Mirrors apply_user_paths()
# in infinity-session.sh for login shells, which the desktop session is not.
if [ -n "${HOME:-}" ] && [ -f "$HOME/.config/infinity-desktop/paths.txt" ] \
   && [ ! -L "$HOME/.config/infinity-desktop/paths.txt" ]; then
  _inf_paths=""
  _inf_count=0
  while IFS= read -r _inf_line || [ -n "$_inf_line" ]; do
    _inf_line=$(printf '%s' "$_inf_line" | tr -d '\r')
    _inf_count=$((_inf_count + 1))
    [ "$_inf_count" -gt 32 ] && break
    case "$_inf_line" in
      ''|'#'*) continue ;;
      /*) ;;
      *) continue ;;
    esac
    case "$_inf_line" in
      *:*|*[[:space:]]*|*..*) continue ;;
    esac
    [ "${#_inf_line}" -gt 255 ] && continue
    [ -d "$_inf_line" ] || continue
    case ":$PATH:$_inf_paths:" in
      *":$_inf_line:"*) continue ;;
    esac
    _inf_paths="${_inf_paths:+$_inf_paths:}$_inf_line"
  done < "$HOME/.config/infinity-desktop/paths.txt"
  if [ -n "$_inf_paths" ]; then
    PATH="$PATH:$_inf_paths"
    export PATH
  fi
  unset _inf_paths _inf_count _inf_line
fi
# New installs appear in running shells: user/flatpak bins (appended, so
# system tools stay unshadowable) + bash hash refresh each prompt.
case ":$PATH:" in *":$HOME/.local/bin:"*) ;; *) PATH="$PATH:$HOME/.local/bin" ;; esac
case ":$PATH:" in *":/var/lib/flatpak/exports/bin:"*) ;; *) PATH="$PATH:/var/lib/flatpak/exports/bin:$HOME/.local/share/flatpak/exports/bin" ;; esac
export PATH
if [ -n "${BASH_VERSION:-}" ]; then
  case "${PROMPT_COMMAND:-}" in
    *'_inf_prompt'*) ;;
    *)
      if [ -n "${PROMPT_COMMAND:-}" ]; then
        PROMPT_COMMAND="_inf_prompt;$PROMPT_COMMAND"
      else
        PROMPT_COMMAND="_inf_prompt"
      fi
      ;;
  esac
fi
SHELLEOF
  chmod 0644 "${ROOTFS}/etc/profile.d/infinity-shell.sh"
  cat > "${home}/.bashrc" <<'BASHEOF'
if [ -f /etc/profile.d/infinity-shell.sh ]; then
  . /etc/profile.d/infinity-shell.sh
fi
BASHEOF
  printf '\nif [ -f /etc/profile.d/infinity-shell.sh ]; then . /etc/profile.d/infinity-shell.sh; fi\n' >> "${ROOTFS}/root/.bashrc"

  # labwc configuration template: infinity-session fills in the screen-size
  # placeholders at boot (taskbar strip, popup positions, margin) and writes
  # ~/.config/labwc/rc.xml for the desktop user.
  install -Dm0644 "${RUST_DIR}/desktop/labwc/rc.xml" \
    "${ROOTFS}/usr/share/infinity/labwc/rc.xml"
  # Infinity theme for labwc window decorations, menus and workspace switcher.
  mkdir -p "${ROOTFS}/usr/share/themes/Infinity/labwc"
  install -Dm0644 "${RUST_DIR}/desktop/labwc/themes/Infinity/labwc/themerc" \
    "${ROOTFS}/usr/share/themes/Infinity/labwc/themerc"
  cat > "${home}/.config/labwc/environment" <<'ENVEOF'
XKB_DEFAULT_LAYOUT=us
XCURSOR_SIZE=24
XCURSOR_THEME=Adwaita
ENVEOF
  cat > "${home}/.config/infinity-desktop/settings.conf" <<'SETEOF'
# Infinity OS desktop settings (edited by Infinity Settings)
wallpaper=bloom
accent=cyan
gtk_theme=ZorinBlue-Dark
icon_theme=Zorin
cursor_theme=Adwaita
cursor_color=default
theme_mode=dark
taskbar_align=center
settings_sidebar_compact=false
timezone=Etc/UTC
language=en_US.UTF-8
taskbar_style=smooth
taskbar_style_migrated=1
keyboard_layout=us
cursor_size=24
natural_scroll=false
tap_click=true
ui_scale=100
camera=true
microphone=true
location=false
SETEOF

  # Default GTK look: Zorin OS Blue Dark theme, Zorin icons, Adwaita cursor.
  local gtk_ini
  gtk_ini='[Settings]
gtk-theme-name=ZorinBlue-Dark
gtk-icon-theme-name=Zorin
gtk-cursor-theme-name=Adwaita
gtk-cursor-theme-size=24
gtk-application-prefer-dark-theme=1
gtk-font-name=DejaVu Sans 10
'
  for ver in 3.0 4.0; do
    # /etc/xdg drop-in location, not the package-owned /etc/gtk-* files,
    # so apt upgrades cannot clobber/conflict with Infinity defaults.
    mkdir -p "${ROOTFS}/etc/xdg/gtk-${ver}" "${home}/.config/gtk-${ver}"
    printf '%s' "${gtk_ini}" > "${ROOTFS}/etc/xdg/gtk-${ver}/settings.ini"
    printf '%s' "${gtk_ini}" > "${home}/.config/gtk-${ver}/settings.ini"
  done

  # PolicyKit rule: the live user may install and remove packages and Flatpak
  # apps from Software without a password prompt (live system has no polkit agent).
  mkdir -p "${ROOTFS}/etc/polkit-1/rules.d"
  cat > "${ROOTFS}/etc/polkit-1/rules.d/49-infinity-live.rules" <<'POLKITEOF'
polkit.addRule(function(action, subject) {
    if ((subject.user == "live" || subject.isInGroup("sudo")) &&
        (action.id.indexOf("org.freedesktop.packagekit.") == 0 ||
         action.id.indexOf("org.freedesktop.flatpak.") == 0 ||
         action.id.indexOf("org.freedesktop.NetworkManager.") == 0)) {
        return polkit.Result.YES;
    }
});

// live has no password to answer auth_admin; installer deletes this file;
// helper still PAM-verifies old password once set.
polkit.addRule(function(action, subject) {
    if (subject.user == "live" &&
        action.id.indexOf("org.infinitylinux.account.") == 0) {
        return polkit.Result.YES;
    }
});
POLKITEOF
  # Permanent (kept by installer): internal/USB disks mount without a
  # password for live/plugdev/sudo. Note lowercase udisks2 action ids;
  # the old org.freedesktop.UDisks2. prefix never matched anything.
  cat > "${ROOTFS}/etc/polkit-1/rules.d/50-infinity-udisks-mount.rules" <<'MOUNTEOF'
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
MOUNTEOF
  mkdir -p "${ROOTFS}/etc/udisks2"
  cat > "${ROOTFS}/etc/udisks2/mount_options.conf" <<'UDISKSEOF'
[defaults]
ntfs_drivers=ntfs,ntfs3
ntfs:ntfs_defaults=uid=$UID,gid=$GID,windows_names
ntfs:ntfs_allow=uid=$UID,gid=$GID,umask,dmask,fmask,locale,norecover,ignore_case,windows_names,compression,nocompression,big_writes
ntfs:ntfs3_defaults=uid=$UID,gid=$GID,windows_names
ntfs:ntfs3_allow=uid=$UID,gid=$GID,umask,dmask,fmask,iocharset,discard,nodiscard,sparse,nosparse,hidden,nohidden,sys_immutable,nosys_immutable,showmeta,noshowmeta,prealloc,noprealloc,hide_dot_files,nohide_dot_files,windows_names,nocase,case
exfat_defaults=uid=$UID,gid=$GID,iocharset=utf8,errors=remount-ro
exfat_allow=uid=$UID,gid=$GID,umask,dmask,fmask,allow_utime,iocharset,errors,discard,keep_last_dots,sys_tz,time_offset,zero_size_dir,namecase,codepage
vfat_defaults=uid=$UID,gid=$GID,shortname=mixed,utf8=1,showexec,flush
vfat_allow=uid=$UID,gid=$GID,flush,utf8,shortname,umask,dmask,fmask,codepage,iocharset,usefree,showexec
UDISKSEOF

  # Default timezone files; Infinity Settings updates both.
  ln -sf /usr/share/zoneinfo/Etc/UTC "${ROOTFS}/etc/localtime"
  printf 'Etc/UTC\n' > "${ROOTFS}/etc/timezone"
  mkdir -p "${ROOTFS}/etc/infinity"
  printf 'camera=true\nmicrophone=true\nlocation=false\n' > "${ROOTFS}/etc/infinity/privacy.conf"
  # Passwordless sudo for the live user so `sudo apt update|upgrade|install`
  # works from Infinity Terminal and GNOME Software.
  mkdir -p "${ROOTFS}/etc/sudoers.d"
  printf 'live ALL=(ALL) NOPASSWD: ALL\n' > "${ROOTFS}/etc/sudoers.d/live"
  chmod 0440 "${ROOTFS}/etc/sudoers.d/live"

  # NetworkManager keyfile backend for Wi-Fi. The desktop runs as a local live
  # user with no polkit daemon, so polkit auth is disabled.
  mkdir -p "${ROOTFS}/etc/NetworkManager/conf.d" \
    "${ROOTFS}/etc/NetworkManager/system-connections" \
    "${ROOTFS}/var/lib/NetworkManager" "${ROOTFS}/run/NetworkManager"
  chmod 0700 "${ROOTFS}/etc/NetworkManager/system-connections"
  # rc-manager=file makes NetworkManager write /etc/resolv.conf itself after
  # every connect, so DNS works without systemd-resolved or resolvconf.
  cat > "${ROOTFS}/etc/NetworkManager/conf.d/90-infinity.conf" <<'NMEOF'
[main]
plugins=keyfile
auth-polkit=false
dhcp=internal
dns=default
rc-manager=file

[device]
wifi.scan-rand-mac-address=no
wifi.backend=wpa_supplicant

[keyfile]
unmanaged-devices=none
NMEOF
  # (All Infinity NM settings live in the conf.d drop-in above; the
  # package-owned NetworkManager.conf is never overwritten.)

  # Portal backend selection: XDG_CURRENT_DESKTOP=Infinity:labwc matches no
  # backend UseIn= list, so name them explicitly (gtk file chooser/open-uri,
  # wlr screenshot/screencast) or sandboxed apps lose those portals.
  mkdir -p "${ROOTFS}/etc/xdg/xdg-desktop-portal"
  cat > "${ROOTFS}/etc/xdg/xdg-desktop-portal/infinity-portals.conf" <<'PORTALEOF'
[preferred]
default=gtk;wlr
org.freedesktop.impl.portal.Screenshot=wlr
org.freedesktop.impl.portal.ScreenCast=wlr
org.freedesktop.impl.portal.RemoteDesktop=wlr
org.freedesktop.impl.portal.FileChooser=gtk
org.freedesktop.impl.portal.OpenURI=gtk
PORTALEOF
  # Belt-and-braces cache refresh after apt/dpkg installs (dpkg triggers
  # normally do this; the hook covers trigger-less manual installs).
  mkdir -p "${ROOTFS}/etc/apt/apt.conf.d"
  cat > "${ROOTFS}/etc/apt/apt.conf.d/99infinity-refresh" <<'APTEOF'
DPkg::Post-Invoke { "update-desktop-database /usr/share/applications >/dev/null 2>&1 || true; gtk-update-icon-cache -f -t /usr/share/icons/hicolor >/dev/null 2>&1 || true; update-mime-database /usr/share/mime >/dev/null 2>&1 || true"; };
APTEOF
  # Default browser (Brave) and default file manager (Infinity File Manager).
  mkdir -p "${home}/.config" "${ROOTFS}/etc/xdg"
  for mimeapps in "${home}/.config/mimeapps.list" "${ROOTFS}/etc/xdg/mimeapps.list"; do
    cat > "${mimeapps}" <<'MIMEEOF'
[Default Applications]
x-scheme-handler/http=brave-browser.desktop
x-scheme-handler/https=brave-browser.desktop
text/html=brave-browser.desktop
application/xhtml+xml=brave-browser.desktop
inode/directory=infinity-file-manager.desktop
x-scheme-handler/file=infinity-file-manager.desktop
text/plain=infinity-notepad.desktop
text/markdown=infinity-notepad.desktop
text/css=infinity-notepad.desktop
text/javascript=infinity-notepad.desktop
application/javascript=infinity-notepad.desktop
text/xml=infinity-notepad.desktop
application/xml=infinity-notepad.desktop
text/x-python=infinity-notepad.desktop
text/x-shellscript=infinity-notepad.desktop
application/x-shellscript=infinity-notepad.desktop
text/x-rust=infinity-notepad.desktop
text/x-csrc=infinity-notepad.desktop
text/x-chdr=infinity-notepad.desktop
text/x-c++src=infinity-notepad.desktop
text/x-java=infinity-notepad.desktop
text/x-go=infinity-notepad.desktop
text/x-ruby=infinity-notepad.desktop
text/x-perl=infinity-notepad.desktop
text/x-php=infinity-notepad.desktop
text/x-lua=infinity-notepad.desktop
text/yaml=infinity-notepad.desktop
application/x-yaml=infinity-notepad.desktop
text/csv=libreoffice-calc.desktop;infinity-notepad.desktop
application/json=infinity-notepad.desktop
application/toml=infinity-notepad.desktop
application/x-zerosize=infinity-notepad.desktop
image/png=org.gnome.eog.desktop;infinity-file-manager.desktop
image/jpeg=org.gnome.eog.desktop;infinity-file-manager.desktop
image/gif=org.gnome.eog.desktop;infinity-file-manager.desktop
image/webp=org.gnome.eog.desktop;infinity-file-manager.desktop
image/bmp=org.gnome.eog.desktop;infinity-file-manager.desktop
image/svg+xml=org.gnome.eog.desktop;infinity-file-manager.desktop
image/tiff=org.gnome.eog.desktop;infinity-file-manager.desktop
image/x-icon=org.gnome.eog.desktop;infinity-file-manager.desktop
application/pdf=org.gnome.Evince.desktop;brave-browser.desktop
audio/mpeg=mpv.desktop;vlc.desktop
audio/ogg=mpv.desktop;vlc.desktop
audio/wav=mpv.desktop;vlc.desktop
audio/flac=mpv.desktop;vlc.desktop
audio/mp4=mpv.desktop;vlc.desktop
audio/x-m4a=mpv.desktop;vlc.desktop
video/mp4=mpv.desktop;vlc.desktop
video/webm=mpv.desktop;vlc.desktop
video/x-matroska=mpv.desktop;vlc.desktop
video/quicktime=mpv.desktop;vlc.desktop
video/x-msvideo=mpv.desktop;vlc.desktop
application/zip=org.gnome.FileRoller.desktop;infinity-file-manager.desktop
application/x-tar=org.gnome.FileRoller.desktop;infinity-file-manager.desktop
application/gzip=org.gnome.FileRoller.desktop;infinity-file-manager.desktop
application/x-xz=org.gnome.FileRoller.desktop;infinity-file-manager.desktop
application/x-zstd=org.gnome.FileRoller.desktop;infinity-file-manager.desktop
application/x-7z-compressed=org.gnome.FileRoller.desktop;infinity-file-manager.desktop
application/x-rar=org.gnome.FileRoller.desktop;infinity-file-manager.desktop
application/vnd.oasis.opendocument.text=libreoffice-writer.desktop;infinity-notepad.desktop
application/msword=libreoffice-writer.desktop;infinity-notepad.desktop
application/vnd.openxmlformats-officedocument.wordprocessingml.document=libreoffice-writer.desktop;infinity-notepad.desktop
application/vnd.oasis.opendocument.spreadsheet=libreoffice-calc.desktop;infinity-notepad.desktop
application/vnd.ms-excel=libreoffice-calc.desktop;infinity-notepad.desktop
application/vnd.openxmlformats-officedocument.spreadsheetml.sheet=libreoffice-calc.desktop;infinity-notepad.desktop
application/vnd.oasis.opendocument.presentation=libreoffice-impress.desktop;infinity-notepad.desktop
application/vnd.ms-powerpoint=libreoffice-impress.desktop;infinity-notepad.desktop
application/vnd.openxmlformats-officedocument.presentationml.presentation=libreoffice-impress.desktop;infinity-notepad.desktop
[Added Associations]
text/plain=infinity-notepad.desktop;
application/x-zerosize=infinity-notepad.desktop;
text/html=brave-browser.desktop;
x-scheme-handler/http=brave-browser.desktop;
x-scheme-handler/https=brave-browser.desktop;
inode/directory=infinity-file-manager.desktop;
image/png=org.gnome.eog.desktop;
application/pdf=org.gnome.Evince.desktop;
video/mp4=mpv.desktop;
application/zip=org.gnome.FileRoller.desktop;
MIMEEOF
  done
  # labwc runs autostart with WAYLAND_DISPLAY set, so GUI apps start only
  # once the compositor is really up.
  cat > "${home}/.config/labwc/autostart" <<'EOF'
# Native Rust desktop: the background (wallpaper, shortcuts) is an
# always-on-bottom window. The taskbar (`infinity-panel`) is started and
# supervised by `/usr/bin/infinity-session` (panel watchdog) once the
# compositor Wayland socket exists. One instance each: a compositor restart
# must not stack two.
if ! pgrep -x infinity-desktop >/dev/null 2>&1; then
  infinity-desktop >>/tmp/infinity-desktop.log 2>&1 < /dev/null &
fi
# Clipboard history daemon (Win+V manager reads its store).
if ! pgrep -f 'infinity-clipboard --daemon' >/dev/null 2>&1; then
  infinity-clipboard --daemon >>/tmp/infinity-clipboard.log 2>&1 < /dev/null &
fi
# AppImage entries + XDG autostart watcher.
if ! pgrep -f 'infinity-appwatch' >/dev/null 2>&1; then
  infinity-appwatch >>/tmp/infinity-appwatch.log 2>&1 < /dev/null &
fi
EOF
  chmod 0755 "${home}/.config/labwc/autostart"

  # The desktop cannot start without the XKB keymap data.
  [ -d "${ROOTFS}/usr/share/X11/xkb/rules" ] ||
    die "xkb keymap data missing from the rootfs (/usr/share/X11/xkb); install xkb-data"
  chown -R 1000:1000 "${home}" 2>/dev/null || true

  mkdir -p "${ROOTFS}/usr/share/wayland-sessions" "${ROOTFS}/usr/share/applications"
  cat > "${ROOTFS}/usr/share/wayland-sessions/infinity.desktop" <<'EOF'
[Desktop Entry]
Name=Infinity OS
Comment=Infinity OS desktop session
Exec=/usr/bin/infinity-session
Type=Application
EOF
  write_desktop_entry "Infinity Terminal" "Integrated multi-tab terminal" "infinity-terminal" "infinity-terminal"
  write_desktop_entry "Infinity File Manager" "File manager" "infinity-file-manager %U" "infinity-file-manager"
  # Do not clobber apt Brave's entry (MimeType/StartupWMClass); only write
  # a fallback if the package entry is somehow absent.
  if [ ! -f "${ROOTFS}/usr/share/applications/brave-browser.desktop" ]; then
    write_desktop_entry "Brave Browser" "Web browser" "brave-browser %U" "brave-browser"
  fi
  grep -q '^MimeType=' "${ROOTFS}/usr/share/applications/brave-browser.desktop" ||
    printf 'MimeType=text/html;application/xhtml+xml;x-scheme-handler/http;x-scheme-handler/https;\nStartupWMClass=brave-browser\n' \
      >> "${ROOTFS}/usr/share/applications/brave-browser.desktop"
  # Calamares' own "Install System" entry must not duplicate Install Infinity OS.
  for f in calamares.desktop calamares-launcher.desktop; do
    p="${ROOTFS}/usr/share/applications/$f"
    [ -f "$p" ] && ! grep -q '^NoDisplay=' "$p" && printf 'NoDisplay=true\n' >> "$p"
  done
  write_desktop_entry "Infinity Task Manager" "Task manager and performance monitor" "infinity-task-manager" "infinity-task-manager"
  write_desktop_entry "Settings" "System, display, network and privacy settings" "infinity-settings" "infinity-settings"
  write_desktop_entry "Clipboard" "Clipboard history, images and files (Win+V)" "infinity-clipboard" "infinity-clipboard"
  write_desktop_entry "Passwords" "Encrypted password vault and generator (Win+Shift+P)" "infinity-passwords" "infinity-passwords"
  write_desktop_entry "Install Infinity OS" "Install Infinity OS to a disk (partitions, user, password, sudo)" "/usr/bin/infinity-install-gui" "infinity-installer"
  mkdir -p "${ROOTFS}/usr/share/icons/hicolor/scalable/apps"
  cat > "${ROOTFS}/usr/share/icons/hicolor/scalable/apps/infinity-installer.svg" <<'SVGEOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256">
  <rect x="12" y="12" width="232" height="232" rx="52" fill="#08331b" stroke="#4dff7c" stroke-width="8"/>
  <g stroke="#4dff7c" stroke-width="16" stroke-linecap="round" fill="none">
    <path d="M128 52 v96"/>
    <path d="M90 116 l38 38 38-38"/>
    <path d="M64 176 h128"/>
    <path d="M64 176 v24 h128 v-24"/>
  </g>
</svg>
SVGEOF
  cat > "${ROOTFS}/usr/share/icons/hicolor/scalable/apps/infinity-clipboard.svg" <<'SVGEOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256">
  <rect x="12" y="12" width="232" height="232" rx="52" fill="#08331b" stroke="#4dff7c" stroke-width="8"/>
  <g stroke="#4dff7c" stroke-width="14" stroke-linecap="round" fill="none">
    <rect x="72" y="56" width="112" height="152" rx="16"/>
    <rect x="104" y="40" width="48" height="32" rx="10" fill="#08331b"/>
    <path d="M96 112 h64 M96 144 h64 M96 176 h40"/>
  </g>
</svg>
SVGEOF
  cat > "${ROOTFS}/usr/share/icons/hicolor/scalable/apps/infinity-passwords.svg" <<'SVGEOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256">
  <rect x="12" y="12" width="232" height="232" rx="52" fill="#08331b" stroke="#4dff7c" stroke-width="8"/>
  <g stroke="#4dff7c" stroke-width="16" stroke-linecap="round" fill="none">
    <circle cx="96" cy="128" r="44"/>
    <path d="M128 96 L208 32"/>
    <path d="M176 56 l24 24 M196 40 l20 20"/>
  </g>
</svg>
SVGEOF
  cat > "${ROOTFS}/usr/share/icons/hicolor/scalable/apps/infinity-screenshot.svg" <<'SVGEOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256">
  <rect x="12" y="12" width="232" height="232" rx="52" fill="#08331b" stroke="#4dff7c" stroke-width="8"/>
  <g stroke="#4dff7c" stroke-width="14" stroke-linecap="round" fill="none">
    <rect x="48" y="80" width="160" height="112" rx="18"/>
    <path d="M96 80 l16-24 h32 l16 24"/>
    <circle cx="128" cy="136" r="30"/>
  </g>
</svg>
SVGEOF
  # Icon loader is PNG-only: rasterize when a rasterizer is on the build
  # host (SVG still covers GTK/labwc; vector glyphs cover Start otherwise).
  for icon in infinity-installer infinity-clipboard infinity-passwords infinity-screenshot; do
    svg="${ROOTFS}/usr/share/icons/hicolor/scalable/apps/${icon}.svg"
    [ -f "$svg" ] || continue
    for size in 48 64 128 256; do
      mkdir -p "${ROOTFS}/usr/share/icons/hicolor/${size}x${size}/apps"
      png="${ROOTFS}/usr/share/icons/hicolor/${size}x${size}/apps/${icon}.png"
      if command -v rsvg-convert >/dev/null 2>&1; then
        rsvg-convert -w "$size" -h "$size" "$svg" -o "$png" || true
      elif command -v inkscape >/dev/null 2>&1; then
        inkscape --export-type=png --export-filename="$png" -w "$size" -h "$size" "$svg" || true
      fi
    done
  done
  sed -i 's/^Categories=.*/Categories=System;Settings;/' \
    "${ROOTFS}/usr/share/applications/infinity-installer.desktop"
  # GNOME Software (Ubuntu's Software center) is installed by APT and ships its
  # own desktop entry (org.gnome.Software.desktop). No Infinity Store entry.
  write_desktop_entry "Screenshot" "Capture the screen" "infinity-screenshot" "infinity-screenshot"
  sed -i 's/^Categories=.*/Categories=System;Monitor;/' \
    "${ROOTFS}/usr/share/applications/infinity-task-manager.desktop"
  sed -i 's/^Categories=.*/Categories=Settings;System;/' \
    "${ROOTFS}/usr/share/applications/infinity-settings.desktop"
  sed -i 's/^Categories=.*/Categories=Utility;Graphics;/' \
    "${ROOTFS}/usr/share/applications/infinity-screenshot.desktop"
  sed -i 's/^Categories=.*/Categories=System;TerminalEmulator;/' \
    "${ROOTFS}/usr/share/applications/infinity-terminal.desktop"
  printf 'StartupWMClass=infinity-terminal\nKeywords=terminal;shell;console;prompt;\n' >> \
    "${ROOTFS}/usr/share/applications/infinity-terminal.desktop"
  cat >> "${ROOTFS}/usr/share/applications/infinity-file-manager.desktop" <<'EOF'
MimeType=inode/directory;x-scheme-handler/file;
Categories=System;FileTools;FileManager;
EOF
  sed -i 's/^Categories=.*/Categories=Network;WebBrowser;/' \
    "${ROOTFS}/usr/share/applications/brave-browser.desktop"
  # Final caches after every entry above is written, so mimeinfo.cache
  # claims match the defaults in mimeapps.list.
  update-desktop-database "${ROOTFS}/usr/share/applications" >/dev/null 2>&1 || true
  [ -x /usr/bin/gtk-update-icon-cache ] &&
    gtk-update-icon-cache -f -t "${ROOTFS}/usr/share/icons/hicolor" >/dev/null 2>&1 || true
}

write_desktop_entry() {
  cat > "${ROOTFS}/usr/share/applications/$4.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=$1
Comment=$2
Exec=$3
Icon=$4
Terminal=false
Categories=System;Utility;
EOF
}

# Zorin OS GTK themes and icon packs fetched by fetch-upstream-apps.sh.
install_zorin_themes() {
  local themes="${APPS_DIR}/zorin-desktop-themes" icons="${APPS_DIR}/zorin-icon-themes"
  if [ -d "${themes}" ]; then
    log "installing Zorin OS themes into /usr/share/themes"
    mkdir -p "${ROOTFS}/usr/share/themes"
    for d in "${themes}"/Zorin*; do
      [ -d "${d}" ] || continue
      cp -a "${d}" "${ROOTFS}/usr/share/themes/" 2>/dev/null || true
    done
  else
    warn "Zorin desktop themes not found in ${APPS_DIR}"
  fi
  if [ -d "${icons}" ]; then
    log "installing Zorin OS icon packs into /usr/share/icons"
    mkdir -p "${ROOTFS}/usr/share/icons"
    for d in "${icons}"/Zorin*; do
      [ -d "${d}" ] || continue
      cp -a "${d}" "${ROOTFS}/usr/share/icons/" 2>/dev/null || true
    done
  else
    warn "Zorin icon themes not found in ${APPS_DIR}"
  fi
}

install_apps() {
  log "installing the Infinity OS userland"
  local bin="${RUST_DIR}/target/release"
  install_zorin_themes
  rm -f "${ROOTFS}/sbin/init"
  install_binary "${bin}/infinity-init" "/sbin/init"
  install_binary "${bin}/udev-rs" "/sbin/udev-rs"
  # Native Rust desktop shell (egui/eframe): wallpaper, taskbar, Start menu,
  # Wi-Fi panel and the integrated Infinity Terminal.
  install_binary "${bin}/infinity-desktop" "/usr/bin/infinity-desktop"
  # Always-on-top taskbar and popup windows (Start menu, quick settings,
  # network panel, window menu, toast, This PC disk list).
  install_binary "${bin}/infinity-panel" "/usr/bin/infinity-panel"
  # D-Bus notification daemon (org.freedesktop.Notifications) that forwards
  # notifications to the panel toast and quick settings history.
  install_binary "${bin}/infinity-notify" "/usr/bin/infinity-notify"
  # Wayland session lock screen (ext-session-lock-v1 + PAM via libpam0g).
  install_binary "${bin}/infinity-lock" "/usr/bin/infinity-lock"
  # Real compositor-managed terminal window (snap, maximize, Alt+Tab).
  install_binary "${bin}/infinity-terminal" "/usr/bin/infinity-terminal"
  install_binary "${bin}/infinity-settings" "/usr/bin/infinity-settings"
  # Clipboard manager (Win+V, history daemon) and encrypted password vault.
  install_binary "${bin}/infinity-clipboard" "/usr/bin/infinity-clipboard"
  install_binary "${bin}/infinity-passwords" "/usr/bin/infinity-passwords"
  # Power and idle daemon: battery warnings, lid policy, idle timers.
  install_binary "${bin}/infinity-powerd" "/usr/bin/infinity-powerd"
  # PolicyKit authentication agent: Infinity auth dialog for polkitd.
  install_binary "${bin}/infinity-polkit-agent" "/usr/bin/infinity-polkit-agent"
  # Account helper (0755 default, NOT setuid; pkexec elevates).
  install_binary "${bin}/infinity-account-helper" "/usr/bin/infinity-account-helper"
  mkdir -p "${ROOTFS}/usr/share/polkit-1/actions"
  install -Dm0644 "${RUST_DIR}/desktop/org.infinitylinux.account.policy" \
    "${ROOTFS}/usr/share/polkit-1/actions/org.infinitylinux.account.policy"
  # polkitd 127+ can use a systemd socket for its PAM helper; this session has
  # no systemd, so the helper must be setuid root for the agent to authenticate
  # users. The path differs between polkitd builds; fix every one present.
  for helper in /usr/lib/polkit-1/polkit-agent-helper-1 \
                /usr/lib/policykit-1/polkit-agent-helper-1 \
                /usr/libexec/polkit-agent-helper-1; do
    if [ -f "${ROOTFS}${helper}" ]; then
      chroot "${ROOTFS}" chown root:root "$helper" 2>/dev/null || true
      chmod 4755 "${ROOTFS}${helper}"
    fi
  done
  # Setuid power helper: the desktop user has no systemd/logind to power off.
  install_binary "${bin}/infinity-power" "/usr/bin/infinity-power"
  # Only the sudo group may run it. chown clears setuid, so chmod comes last.
  chroot "${ROOTFS}" chown root:sudo /usr/bin/infinity-power
  chmod 4750 "${ROOTFS}/usr/bin/infinity-power"

  # The shell loads the original system icons at runtime (Brave, GNOME
  # Software, Infinity File Manager, Infinity Task Manager). The PNG files
  # compiled into the binary are only a fallback: do not install them under
  # the real icon names, or they hide the original artwork (for example the
  # Brave lion). Only the Notepad and Terminal icons are installed for other apps/themes.
  install -Dm0644 "${RUST_DIR}/crates/infinity-desktop/assets/notepad.png" \
    "${ROOTFS}/usr/share/icons/hicolor/512x512/apps/infinity-notepad.png"
  # New icon artwork ships as base64 text (UTF-8-only snapshot push);
  # decode it so hicolor gets the exact PNG the shell embeds via build.rs.
  if [ -f "${RUST_DIR}/crates/infinity-desktop/assets/infinity-terminal.png.b64" ] && command -v base64 >/dev/null 2>&1; then
    mkdir -p "${ROOTFS}/usr/share/icons/hicolor/256x256/apps"
    base64 -d "${RUST_DIR}/crates/infinity-desktop/assets/infinity-terminal.png.b64" \
      > "${ROOTFS}/usr/share/icons/hicolor/256x256/apps/infinity-terminal.png"
    chmod 0644 "${ROOTFS}/usr/share/icons/hicolor/256x256/apps/infinity-terminal.png"
  else
    install -Dm0644 "${RUST_DIR}/crates/infinity-desktop/assets/infinity-terminal.png" \
      "${ROOTFS}/usr/share/icons/hicolor/256x256/apps/infinity-terminal.png"
  fi

  # Infinity Terminal icon throughout the OS: scalable SVG plus raster PNGs at
  # every standard size, under both its own name and the generic freedesktop
  # "utilities-terminal" name (Infinity Terminal is the system terminal, so
  # File Manager / Settings / GTK apps that look up the generic name show the
  # real terminal icon). Desktop/taskbar/Start use the bundled PNG; the labwc
  # titlebar and Alt+Tab resolve app_id infinity-terminal through hicolor.
  mkdir -p "${ROOTFS}/usr/share/icons/hicolor/scalable/apps"
  cat > "${ROOTFS}/usr/share/icons/hicolor/scalable/apps/infinity-terminal.svg" <<'SVGEOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256">
  <defs>
    <clipPath id="rounded-clip">
      <rect x="14" y="14" width="228" height="228" rx="48"/>
    </clipPath>
    <linearGradient id="bg-gradient" x1="0%" y1="0%" x2="100%" y2="100%">
      <stop offset="0%" stop-color="#18202f"/>
      <stop offset="100%" stop-color="#0b0f16"/>
    </linearGradient>
  </defs>
  <rect x="14" y="14" width="228" height="228" rx="48" fill="url(#bg-gradient)" stroke="#33415c" stroke-width="3"/>
  <polyline points="58,104 112,146 58,188" stroke="#4dff88" stroke-width="24" fill="none" stroke-linecap="round" stroke-linejoin="round"/>
  <rect x="132" y="176" width="66" height="22" rx="11" fill="#4dff88"/>
</svg>
SVGEOF
  chmod 0644 "${ROOTFS}/usr/share/icons/hicolor/scalable/apps/infinity-terminal.svg"
  ln -sf "infinity-terminal.svg" \
    "${ROOTFS}/usr/share/icons/hicolor/scalable/apps/utilities-terminal.svg"
  for size in 16 24 32 48 64 96 128 256; do
    mkdir -p "${ROOTFS}/usr/share/icons/hicolor/${size}x${size}/apps"
    svg_path="${ROOTFS}/usr/share/icons/hicolor/scalable/apps/infinity-terminal.svg"
    png_path="${ROOTFS}/usr/share/icons/hicolor/${size}x${size}/apps/infinity-terminal.png"
    if command -v rsvg-convert >/dev/null 2>&1; then
      rsvg-convert -w "$size" -h "$size" "$svg_path" -o "$png_path" || true
    elif command -v inkscape >/dev/null 2>&1; then
      inkscape --export-type=png --export-filename="$png_path" -w "$size" -h "$size" "$svg_path" || true
    elif command -v convert >/dev/null 2>&1; then
      convert -background none -resize "${size}x${size}" "$svg_path" "$png_path" || true
    elif command -v python3 >/dev/null 2>&1 && python3 -c "import PIL" >/dev/null 2>&1; then
      # No SVG rasterizer on the build host: resize the bundled 256px PNG
      # (same artwork) so every hicolor size still gets a real PNG.
      python3 -c "import sys, PIL.Image; img = PIL.Image.open('${ROOTFS}/usr/share/icons/hicolor/256x256/apps/infinity-terminal.png'); img.resize((int(sys.argv[1]), int(sys.argv[1])), PIL.Image.LANCZOS).save(sys.argv[2])" "$size" "$png_path" || true
    fi
    if [ -s "$png_path" ]; then
      chmod 0644 "$png_path"
      ln -sf "infinity-terminal.png" \
        "${ROOTFS}/usr/share/icons/hicolor/${size}x${size}/apps/utilities-terminal.png"
    fi
  done
  # 256px generic alias even when no rasterizer was available at build time
  # (the decoded bundled PNG above is the same artwork).
  if [ -s "${ROOTFS}/usr/share/icons/hicolor/256x256/apps/infinity-terminal.png" ]; then
    ln -sf "infinity-terminal.png" \
      "${ROOTFS}/usr/share/icons/hicolor/256x256/apps/utilities-terminal.png"
  fi

  # Built-in desktop wallpapers (Settings -> Personalization and the desktop
  # right-click menu switch between them live).
  if [ -d "${RUST_DIR}/crates/infinity-desktop/assets/wallpapers" ]; then
    mkdir -p "${ROOTFS}/usr/share/backgrounds/infinity"
    cp -a "${RUST_DIR}/crates/infinity-desktop/assets/wallpapers/." \
      "${ROOTFS}/usr/share/backgrounds/infinity/"
    chmod 0644 "${ROOTFS}/usr/share/backgrounds/infinity/"*.png 2>/dev/null || true
  fi
  if [ -x /usr/bin/gtk-update-icon-cache ]; then
    gtk-update-icon-cache -f -t "${ROOTFS}/usr/share/icons/hicolor" >/dev/null 2>&1 || true
  fi

  # Screenshot (grim on Wayland), internet time sync and Wi-Fi diagnostics.
  install -Dm0755 "${RUST_DIR}/desktop/infinity-screenshot.sh" \
    "${ROOTFS}/usr/bin/infinity-screenshot"
  install -Dm0755 "${RUST_DIR}/desktop/infinity-appwatch.sh" \
    "${ROOTFS}/usr/bin/infinity-appwatch"
  install -Dm0755 "${RUST_DIR}/desktop/time-sync.sh" \
    "${ROOTFS}/usr/lib/infinity/time-sync"
  install -Dm0755 "${RUST_DIR}/desktop/infinity-wifi-report.sh" \
    "${ROOTFS}/usr/bin/infinity-wifi-report"
  install -Dm0755 "${RUST_DIR}/desktop/infinity-session.sh" "${ROOTFS}/usr/bin/infinity-session"
  # Install boot splash script and initramfs-tools hooks to system and share (for installer)
  install -Dm0755 "${RUST_DIR}/boot/infinity-splash.sh" "${ROOTFS}/usr/bin/infinity-splash"
  install_boot_splash_assets
  install -Dm0755 "${RUST_DIR}/boot/initramfs-tools/hooks/infinity-splash" "${ROOTFS}/etc/initramfs-tools/hooks/infinity-splash"
  install -Dm0755 "${RUST_DIR}/boot/initramfs-tools/hooks/infinity-splash" "${ROOTFS}/usr/share/infinity/initramfs-tools/hooks/infinity-splash"
  install -Dm0755 "${RUST_DIR}/boot/initramfs-tools/scripts/init-top/infinity-splash" "${ROOTFS}/etc/initramfs-tools/scripts/init-top/infinity-splash"
  install -Dm0755 "${RUST_DIR}/boot/initramfs-tools/scripts/init-top/infinity-splash" "${ROOTFS}/usr/share/infinity/initramfs-tools/scripts/init-top/infinity-splash"
  install -Dm0755 "${RUST_DIR}/boot/initramfs-tools/scripts/init-bottom/infinity-splash" "${ROOTFS}/etc/initramfs-tools/scripts/init-bottom/infinity-splash"
  install -Dm0755 "${RUST_DIR}/boot/initramfs-tools/scripts/init-bottom/infinity-splash" "${ROOTFS}/usr/share/infinity/initramfs-tools/scripts/init-bottom/infinity-splash"
  install -Dm0755 "${RUST_DIR}/desktop/infinity-session-gate.sh" \
    "${ROOTFS}/usr/bin/infinity-session-gate"
  # Disk installer (TUI, started from the desktop icon inside Infinity Terminal).
  install -Dm0755 "${RUST_DIR}/desktop/infinity-install.sh" "${ROOTFS}/usr/bin/infinity-install"
  # GUI launcher + target setup script (Calamares shellprocess runs infinity-setup in chroot).
  install -Dm0755 "${RUST_DIR}/desktop/infinity-install-gui.sh" "${ROOTFS}/usr/bin/infinity-install-gui"
  install -Dm0755 "${RUST_DIR}/desktop/infinity-setup.sh" "${ROOTFS}/usr/lib/infinity/infinity-setup"

  # Infinity Notepad — Rust/iced GUI text editor built from source; the
  # launcher execs it directly (no terminal, no Helix runtime).
  local np="${APPS_DIR}/infinity-notepad"
  if [ -x "${np}/infinity-notepad" ]; then
    log "including Infinity Notepad ($(cat "${np}/version" 2>/dev/null || echo unknown))"
    rm -rf "${ROOTFS}/opt/infinity-notepad"
    mkdir -p "${ROOTFS}/opt/infinity-notepad"
    install_binary "${np}/infinity-notepad" "/opt/infinity-notepad/infinity-notepad"
    if [ -d "${np}/runtime" ]; then
      cp -a "${np}/runtime" "${ROOTFS}/opt/infinity-notepad/runtime"
    fi
    printf '%s\n' "$(cat "${np}/version" 2>/dev/null || echo '')" > "${ROOTFS}/opt/infinity-notepad/version"
    cat > "${ROOTFS}/usr/bin/infinity-notepad" <<'EOF'
#!/bin/sh
exec /opt/infinity-notepad/infinity-notepad "$@"
EOF
    chmod 0755 "${ROOTFS}/usr/bin/infinity-notepad"
    chown -R 1000:1000 "${ROOTFS}/opt/infinity-notepad" 2>/dev/null || true

    # Register Infinity Notepad as the default handler for text files.
    cat > "${ROOTFS}/usr/share/applications/infinity-notepad.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Infinity Notepad
GenericName=Text Editor
Comment=Lightweight text and code editor for Infinity OS
Exec=infinity-notepad %F
Icon=infinity-notepad
Terminal=false
Categories=Utility;TextEditor;Development;
Keywords=editor;text;code;notepad;infinity;
MimeType=text/plain;text/markdown;text/css;text/xml;text/javascript;text/x-csrc;text/x-chdr;text/x-c++src;text/x-c++hdr;text/x-java;text/x-python;text/x-rust;text/x-go;text/x-shellscript;text/x-makefile;text/x-ruby;text/x-perl;text/x-php;text/x-lua;text/x-yaml;application/json;application/xml;application/javascript;application/x-yaml;application/toml;application/x-shellscript;
StartupWMClass=infinity-notepad
StartupNotify=true
EOF
    update-desktop-database "${ROOTFS}/usr/share/applications" >/dev/null 2>&1 || true
  else
    die "Infinity Notepad not found in ${APPS_DIR} (run rust-os/scripts/fetch-upstream-apps.sh)"
  fi

  # Infinity File Manager (upstream Rust + GTK3 app, built by fetch script).
  local fm="${APPS_DIR}/infinity-file-manager"
  if [ -x "${fm}/infinity-file-manager" ]; then
    log "including Infinity File Manager"
    install_binary "${fm}/infinity-file-manager" "/usr/lib/infinity/infinity-file-manager"
    cat > "${ROOTFS}/usr/bin/infinity-file-manager" <<'EOF'
#!/bin/sh
exec /usr/lib/infinity/infinity-file-manager "$@"
EOF
    chmod 0755 "${ROOTFS}/usr/bin/infinity-file-manager"
    # D-Bus file manager service (opening a folder through org.freedesktop.FileManager1).
    mkdir -p "${ROOTFS}/usr/share/dbus-1/services"
    cat > "${ROOTFS}/usr/share/dbus-1/services/org.infinityos.FileManager1.service" <<'EOF'
[D-BUS Service]
Name=org.freedesktop.FileManager1
Exec=/usr/bin/infinity-file-manager --service
EOF
    if [ -f "${fm}/infinity-file-manager.svg" ]; then
      install -Dm0644 "${fm}/infinity-file-manager.svg" \
        "${ROOTFS}/usr/share/icons/hicolor/scalable/apps/infinity-file-manager.svg"
    fi
    if [ -f "${fm}/icon.png" ]; then
      install -Dm0644 "${fm}/icon.png" \
        "${ROOTFS}/usr/share/icons/hicolor/256x256/apps/infinity-file-manager.png"
    fi
    # The desktop shell's icon loader only supports raster PNG icons from the
    # hicolor theme (it does not rasterize SVGs at runtime), so pre-render the
    # file manager SVG into the standard PNG sizes. If rasterization is not
    # possible, the shell falls back to its bundled icon at runtime.
    local bundled_files="${RUST_DIR}/crates/infinity-desktop/assets/files.png"
    if [ -f "${bundled_files}.b64" ] && command -v base64 >/dev/null 2>&1; then
      local decoded_files
      decoded_files="$(mktemp)"
      if base64 -d "${bundled_files}.b64" > "${decoded_files}"; then
        bundled_files="${decoded_files}"
      else
        rm -f "${decoded_files}"
        warn "could not decode bundled shining-blue files.png.b64; using bundled PNG"
      fi
    fi
    if [ -f "${bundled_files}" ]; then
      mkdir -p "${ROOTFS}/usr/share/icons/hicolor/512x512/apps"
      install -Dm0644 "${bundled_files}" \
        "${ROOTFS}/usr/share/icons/hicolor/512x512/apps/infinity-file-manager.png"
    fi
    local fm_svg="${ROOTFS}/usr/share/icons/hicolor/scalable/apps/infinity-file-manager.svg"
    if [ -f "${fm_svg}" ]; then
      if command -v rsvg-convert >/dev/null 2>&1; then
        local size png tmp
        for size in 512 256; do
          mkdir -p "${ROOTFS}/usr/share/icons/hicolor/${size}x${size}/apps"
          png="${ROOTFS}/usr/share/icons/hicolor/${size}x${size}/apps/infinity-file-manager.png"
          tmp="${png}.tmp"
          if rsvg-convert -w "${size}" -h "${size}" -o "${tmp}" "${fm_svg}"; then
            install -Dm0644 "${tmp}" "${png}" || warn "could not install ${png}"
          else
            warn "rsvg-convert failed for ${size}x${size}; infinity-file-manager PNG not generated (shell will fall back)"
          fi
          rm -f "${tmp}"
        done
        if command -v gtk-update-icon-cache >/dev/null 2>&1; then
          gtk-update-icon-cache -f -t "${ROOTFS}/usr/share/icons/hicolor" >/dev/null 2>&1 || true
        fi
      else
        if [ -f "${bundled_files}" ]; then
          for size in 512 256; do
            mkdir -p "${ROOTFS}/usr/share/icons/hicolor/${size}x${size}/apps"
            install -Dm0644 "${bundled_files}" \
              "${ROOTFS}/usr/share/icons/hicolor/${size}x${size}/apps/infinity-file-manager.png"
          done
          log "rsvg-convert not installed; bundled shining-blue installed"
        else
          warn "rsvg-convert not installed; infinity-file-manager SVG not rasterized to PNGs (desktop shell will fall back to its bundled icon)"
        fi
      fi
    fi
    # System install from the full checkout: installs the icon font to
    # /usr/share/fonts/truetype/infinity-file-manager/ (needs coreutils
    # base64 at build time; exec bit may be lost, so run via bash).
    local fm_src="${APPS_DIR}/src/infinity-file-manager"
    if [ -f "${fm_src}/install.sh" ] && [ -x "${fm_src}/rs/target/release/infinity-file-manager" ]; then
      command -v base64 >/dev/null 2>&1 || die "coreutils base64 is required to install the File Manager icon font"
      DESTDIR="${ROOTFS}" bash "${fm_src}/install.sh" --system ||
        die "Infinity File Manager install.sh --system failed"
      # Restore the Infinity wrapper/desktop entry names the shell expects.
      cat > "${ROOTFS}/usr/bin/infinity-file-manager" <<'EOF'
#!/bin/sh
exec /usr/lib/infinity/infinity-file-manager "$@"
EOF
      chmod 0755 "${ROOTFS}/usr/bin/infinity-file-manager"
    elif [ -f "${fm}/InfinityFileIcons.ttf.b64" ] && command -v base64 >/dev/null 2>&1; then
      mkdir -p "${ROOTFS}/usr/share/fonts/truetype/infinity-file-manager"
      base64 -d "${fm}/InfinityFileIcons.ttf.b64" > \
        "${ROOTFS}/usr/share/fonts/truetype/infinity-file-manager/InfinityFileIcons.ttf" ||
        die "decoding InfinityFileIcons.ttf failed"
      chmod 0644 "${ROOTFS}/usr/share/fonts/truetype/infinity-file-manager/InfinityFileIcons.ttf"
    else
      die "Infinity File Manager checkout/font missing; cannot install icon font"
    fi
  else
    die "Infinity File Manager not found in ${APPS_DIR} (run rust-os/scripts/fetch-upstream-apps.sh)"
  fi

  # Brave Browser: installed via apt inside the rootfs (not extracted), so
  # dpkg registers brave-browser + brave-keyring and the installed system
  # updates Brave from the Brave stable apt repo with apt update/upgrade,
  # like Ubuntu packages. The fetch script supplies the archive keyring and
  # a presence check; apt resolves the real dependencies in the rootfs.
  local brave="${APPS_DIR}/brave"
  local brave_keyring="${brave}/brave-browser-archive-keyring.gpg"
  if [ -x "${brave}/opt/brave.com/brave/brave" ] && [ -s "${brave_keyring}" ]; then
    log "installing Brave Browser via apt (Brave stable repo)"
    install -Dm0644 "${brave_keyring}" \
      "${ROOTFS}/usr/share/keyrings/brave-browser-archive-keyring.gpg"
    mkdir -p "${ROOTFS}/etc/apt/sources.list.d"
    cat > "${ROOTFS}/etc/apt/sources.list.d/brave-browser-release.list" <<'EOF'
deb [signed-by=/usr/share/keyrings/brave-browser-archive-keyring.gpg arch=amd64] https://brave-browser-apt-release.s3.brave.com/ stable main
EOF
    chmod 0644 "${ROOTFS}/etc/apt/sources.list.d/brave-browser-release.list"
    # No service starts inside the build chroot.
    printf '#!/bin/sh\nexit 101\n' > "${ROOTFS}/usr/sbin/policy-rc.d"
    chmod 0755 "${ROOTFS}/usr/sbin/policy-rc.d"
    if ! chroot "${ROOTFS}" env DEBIAN_FRONTEND=noninteractive apt-get update -qq; then
      rm -f "${ROOTFS}/usr/sbin/policy-rc.d"
      die "apt-get update failed adding the Brave stable repo"
    fi
    if ! chroot "${ROOTFS}" env DEBIAN_FRONTEND=noninteractive \
        apt-get install -y --no-install-recommends brave-browser; then
      rm -f "${ROOTFS}/usr/sbin/policy-rc.d"
      die "apt-get install brave-browser failed in the rootfs"
    fi
    rm -f "${ROOTFS}/usr/sbin/policy-rc.d"
    chroot "${ROOTFS}" apt-get clean || true
    local brave_pkg
    for brave_pkg in brave-browser brave-keyring; do
      chroot "${ROOTFS}" dpkg-query -W -f='${Status}' "${brave_pkg}" 2>/dev/null |
        grep -q 'install ok installed' ||
        die "${brave_pkg} is not dpkg-registered in the rootfs; apt updates would not work"
    done
    log "Brave Browser $(chroot "${ROOTFS}" dpkg-query -W -f='${Version}' brave-browser 2>/dev/null) installed via apt"
    # Chromium's setuid sandbox helper keeps web content isolated.
    [ -f "${ROOTFS}/opt/brave.com/brave/chrome-sandbox" ] ||
      die "Brave chrome-sandbox helper is missing; refusing to ship an unsandboxed browser"
    chown root:root "${ROOTFS}/opt/brave.com/brave/chrome-sandbox"
    chmod 4755 "${ROOTFS}/opt/brave.com/brave/chrome-sandbox"
    # Managed policy: Brave frame colour matches the Infinity titlebar.
    mkdir -p "${ROOTFS}/etc/brave/policies/managed"
    cat > "${ROOTFS}/etc/brave/policies/managed/infinity-dark.json" <<'POLEOF'
{
  "BrowserThemeColor": "#181B24"
}
POLEOF
    # Theme wrapper in /usr/local/bin (session PATH puts it first): the
    # brave-browser package owns /usr/bin/brave-browser, and apt upgrades
    # must never fight or overwrite our wrapper.
    mkdir -p "${ROOTFS}/usr/local/bin"
    cat > "${ROOTFS}/usr/local/bin/brave-browser" <<'EOF'
#!/bin/sh
# The sandbox stays on (setuid chrome-sandbox helper). Unless the user picked
# the light OS theme, force Brave's own tab/title strip dark so it never shows
# as a white strip under the dark labwc titlebar (applies at process start,
# including for an existing light Brave profile).
THEME_MODE=$(grep '^theme_mode=' "${HOME:-/root}/.config/infinity-desktop/settings.conf" 2>/dev/null | cut -d'=' -f2)
BRAVE_ARGS=""
if [ "$THEME_MODE" != "light" ]; then
    BRAVE_ARGS="--force-dark-mode"
fi
exec /opt/brave.com/brave/brave --no-first-run --password-store=basic $BRAVE_ARGS "$@"
EOF
    chmod 0755 "${ROOTFS}/usr/local/bin/brave-browser"
  else
    warn "Brave Browser or its archive keyring not found in ${APPS_DIR} (run rust-os/scripts/fetch-upstream-apps.sh); no Brave apt source left behind"
  fi

  # Infinity Task Manager (upstream GTK4 + Rust app, built from source by the
  # fetch script into APPS_DIR/infinity-task-manager/usr).
  local itm="${APPS_DIR}/infinity-task-manager"
  if [ -x "${itm}/usr/bin/infinity-task-manager" ]; then
    log "including Infinity Task Manager"
    # Upstream install tree: binary, gresource (pkgdatadir), GSettings schema,
    # icons and translations.
    cp -a "${itm}/usr/." "${ROOTFS}/usr/"
    chmod 0755 "${ROOTFS}/usr/bin/infinity-task-manager"
    # The upstream icon name differs from the desktop entry icon name; install
    # an alias so the taskbar and desktop shortcut show the real app icon.
    if [ -f "${ROOTFS}/usr/share/icons/hicolor/scalable/apps/io.github.zawarbaigofficial.InfinityTaskManager.svg" ]; then
      cp "${ROOTFS}/usr/share/icons/hicolor/scalable/apps/io.github.zawarbaigofficial.InfinityTaskManager.svg" \
        "${ROOTFS}/usr/share/icons/hicolor/scalable/apps/infinity-task-manager.svg"
    fi
    if [ -d "${ROOTFS}/usr/share/glib-2.0/schemas" ]; then
      if [ -x "${ROOTFS}/usr/bin/glib-compile-schemas" ]; then
        chroot "${ROOTFS}" glib-compile-schemas /usr/share/glib-2.0/schemas >/dev/null 2>&1 || true
      elif command -v glib-compile-schemas >/dev/null 2>&1; then
        glib-compile-schemas "${ROOTFS}/usr/share/glib-2.0/schemas" >/dev/null 2>&1 || true
      fi
    fi
    chown -R root:root "${ROOTFS}/usr/share/infinity-task-manager" 2>/dev/null || true
  else
    warn "Infinity Task Manager not found in ${APPS_DIR} (run rust-os/scripts/fetch-upstream-apps.sh)"
  fi
}

build_initramfs() {
  local version busybox modroot
  modroot="$(rootfs_module_root)" || die "no kernel modules in the rootfs"
  version="$(ls -1 "${modroot}" | head -n1)"
  log "building the initramfs for kernel ${version}"

  rm -rf "${INITRAMFS_DIR}"
  mkdir -p "${INITRAMFS_DIR}"/{bin,lib/modules,proc,sys,dev,run,tmp,mnt,newroot}

  busybox="$(command -v busybox 2>/dev/null || true)"
  [ -n "${busybox}" ] || die "busybox not found (install busybox-static)"
  cp -L "${busybox}" "${INITRAMFS_DIR}/bin/busybox"
  local applet
  for applet in sh mount umount mkdir modprobe insmod sleep switch_root cat ls \
    dmesg echo lsmod blkid losetup tr head find stty dd tail kill rm setsid gunzip; do
    ln -sf /bin/busybox "${INITRAMFS_DIR}/bin/${applet}"
  done

  local wanted=(squashfs overlay loop zram lz4 zstd sd_mod sr_mod cdrom isofs \
    udf nls_base nls_cp437 nls_iso8859-1 nls_utf8 nls_cp850 usb-storage uas fbcon efifb sysfb xhci-hcd \
    xhci-pci ehci-hcd ehci-pci ahci nvme nvme-core virtio_blk virtio_pci \
    virtio_scsi virtio ext4 jbd2 mbcache vfat fat exfat ntfs3 usbhid hid hid-generic \
    drm drm_kms_helper serio i8042 atkbd psmouse evdev hid_multitouch \
    i2c-hid i2c-hid-acpi i915 simpledrm virtio-gpu bochs)
  local list="${BUILD_DIR}/initramfs-modules.txt"
  : > "${list}"
  local name
  for name in "${wanted[@]}"; do
    # The modules come from the rootfs, so the module set matches the kernel.
    modprobe -d "${ROOTFS}" -S "${version}" --show-depends "${name}" 2>/dev/null |
      awk '/^insmod / {print $2}' >> "${list}" || true
  done
  sort -u -o "${list}" "${list}"

  local copied=0 modpath src rel target
  while IFS= read -r modpath; do
    [ -n "${modpath}" ] || continue
    src="${modpath}"
    [ -f "${src}" ] || src="${ROOTFS}${modpath}"
    [ -f "${src}" ] || continue
    rel="${src#${ROOTFS}}"
    rel="${rel#/usr/lib/modules/${version}/}"
    rel="${rel#/lib/modules/${version}/}"
    case "${rel}" in
      *.zst) rel="${rel%.zst}" ;;
      *.xz) rel="${rel%.xz}" ;;
      *.gz) rel="${rel%.gz}" ;;
    esac
    target="${INITRAMFS_DIR}/lib/modules/${version}/${rel}"
    mkdir -p "$(dirname "${target}")"
    case "${src}" in
      *.zst) zstd -d -q -f -o "${target}" "${src}" ;;
      *.xz) xz -dc "${src}" > "${target}" ;;
      *.gz) gzip -dc "${src}" > "${target}" ;;
      *) cp -L "${src}" "${target}" ;;
    esac
    copied=$((copied + 1))
  done < "${list}"

  cp "${modroot}/${version}/modules.builtin" "${INITRAMFS_DIR}/lib/modules/${version}/" 2>/dev/null || true
  cp "${modroot}/${version}/modules.order" "${INITRAMFS_DIR}/lib/modules/${version}/" 2>/dev/null || true
  [ "${copied}" -gt 0 ] || warn "no kernel modules in the initramfs; the ISO may not find its live medium"
  depmod -b "${INITRAMFS_DIR}" "${version}" 2>/dev/null || warn "depmod failed"
  install -Dm0755 "${RUST_DIR}/boot/initramfs-init.sh" "${INITRAMFS_DIR}/init"
  # Install Infinity boot splash animator into initramfs
  install -Dm0755 "${RUST_DIR}/boot/infinity-splash.sh" "${INITRAMFS_DIR}/bin/infinity-splash"
  [ -x "${INITRAMFS_DIR}/bin/infinity-splash" ] || die "failed to install infinity-splash"

    # Copy pre-rendered boot splash assets into initramfs
    local init_boot_dir="${INITRAMFS_DIR}/usr/share/infinity/boot"
    mkdir -p "${init_boot_dir}"

    [[ -f "${ROOTFS}/usr/share/infinity/boot/BootScreen.jpeg" ]] || die "Missing rootfs BootScreen.jpeg"
    install -Dm0644 "${ROOTFS}/usr/share/infinity/boot/BootScreen.jpeg" "${init_boot_dir}/BootScreen.jpeg"
    [[ -s "${init_boot_dir}/BootScreen.jpeg" ]] || die "Initramfs BootScreen.jpeg is empty"

    local res resolutions=("640x480" "800x600" "1024x768" "1280x720" "1366x768" "1600x900" "1920x1080")
    for res in "${resolutions[@]}"; do
        local gz_name="boot-${res}.bgra.gz"
        [[ -f "${ROOTFS}/usr/share/infinity/boot/${gz_name}" ]] || die "Missing rootfs asset: ${gz_name}"
        install -Dm0644 "${ROOTFS}/usr/share/infinity/boot/${gz_name}" "${init_boot_dir}/${gz_name}"
        [[ -s "${init_boot_dir}/${gz_name}" ]] || die "Initramfs asset is empty: ${gz_name}"
    done

    # Busybox applet symlink list update: ensure 'gunzip' is included in the space-separated list of applets to symlink.

  mkdir -p "${ISO_ROOT}/boot"
  ( cd "${INITRAMFS_DIR}" && find . -print0 | cpio --null -o --format=newc --quiet | gzip -1 ) \
    > "${ISO_ROOT}/boot/initramfs.img"
  log "initramfs ready (${copied} modules)"
}

# GRUB replaces Limine: theme/art installed into rootfs before squashfs
# packing (installed system carries it), standalone EFI/BIOS images made
# with the rootfs GRUB via chroot (host/CI has no grub or ffmpeg).

# Helper to merge key=val into /etc/default/grub file safely
set_grub_default_var() {
    local file="$1" key="$2" val="$3"
    if grep -q "^[[:space:]]*${key}=" "$file" 2>/dev/null; then
        sed -i "s|^[[:space:]]*${key}=.*|${key}=\"${val}\"|" "$file"
    else
        echo "${key}=\"${val}\"" >> "$file"
    fi
}

# Installs GRUB assets, converts JPEG background/bootscreen art to PNG inside rootfs,
# generates select_c.png highlight slice, installs fonts/themes/defaults into rootfs prior to mksquashfs.

install_boot_splash_assets() {
    log "Installing and pre-rendering boot splash assets..."

    local src_jpeg="${RUST_DIR}/boot/assets/BootScreen.jpeg"
    local dest_dir="${ROOTFS}/usr/share/infinity/boot"
    local dest_jpeg="${dest_dir}/BootScreen.jpeg"
    local chroot_jpeg="/usr/share/infinity/boot/BootScreen.jpeg"
    local chroot_ffmpeg="/usr/bin/ffmpeg"

    [[ -f "${src_jpeg}" ]] || die "Source boot splash JPEG not found: ${src_jpeg}"
    [[ -x "${ROOTFS}${chroot_ffmpeg}" ]] || die "Rootfs ffmpeg not found or not executable at: ${ROOTFS}${chroot_ffmpeg}"

    mkdir -p "${dest_dir}"
    cp -f "${src_jpeg}" "${dest_jpeg}"
    chmod 0644 "${dest_jpeg}"

    [[ -s "${dest_jpeg}" ]] || die "Installed boot splash JPEG is empty: ${dest_jpeg}"

    local src_size dest_size
    src_size=$(stat -c%s "${src_jpeg}")
    dest_size=$(stat -c%s "${dest_jpeg}")
    [[ "${src_size}" -eq "${dest_size}" ]] || die "Boot splash JPEG size mismatch (source: ${src_size}, installed: ${dest_size})"

    local resolutions=("640x480" "800x600" "1024x768" "1280x720" "1366x768" "1600x900" "1920x1080")
    local res w h expected_size raw_file gz_file

    for res in "${resolutions[@]}"; do
        w="${res%x*}"
        h="${res#*x}"
        expected_size=$((w * h * 4))
        raw_file="${dest_dir}/boot-${res}.bgra"
        gz_file="${raw_file}.gz"

        chroot "${ROOTFS}" "${chroot_ffmpeg}" -v error -y -i "${chroot_jpeg}" \
            -vf "scale=${w}:${h}:force_original_aspect_ratio=decrease,pad=${w}:${h}:(ow-iw)/2:(oh-ih)/2:color=0x040C19" \
            -frames:v 1 -pix_fmt bgra -f rawvideo "${chroot_jpeg%/*}/boot-${res}.bgra" \
            || die "Failed to generate raw bgra frame for ${res}"

        [[ -f "${raw_file}" ]] || die "Expected raw frame not generated: ${raw_file}"

        local raw_size
        raw_size=$(stat -c%s "${raw_file}")
        [[ "${raw_size}" -eq "${expected_size}" ]] || die "Raw frame size mismatch for ${res} (got ${raw_size}, expected ${expected_size})"

        if command -v gzip >/dev/null 2>&1; then
            gzip -f -9 "${raw_file}"
        else
            chroot "${ROOTFS}" gzip -f -9 "/usr/share/infinity/boot/boot-${res}.bgra"
        fi

        [[ -f "${gz_file}" ]] || die "Compressed bgra frame not found: ${gz_file}"
        [[ -s "${gz_file}" ]] || die "Compressed bgra frame is empty: ${gz_file}"
    done

    log "Boot splash assets successfully installed and pre-rendered."
}

install_grub_assets() {
    log "Installing GRUB theme assets and system configuration into rootfs..."

    # Assert repo assets exist
    local bg_jpg="$RUST_DIR/boot/assets/GrubMenu.jpeg"
    local boot_jpg="$RUST_DIR/boot/assets/BootScreen.jpeg"
    local theme_src="$RUST_DIR/boot/grub-theme/theme.txt"
    local theme_sub_src="$RUST_DIR/boot/grub-theme/theme-sub.txt"
    local custom_entry_src="$RUST_DIR/boot/grub/09_infinity"
    local font_src="$ROOTFS/usr/share/grub/unicode.pf2"

    [[ -f "$bg_jpg" ]] || die "Missing GRUB background artwork: $bg_jpg"
    [[ -f "$boot_jpg" ]] || die "Missing splash artwork: $boot_jpg"
    [[ -f "$theme_src" ]] || die "Missing GRUB theme source: $theme_src"
    [[ -f "$theme_sub_src" ]] || die "Missing GRUB theme-sub source: $theme_sub_src"
    [[ -f "$custom_entry_src" ]] || die "Missing GRUB script source: $custom_entry_src"
    [[ -f "$font_src" ]] || die "Missing GRUB font in rootfs: $font_src"

    # Prepare rootfs work directory for chroot conversion
    local work_dir="$ROOTFS/tmp/grub_art_work"
    rm -rf "$work_dir"
    mkdir -p "$work_dir"

    cp "$bg_jpg" "$work_dir/GrubMenu.jpeg"
    cp "$boot_jpg" "$work_dir/BootScreen.jpeg"

    # Execute ffmpeg inside rootfs chroot (JPEG -> PNG exact conversion, no scaling/recolor)
    log "Converting background artwork inside chroot (ffmpeg)..."
    chroot "$ROOTFS" ffmpeg -y -i /tmp/grub_art_work/GrubMenu.jpeg -frames:v 1 /tmp/grub_art_work/background.png >/dev/null 2>&1 \
        || die "Failed JPEG->PNG conversion for GrubMenu.jpeg"

    log "Converting boot splash artwork inside chroot (ffmpeg)..."
    chroot "$ROOTFS" ffmpeg -y -i /tmp/grub_art_work/BootScreen.jpeg -frames:v 1 /tmp/grub_art_work/bootscreen.png >/dev/null 2>&1 \
        || die "Failed JPEG->PNG conversion for BootScreen.jpeg"

    # Generate UI selection highlight slice (64x40 cyan PNG, alpha 0.30:
    # translucent so the single baked label shows through it; GRUB's own
    # selected text is size-2 navy/invisible in theme.txt, so there is no
    # second text to ghost against. The old alpha 0.88 bar covered the
    # baked labels and, with size-21 selected text, doubled/garbled them.)
    log "Generating GRUB menu selection slice (select_c.png)..."
    chroot "$ROOTFS" ffmpeg -y -f lavfi -i "color=c=0x1a4a66@0.30:s=64x40,format=rgba" -frames:v 1 /tmp/grub_art_work/select_c.png >/dev/null 2>&1 \
        || die "Failed generating select_c.png slice"

    # Optional resolution check via ffprobe if present in rootfs
    if chroot "$ROOTFS" command -v ffprobe >/dev/null 2>&1; then
        local bg_dim
        bg_dim=$(chroot "$ROOTFS" ffprobe -v error -select_streams v:0 -show_entries stream=width,height -of csv=s=x:p=0 /tmp/grub_art_work/background.png 2>/dev/null || true)
        if [[ -n "$bg_dim" && "$bg_dim" != "1344x756" ]]; then
            warn "Background artwork dimension is $bg_dim (expected 1344x756)"
        fi
    else
        log "ffprobe not found in rootfs; skipping dimension verification."
    fi

    # Assert created PNG files are valid non-empty
    [[ -s "$work_dir/background.png" ]] || die "Generated background.png is empty or missing"
    [[ -s "$work_dir/bootscreen.png" ]] || die "Generated bootscreen.png is empty or missing"
    [[ -s "$work_dir/select_c.png" ]]   || die "Generated select_c.png is empty or missing"

    # Generate opaque item slice for submenu theme (covers baked main labels)
    log "Generating GRUB submenu item slice (item_c.png)..."
    chroot "$ROOTFS" ffmpeg -y -f lavfi -i "color=c=0x0d1f33@1.0:s=64x40,format=rgba" -frames:v 1 /tmp/grub_art_work/item_c.png >/dev/null 2>&1 \
        || die "Failed generating item_c.png slice"
    [[ -s "$work_dir/item_c.png" ]] || die "Generated item_c.png is empty or missing"

    # Opaque selected slice for the submenu only: submenu text is real
    # size-21 GRUB text, so its highlight must hide the baked main label
    # behind it (the main menu's translucent select_c.png would let it
    # ghost through). Pixmap is drawn behind the text, never over it.
    log "Generating GRUB submenu selection slice (select-sub_c.png)..."
    chroot "$ROOTFS" ffmpeg -y -f lavfi -i "color=c=0x1a4a66@1.0:s=64x40,format=rgba" -frames:v 1 /tmp/grub_art_work/select-sub_c.png >/dev/null 2>&1 \
        || die "Failed generating select-sub_c.png slice"
    [[ -s "$work_dir/select-sub_c.png" ]] || die "Generated select-sub_c.png is empty or missing"

    # Target directories inside rootfs
    local rootfs_theme="$ROOTFS/boot/grub/themes/infinity"
    local rootfs_backup="$ROOTFS/usr/share/infinity/grub-theme"

    mkdir -p "$rootfs_theme" "$rootfs_backup" "$ROOTFS/boot/grub/fonts" "$ROOTFS/etc/infinity" "$ROOTFS/etc/grub.d"

    # Install theme assets into both primary and backup/installer locations
    cp "$theme_src" "$rootfs_theme/theme.txt"
    cp "$theme_sub_src" "$rootfs_theme/theme-sub.txt"
    cp "$work_dir/background.png" "$rootfs_theme/background.png"
    cp "$work_dir/bootscreen.png" "$rootfs_theme/bootscreen.png"
    cp "$work_dir/select_c.png" "$rootfs_theme/select_c.png"
    cp "$work_dir/item_c.png" "$rootfs_theme/item_c.png"
    cp "$work_dir/select-sub_c.png" "$rootfs_theme/select-sub_c.png"

    cp "$theme_src" "$rootfs_backup/theme.txt"
    cp "$theme_sub_src" "$rootfs_backup/theme-sub.txt"
    cp "$work_dir/background.png" "$rootfs_backup/background.png"
    cp "$work_dir/bootscreen.png" "$rootfs_backup/bootscreen.png"
    cp "$work_dir/select_c.png" "$rootfs_backup/select_c.png"
    cp "$work_dir/item_c.png" "$rootfs_backup/item_c.png"
    cp "$work_dir/select-sub_c.png" "$rootfs_backup/select-sub_c.png"

    # Install unicode.pf2
    cp "$font_src" "$ROOTFS/boot/grub/fonts/unicode.pf2"

    log "Generating GRUB theme font (infinity-sans-21.pf2)..."
    local ttf_src="$ROOTFS/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
    [[ -f "$ttf_src" ]] || die "DejaVuSans.ttf missing at $ttf_src (ensure fonts-dejavu-core is installed)"
    chroot "$ROOTFS" grub-mkfont -s 21 -o /tmp/grub_art_work/infinity-sans-21.pf2 /usr/share/fonts/truetype/dejavu/DejaVuSans.ttf \
        || die "Failed generating infinity-sans-21.pf2 font"
    [[ -s "$work_dir/infinity-sans-21.pf2" ]] || die "Generated font $work_dir/infinity-sans-21.pf2 is missing or empty"
    cp "$work_dir/infinity-sans-21.pf2" "$ROOTFS/boot/grub/fonts/infinity-sans-21.pf2"
    cp "$work_dir/infinity-sans-21.pf2" "$rootfs_backup/infinity-sans-21.pf2"

    # Tiny size-2 font: hides unselected AND selected GRUB text (no alpha
    # in GRUB colors); baked exact-art labels show singly under the
    # translucent select slice. Size-21 is for submenu text only.
    log "Generating GRUB tiny theme font (infinity-sans-2.pf2)..."
    chroot "$ROOTFS" grub-mkfont -s 2 -o /tmp/grub_art_work/infinity-sans-2.pf2 /usr/share/fonts/truetype/dejavu/DejaVuSans.ttf \
        || die "Failed generating infinity-sans-2.pf2 font"
    [[ -s "$work_dir/infinity-sans-2.pf2" ]] || die "Generated font $work_dir/infinity-sans-2.pf2 is missing or empty"
    cp "$work_dir/infinity-sans-2.pf2" "$ROOTFS/boot/grub/fonts/infinity-sans-2.pf2"
    cp "$work_dir/infinity-sans-2.pf2" "$rootfs_backup/infinity-sans-2.pf2"

    # Install custom menu script 09_infinity
    cp "$custom_entry_src" "$ROOTFS/etc/grub.d/09_infinity"
    chmod 0755 "$ROOTFS/etc/grub.d/09_infinity"

    # Disable default stock linux entries in rootfs if present
    for stock_script in 10_linux 20_linux_xen 30_os-prober; do
        if [[ -f "$ROOTFS/etc/grub.d/$stock_script" ]]; then
            chmod 0644 "$ROOTFS/etc/grub.d/$stock_script"
        fi
    done

    # Configure /etc/default/grub settings
    local grub_default_file="$ROOTFS/etc/default/grub"
    touch "$grub_default_file"
    set_grub_default_var "$grub_default_file" "GRUB_TIMEOUT" "5"
    set_grub_default_var "$grub_default_file" "GRUB_TIMEOUT_STYLE" "menu"
    set_grub_default_var "$grub_default_file" "GRUB_DISTRIBUTOR" "Infinity Linux"
    set_grub_default_var "$grub_default_file" "GRUB_THEME" "/boot/grub/themes/infinity/theme.txt"
    # Same preference as grub.cfg: exact-art mode, then panel-native
    # 1366x768, then 1280x720 (theme geometry tuned for both).
    set_grub_default_var "$grub_default_file" "GRUB_GFXMODE" "1344x756,1366x768,1280x720,1024x768,auto"
    set_grub_default_var "$grub_default_file" "GRUB_CMDLINE_LINUX_DEFAULT" "quiet splash loglevel=3 udev.log_priority=3 rd.udev.log_priority=3 vt.global_cursor_default=0 consoleblank=0"
    set_grub_default_var "$grub_default_file" "GRUB_DISABLE_OS_PROBER" "true"

    # Store master grub.cfg template in /etc/infinity
    if [[ -f "$RUST_DIR/boot/grub/grub.cfg" ]]; then
        cp "$RUST_DIR/boot/grub/grub.cfg" "$ROOTFS/etc/infinity/grub.cfg"
    fi

    # Cleanup temporary work dir
    rm -rf "$work_dir"
    log "GRUB assets and system configuration installed successfully."
}

# Generates standalone EFI (BOOTX64.EFI), BIOS core image (bios.img), and FAT efiboot.img for ISO boot.

make_grub_boot_images() {
    log "Building standalone GRUB boot images (EFI + BIOS)..."

    local embed_cfg_src="$RUST_DIR/boot/grub/grub-embed.cfg"
    [[ -f "$embed_cfg_src" ]] || die "Missing embedded GRUB config: $embed_cfg_src"

    local cdboot_img="$ROOTFS/usr/lib/grub/i386-pc/cdboot.img"
    [[ -f "$cdboot_img" ]] || die "Missing GRUB BIOS cdboot stage: $cdboot_img"

    local work_dir="$ROOTFS/tmp/grub_img_build"
    rm -rf "$work_dir"
    mkdir -p "$work_dir"

    cp "$embed_cfg_src" "$work_dir/grub-embed.cfg"

    # GRUB 2.14 removed efi_uga; all_video/video_fb dropped for explicit drivers;
    # --install-modules is required to avoid embedding all modules (which causes BIOS core overflow);
    # output suppression removed so errors are visible in CI.
    # Note: gfxterm_background provides background_image command. ISO /boot/grub has no module directory,
    # so every insmodded module + dependencies must be embedded. GRUB script has no || or && operator.
    local efi_mods="part_gpt part_msdos iso9660 udf fat exfat ext2 search search_label search_fs_file search_fs_uuid configfile normal gfxmenu gfxterm gfxterm_background bitmap bitmap_scale video video_colors trig extcmd terminal bufio fshelp font png jpeg efi_gop efifwsetup linux relocator mmap boot datetime gettext crypto acpi echo test true ls reboot halt"
    local bios_mods="part_gpt part_msdos iso9660 udf fat exfat ext2 biosdisk search search_label search_fs_file search_fs_uuid configfile normal gfxmenu gfxterm gfxterm_background bitmap bitmap_scale video video_colors trig extcmd terminal bufio fshelp font png jpeg vbe vga linux relocator mmap boot datetime gettext crypto acpi echo test true ls reboot halt"

    chroot "$ROOTFS" grub-script-check /tmp/grub_img_build/grub-embed.cfg || die "grub-embed.cfg syntax validation failed"
    cp "$RUST_DIR/boot/grub/grub.cfg" "$work_dir/grub.cfg"
    chroot "$ROOTFS" grub-script-check /tmp/grub_img_build/grub.cfg || die "grub.cfg syntax validation failed"

    # Build standalone EFI image (x86_64-efi)
    log "Running grub-mkstandalone for UEFI..."
    chroot "$ROOTFS" grub-mkstandalone \
        -O x86_64-efi \
        --modules="$efi_mods" \
        --install-modules="$efi_mods" \
        --locales="" \
        --fonts="" \
        --themes="" \
        -o /tmp/grub_img_build/BOOTX64.EFI \
        "boot/grub/grub.cfg=/tmp/grub_img_build/grub-embed.cfg" \
        || die "grub-mkstandalone failed for UEFI (x86_64-efi)"

    # Build standalone BIOS core image (i386-pc)
    log "Running grub-mkstandalone for BIOS..."
    chroot "$ROOTFS" grub-mkstandalone \
        -O i386-pc \
        --modules="$bios_mods" \
        --install-modules="$bios_mods" \
        --locales="" \
        --fonts="" \
        --themes="" \
        -o /tmp/grub_img_build/core.img \
        "boot/grub/grub.cfg=/tmp/grub_img_build/grub-embed.cfg" \
        || die "grub-mkstandalone failed for BIOS (i386-pc)"

    # Copy EFI binary into ISO_ROOT
    mkdir -p "$ISO_ROOT/EFI/BOOT" "$ISO_ROOT/boot/grub"
    cp "$work_dir/BOOTX64.EFI" "$ISO_ROOT/EFI/BOOT/BOOTX64.EFI"

    # Create BIOS boot image: cdboot.img + core.img
    cat "$cdboot_img" "$work_dir/core.img" > "$ISO_ROOT/boot/grub/bios.img"

    # Construct FAT-formatted efiboot.img for EFI El Torito alternative boot
    log "Creating FAT efiboot.img..."
    local efi_size_bytes
    efi_size_bytes=$(stat -c%s "$ISO_ROOT/EFI/BOOT/BOOTX64.EFI")
    # Add 1MB margin for filesystem overhead, minimum size 4MB, round up to MiB
    local img_size_mb=$(( (efi_size_bytes + 1048576) / 1048576 + 1 ))
    if [ "$img_size_mb" -lt 4 ]; then
        img_size_mb=4
    fi

    local efiboot_path="$ISO_ROOT/EFI/efiboot.img"
    rm -f "$efiboot_path"
    dd if=/dev/zero of="$efiboot_path" bs=1M count="$img_size_mb" status=none
    mkfs.vfat -n "EFI" "$efiboot_path" >/dev/null

    mmd -i "$efiboot_path" ::EFI
    mmd -i "$efiboot_path" ::EFI/BOOT
    mcopy -i "$efiboot_path" "$ISO_ROOT/EFI/BOOT/BOOTX64.EFI" ::EFI/BOOT/BOOTX64.EFI

    rm -rf "$work_dir"
    log "GRUB EFI and BIOS boot images generated successfully."
}

assert_boot_layout() {
    log "Asserting boot layout structure and artifact integrity..."

    local grub_cfg="$ISO_ROOT/boot/grub/grub.cfg"
    if [[ ! -s "$grub_cfg" ]]; then
        die "grub.cfg is missing or empty at $grub_cfg"
    fi

    # Fail closed on missing menu entries (exact string checks)
    if ! grep -Fq 'menuentry "Start Infinity Linux" {' "$grub_cfg"; then
        die "grub.cfg missing exact main entry: 'Start Infinity Linux'"
    fi

    local required_titles=(
        "Start Infinity Linux (Live)"
        "Persistence With USB"
        "Troubleshoot and tests"
        "Advanced options for Infinity Linux"
    )
    for title in "${required_titles[@]}"; do
        if ! grep -Fq "$title" "$grub_cfg"; then
            die "grub.cfg missing required menuentry title: '$title'"
        fi
    done

    # Verify GRUB theme files exist and are non-empty
    local theme_dir="$ISO_ROOT/boot/grub/themes/infinity"
    local required_theme_files=("theme.txt" "theme-sub.txt" "background.png" "bootscreen.png" "select_c.png" "item_c.png" "select-sub_c.png")
    for tf in "${required_theme_files[@]}"; do
        if [[ ! -s "$theme_dir/$tf" ]]; then
            die "GRUB theme file missing or empty: $theme_dir/$tf"
        fi
    done

    # Verify boot environment files under ISO root
    if [[ ! -s "$ISO_ROOT/boot/grub/fonts/unicode.pf2" ]]; then
        die "GRUB font missing or empty: $ISO_ROOT/boot/grub/fonts/unicode.pf2"
    fi
    if [[ ! -s "$ISO_ROOT/boot/grub/fonts/infinity-sans-21.pf2" ]]; then
        die "GRUB font missing or empty: $ISO_ROOT/boot/grub/fonts/infinity-sans-21.pf2"
    fi
    if [[ ! -s "$ISO_ROOT/boot/grub/fonts/infinity-sans-2.pf2" ]]; then
        die "GRUB font missing or empty: $ISO_ROOT/boot/grub/fonts/infinity-sans-2.pf2"
    fi
    if [[ ! -s "$ISO_ROOT/EFI/BOOT/BOOTX64.EFI" ]]; then
        die "EFI bootloader missing or empty: $ISO_ROOT/EFI/BOOT/BOOTX64.EFI"
    fi
    if [[ ! -s "$ISO_ROOT/boot/grub/bios.img" ]]; then
        die "BIOS boot image missing or empty: $ISO_ROOT/boot/grub/bios.img"
    fi
    if [[ ! -s "$ISO_ROOT/EFI/efiboot.img" ]]; then
        die "EFI fat image missing or empty: $ISO_ROOT/EFI/efiboot.img"
    fi

    # Verify rootfs hybrid boot image
    if [[ ! -f "$ROOTFS/usr/lib/grub/i386-pc/boot_hybrid.img" ]]; then
        die "boot_hybrid.img missing at $ROOTFS/usr/lib/grub/i386-pc/boot_hybrid.img"
    fi

    # Fail closed if any Limine artifacts are found
    local limine_artifacts
    limine_artifacts=$(find "$ISO_ROOT" -iname '*limine*' 2>/dev/null)
    if [[ -n "$limine_artifacts" ]]; then
        die "Forbidden Limine artifacts detected in ISO root:\n$limine_artifacts"
    fi

    log "Boot layout assertion passed successfully."
}

# GUI installer config; launcher is a separate slice.
install_calamares_config() {
  local src="${ROOT_DIR}/installer/calamares"
  local dest="${ROOTFS}/etc/calamares"
  [ -f "${src}/settings.conf" ] || die "Calamares config missing: ${src}/settings.conf"
  [ -x "${ROOTFS}/usr/bin/calamares" ] ||
    die "calamares missing from rootfs (cached rootfs predates it? rerun with SKIP_ROOTFS=0)"
  # Fail closed on the Calamares runtime pieces a cached rootfs could lack:
  # shipping without them means a blank/crashing installer on the ISO.
  local cal_bin cal_found cal_plugin
  for cal_bin in smartctl ckbcomp mkfs.btrfs; do
    [ -x "${ROOTFS}/usr/bin/${cal_bin}" ] || [ -x "${ROOTFS}/usr/sbin/${cal_bin}" ] ||
      die "${cal_bin} missing from rootfs (cached rootfs predates it? rerun with SKIP_ROOTFS=0)"
  done
  cal_found=0
  for cal_plugin in "${ROOTFS}"/usr/lib/x86_64-linux-gnu/qt6/plugins/platforms/libqwayland.so "${ROOTFS}"/usr/lib/x86_64-linux-gnu/qt6/plugins/platforms/libqwayland-generic.so "${ROOTFS}"/usr/lib/x86_64-linux-gnu/qt6/plugins/platforms/libqwayland-egl.so; do
    [ -e "${cal_plugin}" ] && cal_found=1 && break
  done
  [ "${cal_found}" = 1 ] ||
    die "Qt Wayland platform plugins (libqwayland.so, libqwayland-generic.so, or libqwayland-egl.so) missing from rootfs (rerun with SKIP_ROOTFS=0)"
  chroot "${ROOTFS}" dpkg-query -W -f='${Status}' qt6-wayland 2>/dev/null | grep -q 'install ok installed' ||
    die "qt6-wayland package is not installed in the rootfs chroot"
  cal_found=0
  for cal_plugin in "${ROOTFS}"/usr/lib/x86_64-linux-gnu/qt6/plugins/iconengines/libqsvgicon*.so; do
    [ -e "${cal_plugin}" ] && cal_found=1 && break
  done
  if [ "${cal_found}" != 1 ] &&
     [ ! -e "${ROOTFS}/usr/lib/x86_64-linux-gnu/libQt6Svg.so.6" ]; then
    die "Qt SVG support (libqt6svg6) missing from rootfs (rerun with SKIP_ROOTFS=0)"
  fi
  [ -d "${ROOTFS}/usr/lib/x86_64-linux-gnu/qt6/qml/QtQuick" ] ||
    die "QtQuick QML module (qml6-module-qtquick) missing from rootfs (rerun with SKIP_ROOTFS=0)"
  [ -d "${ROOTFS}/usr/share/X11/xkb/rules" ] ||
    die "xkb rules (xkb-data) missing from rootfs (rerun with SKIP_ROOTFS=0)"
  rm -rf "${dest}"
  mkdir -p "${dest}"
  cp -a "${src}/." "${dest}/"
  # snapshot push 1f1e84e stored infinity-root-check.sh as 100644 (exec mode lost)
  # so checkout mode must not be trusted
  chmod +x "${dest}"/scripts/*.sh
  # Proper transparent Infinity logo committed with the branding.
  # (infinity-terminal.png has an opaque white frame -- do not use it here.)
  [ -f "${src}/branding/infinity/logo.png" ] ||
    die "Calamares logo asset missing (installer/calamares/branding/infinity/logo.png)"
  [ -f "${RUST_DIR}/crates/infinity-desktop/assets/wallpapers/bloom.png" ] ||
    die "Calamares welcome asset missing (wallpapers/bloom.png)"
  install -Dm0644 "${src}/branding/infinity/logo.png" \
    "${dest}/branding/infinity/logo.png"
  install -Dm0644 "${RUST_DIR}/crates/infinity-desktop/assets/wallpapers/bloom.png" \
    "${dest}/branding/infinity/welcome.png"
  grep -q 'partitionLayout:' "${dest}/modules/partition.conf" || die "partition.conf missing partitionLayout:"
  grep -q 'mountPoint: "/"' "${dest}/modules/partition.conf" || die "partition.conf missing mountPoint: \"/\""
  grep -q 'filesystem: "ext4"' "${dest}/modules/partition.conf" || die "partition.conf missing filesystem: \"ext4\""
  grep -q 'size: "100%"' "${dest}/modules/partition.conf" || die "partition.conf missing size: \"100%\""
  [ -x "${dest}/scripts/infinity-root-check.sh" ] || die "infinity-root-check.sh is missing or not executable"
  if grep -rnI '@@' "${dest}/"; then
    die "Unsubstituted @@ placeholders remain under ${dest}"
  fi
  for conf in shellprocess-infinity-root-check.conf shellprocess-infinity-setup.conf shellprocess-infinity-final.conf shellprocess-infinity-umount.conf; do
    grep -Fq "'\${ROOT}'" "${dest}/modules/${conf}" || die "${conf} does not contain quoted '\${ROOT}'"
  done
  [ -x "${dest}/scripts/infinity-umount.sh" ] || die "infinity-umount.sh is missing or not executable"
  # Stock umount must not run after infinity-umount (double-unmount), and
  # infinity-umount must be the last exec step, after bootloader.
  if grep -qE '^[[:space:]]*- umount$' "${dest}/settings.conf"; then
    die "settings.conf still contains stock umount; infinity-umount replaces it"
  fi
  ln_boot=$(grep -n '^[[:space:]]*- bootloader$' "${dest}/settings.conf" | cut -d: -f1 || true)
  ln_umount=$(grep -n '^[[:space:]]*- shellprocess@infinity-umount$' "${dest}/settings.conf" | cut -d: -f1 || true)
  [ -n "${ln_boot}" ] && [ -n "${ln_umount}" ] && [ "${ln_boot}" -lt "${ln_umount}" ] ||
    die "settings.conf exec order invalid: expected bootloader < shellprocess@infinity-umount"

  ln_mount=$(grep -n '^[[:space:]]*- mount$' "${dest}/settings.conf" | cut -d: -f1 || true)
  ln_check=$(grep -n '^[[:space:]]*- shellprocess@infinity-root-check$' "${dest}/settings.conf" | cut -d: -f1 || true)
  ln_unpack=$(grep -n '^[[:space:]]*- unpackfs$' "${dest}/settings.conf" | cut -d: -f1 || true)

  [ -n "${ln_mount}" ] || die "settings.conf missing exec step mount"
  [ -n "${ln_check}" ] || die "settings.conf missing exec step shellprocess@infinity-root-check"
  [ -n "${ln_unpack}" ] || die "settings.conf missing exec step unpackfs"
  [ "${ln_mount}" -lt "${ln_check}" ] && [ "${ln_check}" -lt "${ln_unpack}" ] || die "settings.conf exec order invalid: expected mount < infinity-root-check < unpackfs"
  if grep -q displaymanager "${dest}/settings.conf"; then
    die "displaymanager module must not be in Calamares settings.conf (no display manager in Infinity OS)"
  fi
  chroot "${ROOTFS}" groupadd -f plugdev >/dev/null 2>&1 || true
  chroot "${ROOTFS}" groupadd -f netdev >/dev/null 2>&1 || true
  log "Calamares installer config installed (/etc/calamares)"
}

build_iso() {
  unmount_rootfs
  assert_no_rootfs_mounts
  write_package_manifest
  rm -rf "${ISO_ROOT}"
  mkdir -p "${ISO_ROOT}/boot/grub/themes/infinity" "${ISO_ROOT}/boot/grub/fonts" "${ISO_ROOT}/EFI/BOOT" "${ISO_ROOT}/LiveOS"
  mkdir -p "${ISO_ROOT}/etc/infinity"
  cp "${ROOTFS}/etc/infinity/package-manifest.txt" "${ISO_ROOT}/etc/infinity/package-manifest.txt"

  local kernel
  kernel="$(ls -1 "${ROOTFS}"/boot/vmlinuz-* | head -n1)"
  cp "${kernel}" "${ISO_ROOT}/boot/vmlinuz"
  build_initramfs

  # The live user needs real setuid root for sudo and the power helper.
  # Some copy/unpack steps can drop the setuid bit or the owner, so enforce
  # both right before packing. mksquashfs keeps file ownership and setuid bits
  # when it runs as root and is not given -all-root or -no-xattrs; this build
  # uses neither.
  for setuid_bin in /usr/bin/sudo /usr/bin/infinity-power; do
    if [ -f "${ROOTFS}${setuid_bin}" ]; then
      chroot "${ROOTFS}" chown root:root "${setuid_bin}" 2>/dev/null ||
        chown 0:0 "${ROOTFS}${setuid_bin}"
      chmod 4755 "${ROOTFS}${setuid_bin}"
    fi
  done

  # GRUB theme/art/defaults into rootfs BEFORE packing, so the installed
  # system carries the same menu theme and entry names as the live ISO.
  install_grub_assets

  log "packing the squashfs root image"
  mksquashfs "${ROOTFS}" "${ISO_ROOT}/LiveOS/squashfs.img" \
    -comp zstd -Xcompression-level 7 -processors "$(nproc)" -noappend -quiet

  # Live GRUB config + theme (background.png is Baig's exact GrubMenu art,
  # bootscreen.png his exact BootScreen art; JPEG->PNG conversion only, in
  # install_grub_assets). Embedded standalone config searches the INFINITY
  # volume label and chainloads this grub.cfg.
  cp "${RUST_DIR}/boot/grub/grub.cfg" "${ISO_ROOT}/boot/grub/grub.cfg"
  cp -a "${ROOTFS}/boot/grub/themes/infinity/." "${ISO_ROOT}/boot/grub/themes/infinity/"
  cp "${ROOTFS}/boot/grub/fonts/unicode.pf2" "${ISO_ROOT}/boot/grub/fonts/unicode.pf2"
  cp "${ROOTFS}/boot/grub/fonts/infinity-sans-21.pf2" "${ISO_ROOT}/boot/grub/fonts/infinity-sans-21.pf2"
  cp "${ROOTFS}/boot/grub/fonts/infinity-sans-2.pf2" "${ISO_ROOT}/boot/grub/fonts/infinity-sans-2.pf2"
  make_grub_boot_images
  assert_boot_layout

  log "writing the ISO"
  xorriso -as mkisofs \
    -iso-level 3 \
    -full-iso9660-filenames \
    -volid "INFINITY" \
    --grub2-boot-info \
    --grub2-mbr "${ROOTFS}/usr/lib/grub/i386-pc/boot_hybrid.img" \
    -eltorito-boot boot/grub/bios.img \
    -no-emul-boot \
    -boot-load-size 4 \
    -boot-info-table \
    --eltorito-catalog boot/grub/boot.cat \
    --eltorito-alt-boot \
    -e EFI/efiboot.img \
    -no-emul-boot \
    -isohybrid-gpt-basdat \
    -append_partition 2 0xef "${ISO_ROOT}/EFI/efiboot.img" \
    -appended_part_as_gpt \
    "${ISO_ROOT}" \
    -o "${ROOT_DIR}/${ISO_NAME}"

  log "done: ${ISO_NAME} ($(du -h "${ROOT_DIR}/${ISO_NAME}" | cut -f1))"
}

main() {
  check_deps
  build_rust
  bootstrap_rootfs
  mount_rootfs
  install_rootfs_packages
  install_runtime
  install_kernel
  install_apps
  configure_rootfs
  install_calamares_config
  build_iso
  log "qemu: qemu-system-x86_64 -enable-kvm -m 4G -bios /usr/share/ovmf/OVMF.fd -cdrom ${ISO_NAME}"
  log "usb:  sudo dd if=${ISO_NAME} of=/dev/sdX bs=4M status=progress oflag=sync"
}

main "$@"
