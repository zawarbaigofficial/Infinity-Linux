# WORKING.md — shared AI agent work log

This is the shared handoff log for every AI agent that works on Infinity OS.
Read `AGENTS.md` first. Add a new entry at the top of `Work log` in the same
commit as your project change. Never delete old entries.

## How to write an entry

Copy this template. Keep it short and specific.

```md
### YYYY-MM-DD — short title
- **Agent:** name or tool (for example Codebuff / Buffy)
- **Commit:** `<hash>` or `pending`
- **Changed:** what changed and why.
- **Files:** `path/a`, `path/b`
- **Checked:** commands you ran and the result.
- **Not checked:** anything you did not view or run (UI, real Wi-Fi, etc.).
- **Next:** the next step or open issue for the next agent.
```

Rules:
- Newest entry goes at the top.
- Write only facts. If you did not see it run, write "not checked".
- Mention CI run numbers and artifact names when a push triggers the ISO build.
- If two agents edit this file at once, merge the entries; do not drop either.

## Current state

- **Version:** `1.0.0-beta` (Infinity-OS 1.0 Beta). ISO name
  `infinity-os-1.0.0-beta-x86_64-live.iso`. One rolling beta release: the tag is
  always `v1.0.0-beta`; the release job deletes every older release and tag
  (including `v1.0.0-beta.2` / `v1.0.0-beta.3`) before it publishes.
- **Base:** Ubuntu 26.04 LTS (`resolute`) root file system, APT sources for
  `resolute`, `resolute-updates`, `resolute-backports`, `resolute-security`.
- **Desktop:** labwc 0.9.3 (Wayland, from rootfs packages) with XWayland and
  XWayland persistence, `infinity-desktop` (fullscreen always-on-bottom
  background: wallpaper, shortcuts, context menu) + `infinity-panel`
  (always-on-top taskbar and popup windows `--start`, `--quick`, `--network`,
  `--windowmenu`, `--toast`, `--drives`) in egui/eframe 0.29. `rc.xml` is a
  template filled by `infinity-session.sh` for the connected display mode;
  `<margin bottom="56">` keeps apps above the taskbar. Server-side window
  decorations (`icon:iconify,max,close`), touchpad libinput category
  `touchpad` with tap-to-click, `/usr/bin/infinity-power` setuid power helper.
  Limine hybrid UEFI + BIOS boot, pinned mainline kernel `7.3.9`. The desktop
  runs as the desktop user via `setpriv` (services start as root first).
- **Last published release:** **Infinity-OS 1.0 Beta** (`v1.0.0-beta`,
  prerelease), published 2026-12-22 from `9bf4385`. Verified 2026-12-22:
  it is the only release and `v1.0.0-beta` the only tag; older numbered-beta
  releases/tags are gone. Each passing `main` build replaces it.
  URL: https://github.com/zawarbaigofficial/Infinity-OS/releases/tag/v1.0.0-beta
- **Desktop apps:** Infinity Desktop, Infinity Terminal (green palette, prompt
  `user@Infinitylinux`), Infinity Notepad, Infinity Settings, GNOME Software
  (Ubuntu APT + Flatpak only; Snap removed in Beta 3), Infinity Task Manager,
  Infinity File Manager, Brave
  Browser, Screenshot (`grim`), NetworkManager, **Install Infinity OS** disk
  installer (`infinity-install`, TUI with whiptail). Infinity Store is removed.
- **Installer:** desktop icon opens Infinity Terminal and runs
  `infinity-install`: language, keyboard, timezone, hostname (default
  `Infinitylinux`), user name, password, sudo, automatic partitioning or manual
  `cfdisk` partitioning, copy of the clean squashfs root (`/mnt/live-ro`),
  GRUB UEFI (normal + removable `EFI/BOOT/BOOTX64.EFI`) or BIOS, initramfs via
  `initramfs-tools`, `/etc/fstab`.
- **Workflow release job:** validates the ISO, checksum and notes first,
  replaces the `v1.0.0-beta` release, then deletes older releases and orphan
  tags so only the latest rolling beta remains.
- **Implementation status:**
  - Ubuntu 26.04 APT: done; works in terminal (`sudo apt update/upgrade/install`)
    and in GNOME Software.
  - Network panel: real `nmcli` scan/connect/enable radio. Ethernet connected in
    QEMU run 41/42 (`ens3`). Wi-Fi hardware not tested; Intel firmware copy now
    decompresses `.zst` firmware.
  - Battery, timezone clock, HTTPS time sync: implemented, not viewed on a real
    laptop.
  - Infinity Settings (System, Personalization, Network, Devices, Apps,
    Accounts, Time & Language, Keyboard, Mouse & Touchpad, Privacy, Firewall &
    Updates, About): implemented, not viewed on a display.
  - Wallpaper presets, custom wallpaper, accent colours, desktop icons, desktop
    right-click menu, screenshots: implemented, not viewed on a display.
  - Labwc window rules: desktop always-on-bottom, taskbar + popups
    always-on-top and pinned, own apps get server titlebars; configured in the
    rc.xml template, not visually verified on hardware yet.
  - Wayland session and XWayland for Wine: done. Xwayland runs without GLAMOR
    in software mode. Waydroid is not preinstalled (needs a binder kernel).
  - Real terminal window (`infinity-terminal`), four workspaces, quick settings
    panel, Wi-Fi report command and UI scaling: added in `e19dc6e`.
  - Taskbar window list, icon drag reorder, Infinity Notepad, GNOME Software,
    Zorin themes, live theme sync, collapsible Settings: added in `af4eb63`.
  - Disk installer and installer desktop icon: added in Beta 2; not run on
    real hardware yet.

## Known issues and unverified items

1. No UI screenshot or manual visual review yet for Settings, Software, new
   icons, context menu, wallpaper/accent changes, or window rules.
2. Wi-Fi scanning and connecting were not tested on a real Wi-Fi adapter.
3. Battery reading and clock/timezone display were not tested on laptop
   hardware.
4. Screenshot output and Software package installs were not tested in the live
   system.
5. The disk installer (automatic and manual partitioning, GRUB UEFI/BIOS,
   initramfs) was not run on real hardware; only shell syntax was checked
   locally.
6. Waydroid requires a binder-enabled kernel; not included.
7. Snap packages need systemd; the live session uses `infinity-init` + labwc.

## Suggested next tasks

- Boot the latest `v1.0.0-beta` ISO on the Dell laptop from Ventoy and check
  the desktop, Xwayland, Intel Wi-Fi firmware (`iwlwifi`), touchpad and
  terminal prompt.
- Run **Install Infinity OS** on a spare disk (or QEMU with a raw disk) and
  check UEFI and BIOS boot, login password, sudo and the desktop after reboot.
- Add binder-enabled kernel variant for Waydroid only with agreement.

## Work log

### 2027-01-03 — Morning polish round A–G integration (32 files)
- **Agent:** InfinityLinuxManager integrator; code by free agents only (localhost gemini-web2api Gemini slices; FCC/free-claude-code attempted, hit 401/429 quota and was not relied on — no keys or local config in repo)
- **Commit:** `pending` (one-file PAT commits on `main`, base `c1dd63c`)
- **Changed:** A boot/GRUB: splash pre-rendered-frame order + silent cursor-blink, GRUB selected-row invisible-text/translucent highlight geometry, submenu opaque select slice, gfxmode list (detail in slice-A entry below). B desktop/panel/icons/settings/theme/rc polish. C control lib/settings card-style polish. D Hyprland-like labwc: gaps 8, corner radius 12, snapping, shadows/translucent OSD, new Win+Shift/Alt/Ctrl binds (snap/fullscreen/float/center/move/resize/workspace/pin/sticky/same-app cycle), Settings Window-management card (wm_* keys, live reconfigure), session boot reapply, glassy TaskView cards, docs. E glass/naming: rounding 18/12, glass alpha, polkit floating glass ∞ badge, lock avatar glow/∞ + "Welcome to Infinity Linux", desktop selection/label pill, "Install Infinity Linux"/notify naming, clipboard/passwords/toast glass. F terminal/icons: green `>_` terminal icon (dots removed from svg/png/b64), glassy generic icon tile + colourful letter fallback, terminal header/tab cleanup + title sanitizer, Settings popover glass card. G accounts: avatar picker (~/.face, PNG/JPG magic+size checks, circular preview), display-name edit (config + pkexec helper chfn), change-password flow (current/new/confirm, pkexec `infinity-account-helper`, PAM verify, secrets stdin-only, polkit policy `org.infinitylinux.account.*`, live rule YES, pkexec package + ISO wiring), lock/Start identity (display name + circular avatar).
- **Files:** 32 files: `WORKING.md`, `build-live-iso.sh`, `docs/DESKTOP-CUSTOMIZATION.md`, `rust-os/Cargo.lock`, grub theme/cfg, splash/initramfs/session scripts, infinity-control (Cargo.toml, lib, settings, polkit agent, new account helper), infinity-desktop (apps/icons/main/system/terminal/theme, clipboard/lock/notify/panel/passwords, terminal icon assets), labwc rc.xml/themerc, new `org.infinitylinux.account.policy`
- **Checked:** `cargo check --workspace --all-targets --offline` OK; `cargo test --workspace --offline` 68 passed 0 failed; `bash -n build-live-iso.sh`, `sh -n` splash/initramfs/session OK; rc.xml + account policy XML parse OK; terminal png 256x256 and `.png.b64` decodes byte-identical to png.
- **Not checked:** Live GRUB/boot/desktop visuals, labwc bind behaviour, polkit/password/avatar GUI flows, hardware — pending CI ISO + QEMU screenshots + Baig hardware retest.
- **Next:** CI 211 green, ISO verified, QEMU desktop/login good; GRUB background sheared in QEMU/OVMF at 1366x768 (1360 GOP pitch) so 1366x768 removed from gfxmode/GRUB_GFXMODE (free Gemini agent recommendation), CI 213 green, GRUB clean 1280x720 + splash arc QEMU-verified; desktop watchdog empty-socket race found (black desktop, panel up) fixed by free Gemini agent patch (re-resolve socket, wait 40->150), fix-forward CI + QEMU retest, Baig hardware retest.

### 2027-01-02 — Slice A remaining: splash frame order, GRUB selected-row fix
- **Agent:** InfinityLinuxManager slice A retry; geometry/code reviewed with free gemini-web2api (gemini-3.7-flash)
- **Commit:** `pending` (coordinator pushes via token)
- **Changed:** `prepare_frame()` order fixed to cached -> pre-rendered exact-size `.bgra.gz` (BGRA, gunzip) -> ffmpeg+JPEG -> largest pre-rendered that fits -> text fallback (ffmpeg previously ran before the exact pre-render, delaying initramfs splash); cursor-blink sysfs write redirection order fixed so read-only sysfs stays silent. GRUB main menu double/garbled selected text fixed: selected entry now invisible like unselected (size-2 font + navy `#122434`, only the baked label shows), `select_c.png` alpha 0.88 -> 0.30 translucent, geometry retuned (left 26%+7, top 41%-3, width 47%, item 39+3=42px stride) so the highlight bar sits on the baked bar at 1344x756/1366x768/1280x720 (first row exact; row-5 drift -2.0/-4.7/+5.9px). Submenu keeps single readable size-21 text over opaque `item_c.png`, new opaque `select-sub_c.png` selected slice (translucent main slice would let baked labels ghost through), same top/42px stride as 42+0 contiguous cover. `gfxmode`/`GRUB_GFXMODE` now `1344x756,1366x768,1280x720,1024x768,auto`. Earlier slice-A fixes kept: quoted `QT_QPA_PLATFORM`, 15s splash wait + adopt-if-alive in session/initramfs, `log()` restarts splash only when its pid is dead. Entry titles/order and BootScreen/GrubMenu art unchanged; tiny-font-first load order kept.
- **Files:** `rust-os/boot/infinity-splash.sh`, `rust-os/boot/initramfs-init.sh`, `rust-os/desktop/infinity-session.sh`, `rust-os/boot/grub-theme/theme.txt`, `rust-os/boot/grub-theme/theme-sub.txt`, `rust-os/boot/grub/grub.cfg`, `build-live-iso.sh`, `WORKING.md`
- **Checked:** `sh -n` splash/initramfs/session, `bash -n build-live-iso.sh`, `grub-script-check grub.cfg`, `git diff --check`, assets unmodified, QT export sim, geometry arithmetic for 756/768/720, local ffmpeg slice alpha (76/255 main, 255 submenu), fake-FB+pty splash smoke at 1280x720: exact pre-rendered frame used with a failing fake ffmpeg never invoked, FB painted, spinner frames ran, Esc toggled to boot-text view.
- **Not checked:** Real GRUB menu rendering at 1366x768/1280x720 (needs CI ISO + QEMU/hardware screenshots); installed-system GRUB (installer still writes `GRUB_GFXMODE=auto`, geometry is tuned for native 1366x768 too); Esc return-to-splash second toggle not separately asserted.
- **Next:** Coordinator pushes, CI ISO, QEMU UEFI+BIOS GRUB screenshots at both resolutions, Baig hardware retest.

### 2027-01-02 — GRUB replaces Limine, exact boot art, Drive wallpapers
- **Agent:** InfinityLinuxManager integrator; code by free Gemini/OpenRouter/Cloudflare agents in parallel slices A/B/C
- **Commit:** `6cb11f3` (plus one-file PAT commits before it)
- **Changed:** Limine removed from ISO build; GRUB standalone EFI + BIOS hybrid ISO, exact supplied GrubMenu.jpeg as menu background (JPEG->PNG only, unaltered) with entries Start Infinity Linux / Start Infinity Linux (Live) / Persistence With USB / Troubleshoot and tests / Advanced options for Infinity Linux (safe GPU, verbose, memtest-if-present, fwsetup, persistence+safe, debug under submenus); Persistence With USB = infinity.persistence=1, ext4 LABEL=INFINITY_PERSIST overlay with RAM fallback; installed GRUB theme + 09_infinity entries aligned (Calamares + TUI); boot splash = exact BootScreen.jpeg unaltered letterboxed + blue circulating arc around small infinity (50%,74%), Esc boot text preserved; 5 Google Drive Wallpapers added (infinity-bloom/glass/universe/radiation/galaxy PNG, pixel-identical), old 6 wallpapers kept, Settings picker list extended.
- **Files:** `build-live-iso.sh`, `rust-os/boot/grub/*`, `rust-os/boot/grub-theme/theme.txt`, `rust-os/boot/assets/{BootScreen,GrubMenu}.jpeg`, `rust-os/boot/infinity-splash.sh`, `rust-os/boot/initramfs-init.sh`, installer scripts, `settings.rs`, wallpaper PNGs
- **Checked:** bash/sh -n on edited copies; exact five GRUB titles; art sha256 identical to supplied; splash fake-fb compose diff only spinner pixels; CI run 159 for head.
- **Not checked:** QEMU GRUB menu/splash screenshots pending CI ISO; real USB persistence, Ventoy, hardware boot, installed reboot with new theme.
- **Next:** Download CI ISO, QEMU UEFI+BIOS screenshots, fix alignment/boot faults, Baig hardware test.

### 2027-01-01 — Hardware-fix integration F (Ctrl+Alt+T, wallpaper, clipboard, new software)
- **Agent:** Integrator F (slice F1/F2 patches, mechanical apply)
- **Commit:** `pending`
- **Changed:** Ctrl+Alt+T terminal keybind; wallpaper rework (Browse picker + drag-drop, ffmpeg-normalised pictures incl. webp/avif/heic/EXIF, live video/animated wallpaper with fps + battery/fullscreen pause + poster lock fallback, slideshow folder, solid colour, fit modes, dim, mtime cache, atomic/merge-fresh settings writes, passwd HOME fallback); clipboard daemon event-driven (wl-paste --watch + --capture-once, polling fallback) with non-consuming skip + dedup (password no longer leaks into Win+V), wl-copy --sensitive + working 30s auto-clear, charset type + both skip hashes; terminal wl-copy persistence + primary, 2s paste timeout, bracketed paste (egui_term + context menu); new-software discovery (augmented TryExec/Exec validation, lossy/BOM .desktop read, SVG icons via rsvg-convert + correct roots + invalidate on change, panel cache refresh, Settings Apps scanner parity + gio launch, portal config + xdg-desktop-portal-gtk/xsel/librsvg2-bin/inotify-tools, libfuse2t64 optional, Electron/SDL/Clutter/Java env + dbus activation env + flatpak override, profile.d user/flatpak PATH + hash -r, apt cache hook, infinity-appwatch AppImage entries + XDG autostart).
- **Files:** `build-live-iso.sh`, `docs/DESKTOP-CUSTOMIZATION.md`, `rust-os/desktop/labwc/rc.xml`, `rust-os/desktop/infinity-session.sh`, `rust-os/desktop/infinity-appwatch.sh` (new), `rust-os/crates/infinity-desktop/Cargo.toml`, `rust-os/crates/infinity-desktop/src/{main.rs,system.rs,icons.rs,apps.rs,clipboard.rs,terminal.rs}`, `rust-os/crates/infinity-desktop/src/bin/{infinity-lock.rs,infinity-clipboard.rs,infinity-passwords.rs,infinity-panel.rs}`, `rust-os/crates/infinity-control/src/{lib.rs,settings.rs}`, `rust-os/crates/egui_term/src/view.rs`, `WORKING.md`
- **Checked:** Exact-anchor plain-text edits only (every anchor matched expected count); static review of borrows/imports/callers. Nothing run or built, per integrator instruction.
- **Not checked:** cargo build/test, sh -n, ISO build, QEMU/hardware (Ctrl+Alt+T, live wallpaper CPU/pause, wl-paste --watch data-control, portal chooser, AppImage/autostart, libfuse2t64 name).
- **Next:** Compile (infinity-desktop + infinity-control + egui_term), fix any errors, ISO build, QEMU/hardware verification per slice F1 §5 / F2 checklist. F1 §4 unit tests not added.

### 2027-01-01 — Hardware-fix integration 2 (OS shell/build/installer, slices A-E)
- **Agent:** Integrator 2 (free-model slice patches A-E, mechanical apply)
- **Commit:** `pending`
- **Changed:** Limine wallpaper + block-art splash (compact too, early start, fbcon/efifb/sysfb/ntfs3 initramfs modules); one-time classic->smooth taskbar migration + seed marker; session env (Infinity:labwc, wayland,x11 / wayland;xcb, flatpak dirs, DISPLAY + dbus activation for panel); full mimeapps defaults, Brave entry no longer clobbered, Calamares entry hidden, clipboard/passwords/screenshot icons + PNG rasterize, final desktop/icon caches, viewers/office optional packages, xclip, profile.d user PATH; udisks2 mount_options (ntfs-3g first), linux-modules-extra fetch, fs helper/module build asserts, fs module preload; installer infinity-umount replaces stock umount, policy-rc.d during install, skel/live/target .cache seeding + die-on-chown + write test, session home XDG self-heal + runtime-cache fallback, panel watchdog 120/90/180s + pre-existing panel health check.
- **Files:** `build-live-iso.sh`, `rust-os/boot/{limine.conf,initramfs-init.sh,infinity-splash.sh}`, `rust-os/desktop/{infinity-session.sh,infinity-setup.sh}`, `installer/calamares/settings.conf`, `installer/calamares/modules/shellprocess-infinity-umount.conf` (new), `installer/calamares/scripts/{infinity-umount.sh (new),infinity-setup.sh,infinity-final.sh}`, `WORKING.md`
- **Checked:** Exact-anchor plain-text edits only (every anchor matched expected count); splash art rows measured 47/25 chars; mental shell-syntax review. Nothing run or built, per integrator instruction.
- **Not checked:** sh -n, cargo, ISO build, QEMU/hardware boot, mount, install-to-Finish, mime/icon resolution in rootfs.
- **Next:** Integrator 1 crate hunks (panel/settings/apps/icons/terminal/desktop labels), then compile + ISO build + QEMU install/boot test.

### 2026-12-31 — Clipboard and Password Manager Integration

- **Agent:** Gemini (Parallel Agents) & InfinityLinuxManager
- **Commit pending:** Yes
- **Changed:**
  - Implemented secure Clipboard Manager (`Win+V`) with daemon autostart, text/image/file history, search, pinning, large file copy/move progress/cancel, secret filtering (`passwordManagerHint` & vault skip marker), strict `0700`/`0600` permissions, and 200-item history cap.
  - Implemented Password Manager (`Win+Shift+P`) using Argon2id (64MiB, 3 iterations) + ChaCha20Poly1305 encryption, password/passphrase generator, TOTP support, search, 30s auto-clear clipboard, secure autofill (`Ctrl+V` clipboard injection, never via argv), 5-minute auto-lock, encrypted backups (export/import), and plain CSV import/export with explicit confirmation and `0600` permissions.
  - Added desktop entry shortcuts and binary installations for both tools.
- **Files:**
  - `src/clipboard.rs`
  - `src/vault.rs`
  - `src/bin/infinity-clipboard.rs`
  - `src/bin/infinity-passwords.rs`
  - `src/lib.rs`
  - `Cargo.toml`
  - `Cargo.lock`
  - `rc.xml`
  - `build-live-iso.sh`
  - `WORKING.md`
- **Checked:**
  - Ran `cargo check` across workspace successfully.
  - Ran `cargo test` for `infinity-desktop` library (19 tests passed including vault roundtrip, wrong password handling, tampering detection, password generator, TOTP, and CSV import/export).
  - Validated shell scripts with `bash -n`.
  - Validated Openbox `rc.xml` configuration parsing.
- **Not checked:**
  - End-to-end QEMU GUI verification.
  - Live daemon clipboard capture under actual desktop session.
  - Browser autofill integration in Brave.
  - Real hardware testing.
- **Next:** Proceed with CI ISO QEMU verification and installation attempt 4.

### 2026-12-31 — ffmpeg in PATH, PATH editor, multitasking (Task View, show desktop, snap quarters)

- **Agent:** InfinityLinuxManager tasking free Gemini agents (gemini-3.5-flash / flash-lite, ~16k tokens, $0), reviewed/integrated/tested
- **Commit:** `pending`
- **Changed:**
1. Added `ffmpeg` core apt package to ISO build; `/usr/bin/ffmpeg` now in PATH and build fails if missing (required by future Rust photo viewer for video playback and thumbnails; checked GitHub repo list as of 2026-12-31: 8 repos exist, photo viewer repo not yet uploaded).
2. Added PATH editor: Settings > System > Environment PATH card; clicking "Edit PATH in Infinity Notepad" creates/opens `~/.config/infinity-desktop/paths.txt`. Session script parses, validates, and appends valid entries after system directories at sign-in.
3. Enhanced Multitasking and Window Management: Alt+Tab thumbnail window switcher preview; Win+Tab Task View overview popup (all window cards, switch/close); Win+D and taskbar right-edge click show desktop minimize/restore via foreign toplevel workaround (labwc 0.9.3 lacks native ToggleShowDesktop); window snap halves (Win+Left/Right), maximize (Win+Up), minimize (Win+Down), quarters (Win+Ctrl+arrows); shift+click taskbar icon spawns new window; existing grouping, window picker, indicators, and min-max-close behaviors retained.

- **Files:**
- `build-live-iso.sh`
- `rust-os/desktop/infinity-session.sh`
- `rust-os/desktop/labwc/rc.xml`
- `rust-os/crates/infinity-control/src/settings.rs`
- `rust-os/crates/infinity-desktop/src/bin/infinity-panel.rs`
- `WORKING.md`

- **Checked:**
- `cargo check` workspace passes cleanly (2 pre-existing warnings).
- `bash -n`, `sh -n`, and `rc.xml` XML parsing verified.
- PATH parser simulation tested (valid entries appended, relative paths, colons, directory traversal, nonexistent paths, and duplicates correctly rejected).
- Chroot apt simulation verified `ffmpeg` candidate `7:8.0.1-3ubuntu2` on resolute resolves successfully.
- Previous ISO QEMU boot: smooth taskbar with no black edges (pixel-checked), terminal exit correctly closed window.

- **Not checked:**
- New ISO boot in QEMU.
- Task View, show desktop, window quarters, and Alt+Tab thumbnails in QEMU runtime.
- `ffmpeg` presence inside the fully built ISO.
- PATH editor GUI end-to-end functionality.
- Install-to-disk attempt 4 to Finish, reboot into installed OS, login, and screenshot capture.
- Real hardware testing.

- **Next:**
- Run CI, download ISO, boot in QEMU to verify all multitasking features, show desktop, quarters, and Alt+Tab thumbnails.
- Execute erase install attempt 4 to Finish, reboot, login, and take screenshots.
- Check GitHub again for the photo viewer repository.

### 2026-12-31 — Baig fixes Win11/normal DE behaviour: smooth taskbar black edges, instant terminal close, exit window, and Brave apt
- **Agent:** code ONLY by free Gemini agents in parallel (gemini-3.5-flash / gemini-3.5-flash-lite, ~45k tokens total, $0); tasked/reviewed/applied/tested/pushed by InfinityLinuxManager subagent
- **Commit:** pending
- **Changed:** Fixed taskbar black edge artifacts by extending desktop wallpaper window height to full screen height behind the floating pill and softening the pill shadow; fixed close X button behavior so infinity-terminal and infinity-settings close the entire app on first click rather than leaving a blank frame; fixed terminal native window exit behavior on last tab close or EOF; and added robust Brave browser repository setup and apt installation during rootfs chroot building.
- **Files:** `build-live-iso.sh`, `rust-os/scripts/fetch-upstream-apps.sh`, `rust-os/desktop/infinity-session.sh`, `rust-os/desktop/labwc/rc.xml`, `rust-os/crates/infinity-desktop/src/bin/infinity-panel.rs`, `rust-os/crates/infinity-desktop/src/bin/infinity-terminal.rs`, `rust-os/crates/infinity-desktop/src/terminal.rs`, `rust-os/crates/infinity-desktop/src/main.rs`, `rust-os/crates/infinity-control/src/settings.rs`, `WORKING.md`
- **Checked:** cargo check --workspace PASS (2 pre-existing warnings); bash -n build-live-iso.sh + fetch-upstream-apps.sh; sh -n infinity-session.sh; rc.xml XML parse; git diff --check; chroot apt simulation on extracted 26.04 rootfs with Brave index: apt-cache policy candidate brave-browser 1.101.68 / brave-keyring 1.20, apt-get install -s resolves 5 new packages only. Local chroot apt-get update blocked by this VM egress proxy, CI runner network is the real test.
- **Not checked:** new ISO QEMU desktop/taskbar screenshot, terminal exit/close-X clicks, Brave apt install in CI build, install attempt4 completion + installed reboot, real hardware.
- **Next:** push via PAT (CI cancels superseded run 76), watch CI, download release ISO verify sha256, QEMU erase install attempt4 to Finish, reboot installed disk login testu, screenshots incl taskbar/terminal/Brave apt source.

### 2026-12-31 — Increase Calamares shellprocess timeouts and add progress echoes for slow TCG
- **Agent:** code ONLY by free Gemini gemini-3.5-flash-lite agent (3,294 tokens, $0); tasked/reviewed/applied/tested by InfinityLinuxManager subagent
- **Commit:** pending
- **Changed:** (QEMU TCG evidence: install passed partition/mount/root-check/unpack 78,523 files/users/setup/target-setup, failed at infinity-final.sh 900s timeout no output, initrd 48MB generated, fstab/user/hostname correct, grubcfg/bootloader never ran so no /boot/grub; fix: final+target-setup timeout 900->3600, setup 600->1800, progress echoes in infinity-final.sh)
- **Files:** `installer/calamares/modules/shellprocess-infinity-final.conf`, `installer/calamares/modules/shellprocess-infinity-target-setup.conf`, `installer/calamares/modules/shellprocess-infinity-setup.conf`, `installer/calamares/scripts/infinity-final.sh`, `WORKING.md`
- **Checked:** YAML parse 3 confs (timeouts 3600/3600/1800); bash -n infinity-final.sh; final-script simulation on fake target (initrd present: progress echoes, skip generation, fstab verify, success)
- **Not checked:** new ISO QEMU install completion + installed reboot, real hardware
- **Next:** push, CI ISO, QEMU erase install to Finish + installed reboot login/desktop, then hardware

### 2026-12-31 — Fix Calamares shellprocess literal @@ROOT@@ bug and implement self-resolving guard
- **Agent:** code ONLY by free Gemini agents (gemini-3.5-flash-lite + gemini-3.1-flash-lite, 10,648 tokens incl. one rejected draft, $0); tasked/reviewed/applied/tested by InfinityLinuxManager subagent.
- **Commit:** pending
- **Changed:**
- Fixed Calamares shellprocess configurations (`shellprocess-infinity-root-check.conf`, `shellprocess-infinity-setup.conf`, `shellprocess-infinity-final.conf`) to pass `'${ROOT}'` instead of literal `@@ROOT@@` which caused 9% installation failures.
- Updated `infinity-root-check.sh` with a robust self-resolving guard that automatically detects target mountpoints matching `/tmp/calamares-root-*` if placeholder/empty arguments are passed.
- Explicitly disallowed root mountpoint `/` in `infinity-root-check.sh`.
- Added strict assertions in `build-live-iso.sh` to ensure no `@@` placeholders remain under Calamares config destination and all three shellprocess configs correctly reference `'${ROOT}'`.
- Cleaned up unexpanded comments in `infinity-setup.sh`.
- **Files:** `installer/calamares/modules/shellprocess-infinity-root-check.conf`, `installer/calamares/modules/shellprocess-infinity-setup.conf`, `installer/calamares/modules/shellprocess-infinity-final.conf`, `installer/calamares/scripts/infinity-root-check.sh`, `installer/calamares/scripts/infinity-setup.sh`, `build-live-iso.sh`, `WORKING.md`
- **Checked:** YAML parse of 3 shellprocess confs (commands show quoted '${ROOT}'); sh -n + dash -n root-check, bash -n build-live-iso.sh + infinity-setup.sh; guard simulation 15 cases PASS (placeholder/empty/'${ROOT}' resolve unique /tmp/calamares-root-* ext4/btrfs, none/two candidates fail-closed, duplicate mountpoint OK, EFI submount ignored, '/' rejected, tmpfs/overlay rejected, <4GiB rejected); build assert simulation PASS (clean tree incl. binary @@ bytes in PNG passes, reintroduced @@ or missing '${ROOT}' dies); grep confirms no @@ left under installer/calamares.
- **Not checked:** CI/ISO/QEMU install+reboot, real hardware.
- **Next:** push, CI, download ISO, QEMU erase install completion + installed reboot, then hardware.

### 2026-12-30 — Calamares erase-disk root partition missing: explicit layout + pre-unpack guard
- **Agent:** InfinityLinuxManager subagent (code ONLY by free Gemini agents, 16,977 tokens total incl. rejected drafts, $0; tasked/reviewed/applied/tested by subagent, NOT pushed; exec-mode quick fix by free Gemini gemini-3.5-flash-lite)
- **Commit:** pending
- **Changed:** Evidence: QEMU erase After bar EFI 512MiB + 19.5GiB free space, summary only EFI, unpackfs rsync into RAM error 11, disk left with only EFI. Fixed Calamares erase-disk omitting root partition by defining explicit partitionLayout (ext4, /, 100%, minSize 7G).
  Configured modern efi block (512MiB, /boot/efi), restricted filesystem to ext4, set swap choices to none/file (zram preference), and disabled LUKS/LVM (Infinity initramfs lacks LUKS/LVM tooling).
  Added shellprocess-infinity-root-check guard script to fail-closed before unpackfs if target root is not a valid block device or has <4GiB free space.
  Added build-live-iso.sh assertions ensuring partitionLayout configuration, script execution permissions, and exec order (mount < infinity-root-check < unpackfs). Snapshot push 1f1e84e stored new infinity-root-check.sh as 100644 (exec mode lost), so build now chmod +x all calamares scripts/*.sh immediately after copying config into rootfs, before the -x assert.
- **Files:** `installer/calamares/modules/partition.conf`, `installer/calamares/modules/shellprocess-infinity-root-check.conf`, `installer/calamares/scripts/infinity-root-check.sh`, `installer/calamares/settings.conf`, `build-live-iso.sh`, `WORKING.md`
- **Checked:** YAML parse all Calamares confs; sh -n guard; bash -n build; guard simulation tmpfs-reject + real-disk-mount accept; chmod simulation: 0644 copies of all calamares scripts/*.sh become executable after the build's chmod +x, -x assert passes
- **Not checked:** ISO build/CI/QEMU erase-disk install retest, real hardware
- **Next:** push with integration snapshot, CI, QEMU erase install: After bar + summary show EFI 512MiB + ext4 root rest-of-disk, install completes and installed system reboots; then hardware

### 2026-12-30 — CI70 QEMU faults: zram module, polkitd user/env, panel heartbeat, Flathub DNS, taskbar default
- **Agent:** InfinityLinuxManager subagent (code ONLY by free agents: Gemini gemini-3.5-flash-lite + gemini-3.1-flash-lite, 41,556 tokens total incl. rejected/revised diffs, $0; tasked/reviewed/applied/tested by subagent, NOT pushed)
- **Commit:** pending
- **Changed:** (1) zram: root cause module never loaded (initramfs copied zram but modprobe list omitted it; infinity-init assumed /sys/block/zram0). initramfs now modprobes zram+lz4; infinity-init modprobes zram itself, polls, triggers /sys/class/zram-control/hot_add (read, write fallback), mknods /dev/zram0 from sysfs major:minor if devtmpfs node missing, only sets comp_algorithm=lz4 when lz4/[lz4] token present, and mkswap/swapon still run when disksize already set but swap inactive; clear log + no disksize write if device never appears. (2) polkitd 49x code1/empty log: session waits for system-bus socket, ensures polkitd group/user + /var/lib/polkit-1,/run/polkit-1 (0700, polkitd-owned) + rules dirs, runs polkitd as polkitd user via setpriv with clean env (HOME/USER/XDG_RUNTIME_DIR/DBUS_SYSTEM_BUS_ADDRESS; previously root with desktop 0700 runtime dir), waits instead of duplicating an already-running instance, backoff cap 60s, after 5 runs <10s logs diagnostics (id, dir/bus ls, polkitd.log tail) and sleeps 300s. Build also ensures polkitd group/user/dirs in rootfs and warns if user/binary missing. (3) Panel watchdog hung once: heartbeat now written by independent 1s thread only while UI update() ran within 20s (repaint stall no longer looks hung; true hang still goes stale), watchdog grace 25->45s and stale 15->30s. (4) Flathub DNS 12 attempts: session skips add if flathub remote already present, else waits for dl.flathub.org DNS (20x15s) and skips this boot with one log if DNS never ready, max 3 attempts with log tail; build retries remote-add 3x and verifies remote present (warn only). (5) Taskbar full-width: default was already smooth in code but seeded settings.conf omitted taskbar_style; seed now explicit taskbar_style=smooth, load_prefs normalizes case/whitespace (classic only if exactly classic), session logs effective style + raw setting, panel eprintlns style at start and on change.
- **Files:** `rust-os/crates/infinity-init/src/main.rs`, `rust-os/boot/initramfs-init.sh`, `rust-os/desktop/infinity-session.sh`, `build-live-iso.sh`, `rust-os/crates/infinity-desktop/src/bin/infinity-panel.rs`, `rust-os/crates/infinity-desktop/src/system.rs`, `WORKING.md`
- **Checked:** cargo test -p infinity-init 3/3 (size cap, lz4 token, major:minor); cargo test -p infinity-desktop --lib 11/11 (incl. taskbar_style normalize); cargo check --workspace PASS (2 pre-existing panel warnings); sh -n session+initramfs, bash -n build, rc.xml parse PASS; dash simulation of Flathub block with stub flatpak/getent: already-present skip, DNS-fail single skip log, DNS-ok add — all PASS.
- **Not checked:** ISO build/CI/QEMU retest (zram swap active, polkitd staying up + auth, heartbeat under load, Flathub in QEMU net, pill visual), real hardware.
- **Next:** push with integration snapshot, CI, download ISO, QEMU: check /proc/swaps zram0, polkitd single instance/no loop, taskbar style effective=smooth log + floating pill screenshot, Flathub log single line.

### 2026-12-30 — CI run 69 fix: Qt 6.10 Wayland plugin renamed to libqwayland.so
- **Agent:** Gemini free agent via InfinityLinuxManager subagent (code only by free agent, $0; not pushed)
- **Commit:** pending
- **Changed:** CI 69 (0b5c2e7) died in install_calamares_config: build assert + launcher preflight only accepted pre-6.10 libqwayland-generic/egl.so; resolute libqt6waylandclient6 6.10.2 ships platforms/libqwayland.so (qt6-wayland Depends on it, so it was in rootfs). Both checks now accept libqwayland.so first, old names fallback; split malformed die/cal_found=0 line. NMClient/system-connections annotations were non-fatal network-manager postinst noise in chroot, not the failure.
- **Files:** `build-live-iso.sh`, `rust-os/desktop/infinity-install-gui.sh`, `WORKING.md`
- **Checked:** bash -n both scripts; dpkg-deb -c on resolute qt6-wayland 6.10.2-4 (no platforms plugin, Depends libqt6waylandclient6) and libqt6waylandclient6 6.10.2+dfsg-7 (ships platforms/libqwayland.so); CI log ci-build-log.txt at 87e2120 tail shows exact die.
- **Not checked:** CI rerun, QEMU, hardware (not pushed yet).
- **Next:** Push, watch CI/QEMU, then hardware installer test.

### 2026-12-30 — Services-robust session merge + Calamares Wayland segfault fix
- **Agent:** InfinityLinuxManager subagent (code ONLY by free agents: Gemini gemini-3.5-flash-lite + OpenRouter nvidia/nemotron-3-ultra-550b-a55b:free, 46,201 tokens total incl. one empty reasoning-burned call, $0; tasked/reviewed/tested by subagent, NOT pushed)
- **Commit:** pending (snapshot push by parent)
- **Changed:** (1) Merged services-robust `infinity-session.sh` diff (was the one conflicting file) into the session-robust script, preserving cap_log/watchdog: NM per-restart rfkill/radio waiter + backoff reset after >=60s run, polkitd/packagekitd supervised backoff (+--disable-timer, missing warnings), udisksd exponential backoff, gvfs monitor/gvfsd supervised, flatpak Flathub remote-add retry 12x30s; cap_log added before each newly supervised daemon. (2) Calamares segfault (QEMU 21b574f: absolute WAYLAND_DISPLAY=/run/user/1000/wayland-0, then xcb 'Cannot open display :0', MESA-EGL/ZINK fail, os-prober 3.5min timeout): launcher now exports WAYLAND_DISPLAY as relative basename + XDG_RUNTIME_DIR=dirname for all discovery paths (Qt wayland plugin resolves relative name under runtime dir; 0700 uid1000 dir never chmodded, root traverses), unsets DISPLAY/XAUTHORITY on Wayland (no xcb fallback), QT_QPA_PLATFORM=wayland exact, software rendering (LIBGL_ALWAYS_SOFTWARE/QT_QUICK_BACKEND/QSG_RHI_BACKEND/QT_OPENGL=software, llvmpipe), C.UTF-8 locale fallback, Qt Wayland plugin preflight (libqwayland-generic/egl.so; missing -> log + exit 78/TUI fallback, PLUGIN= in DEBUG). grubcfg GRUB_DISABLE_OS_PROBER=true (dual-boot detection sacrificed); partition.conf comment only (no os-prober key in that module). Build assert tightened to exact plugin .so names + dpkg-query qt6-wayland installed.
- **Files:** `rust-os/desktop/infinity-session.sh`, `rust-os/desktop/infinity-install-gui.sh`, `installer/calamares/modules/grubcfg.conf`, `installer/calamares/modules/partition.conf`, `build-live-iso.sh`, `WORKING.md`
- **Checked:** `sh -n`+`bash -n` session + launcher, `bash -n build-live-iso.sh` (bash script; sh -n fails pre-existing), YAML parse grubcfg+partition
- **Not checked:** ISO build/CI/QEMU Calamares window + install retest, real hardware Wi-Fi/mount/polkit supervision runtime
- **Next:** snapshot push, CI, download ISO, QEMU: Calamares window must appear (DEBUG WAYLAND_DISPLAY=wayland-0 relative, PLUGIN path set), full install + reboot; then hardware

### 2026-12-30 — Calamares display fix round: package/plugin asserts
- **Agent:** InfinityLinuxManager subagent (code by free Gemini gemini-3.5-flash-lite, 3207 tokens; reviewed/applied/tested by subagent, not pushed; launcher display-env fix owned by a parallel agent)
- **Commit:** pending
- **Changed:** QEMU debug of the installer ISO: Calamares modules loaded (8 view steps, partition scan found /dev/vda) but no window appeared — `Cannot open display ":0"` after sudo lost the Wayland runtime env, Qt fell back to xcb/XWayland auth, then segfault; that launcher fix is the parallel agent's `infinity-install-gui.sh` change, not this entry. This slice hardens the build so the pieces Calamares needs cannot silently be missing: core packages now explicitly include smartmontools (smartctl; already a calamares Depends), libqt6svg6 (Qt SVG icon engine; not a calamares Depends), qml6-module-qtquick + qml6-module-qtquick-window (slideshow/QML; calamares-data Depends), xkb-data (package instead of host-copy fallback), console-setup (ckbcomp keyboard preview), btrfs-progs (calamares Recommends, skipped by --no-install-recommends). Rootfs cache marker bumped packages-ready-v2 -> v3 so a cached rootfs cannot skip the new packages, and `install_calamares_config()` now fail-closed asserts smartctl/ckbcomp/mkfs.btrfs, the Qt Wayland platform plugin, Qt SVG support, the QtQuick QML module and xkb rules. Reviewed, no change: `modules-search: [local]` (modules demonstrably loaded), branding slideshow QML (`import QtQuick 2.0` + `calamares.slideshow 1.0`, slideshowAPI 2, exec-only), and the `org.freedesktop.locale1` warning (non-fatal; no systemd-localed by design, locale/keyboard fall back to xkb-data + /etc/default/keyboard).
- **Files:** `build-live-iso.sh`, `WORKING.md` (parallel agent: `rust-os/desktop/infinity-install-gui.sh`)
- **Checked:** `bash -n build-live-iso.sh`, `sh -n rust-os/desktop/infinity-session.sh`, YAML parse of settings.conf + 18 module confs + branding.desc (21 files), assert-block simulation against a fake rootfs (present + missing cases)
- **Not checked:** ISO build, CI, QEMU Calamares window/install retest, real hardware, LUKS UI
- **Next:** integrate the parallel launcher display fix, push, CI, download ISO, QEMU install test (Calamares window must appear), then hardware

### 2026-12-30 — Calamares GUI installer + Ubuntu Base 26.04.1 pinned bootstrap
- **Agent:** InfinityLinuxManager (code by free API-key agents; reviewed/integrated/tested by InfinityLinuxManager)
- **Commit:** pending
- **Changed:** Made Calamares GUI installer primary via desktop icon, Start menu, and native desktop Installer app launch `/usr/bin/infinity-install-gui` (`rust-os/desktop/infinity-install-gui.sh`), which uses config in `/etc/calamares` (branding infinity, no calamares-settings-ubuntu-common). Added fail-closed fallback to existing whiptail TUI `/usr/bin/infinity-install` (runnable via sudo) if Calamares is missing or fails to start (<10s). Sequence: welcome/locale/keyboard/partition/users/summary; exec partition, mount, unpackfs from `/mnt/live-ro`, machineid, fstab, locale, keyboard, localecfg, shellprocess `infinity-setup` (dontChroot, seeds `/etc/skel` from live `.config` before removeuser), removeuser live, users, networkcfg, hwclock, shellprocess `infinity-target-setup` (chroot `/usr/lib/infinity/infinity-setup`: desktop-user, narrow sudoers allowlist+visudo, live strip safety net, setuid, NM/polkit strip, installer entry + `/etc/calamares` removal), shellprocess `infinity-final` (dontChroot remainder: NM system-connections strip, initramfs -c fallback if missing, verify vmlinuz+initrd), grubcfg, bootloader (GRUB, `efiBootLoaderId InfinityLinux`, `installEFIFallback true`, ESP `/boot/efi`), umount, finished reboot via `infinity-power`. Retained infinity-init PID 1 + labwc (no systemd, casper, displaymanager module, or logind). Pinned bootstrap to `ubuntu-base-26.04.1-base-amd64.tar.gz` from cdimage.ubuntu.com with sha256 `a496a960472ce474a59590b8987d3a1135d3cbef1991f3b1abe8cacfea8bf85a`, cached + verified fail-closed (no debootstrap fallback, `DISTRO_SUITE=resolute`). Added core packages (udev, xdg-desktop-portal+wlr, upower, brightnessctl, wireless-regdb, bash-completion, nano) and promoted installer tools core-fail (gdisk, parted, dosfstools, fdisk, efibootmgr, initramfs-tools, grub-*, calamares, qt6-wayland, squashfs-tools, e2fsprogs, locales) with packages-ready-v2 marker, asserted labwc 0.9.x, and wrote `package-manifest.txt` to rootfs `/etc/infinity` and ISO root. Kept pinned mainline kernel 7.3.9 (not linux-generic) for reproducibility and existing Limine + custom initramfs/splash design.
- **Files:** build-live-iso.sh, installer/calamares/** (settings.conf, branding/infinity/{branding.desc,slideshow.qml}, modules/*.conf incl shellprocess-infinity-target-setup.conf, scripts/{infinity-setup.sh,infinity-final.sh}), rust-os/desktop/{infinity-install-gui.sh,infinity-setup.sh}, rust-os/crates/infinity-desktop/src/apps.rs, WORKING.md, README.md
- **Checked:** bash -n build-live-iso.sh, sh -n launcher+setup scripts, bash -n calamares scripts, YAML parse of all calamares conf/branding, cargo check (see integrator report), git diff --stat
- **Not checked:** ISO build, CI, QEMU install run, real hardware, Wi-Fi, LUKS UI, BIOS efivars bind
- **Next:** push, CI, download ISO, QEMU install test, then hardware

### 2026-12-29 — QEMU loop fix: panel abort on window open, udisksd loop, smooth default
- **Agent:** InfinityLinuxManager (code by free API-key agent Gemini gemini-3.5-flash-lite, 3836 tokens; reviewed/applied/tested/pushed by InfinityLinuxManager)
- **Commit:** pending (after fix3 `a654c6b`, CI run 63 green, release ISO QEMU-tested locally)
- **Changed:** QEMU screenshot test of the released ISO found the real taskbar-disappears root cause: `infinity-panel` aborted (status 134, watchdog loop) when a window opened because `windows.rs` lacked `event_created_child!` specialization for `zwlr_foreign_toplevel_manager_v1` toplevel event (opcode 0 creates handle child; panic=abort kills panel). Added specialization. udisksd respawned every 2s because it daemonized and later instances could not acquire the D-Bus name: run `--no-debug` foreground, create `/run/udisks2` + `/var/lib/udisks2`, log exit code/duration, 5s backoff on fast failure. Smooth floating taskbar is now the default when `taskbar_style` is absent (classic still selectable in Settings/panel menu).
- **Files:** `rust-os/crates/infinity-desktop/src/windows.rs`, `rust-os/crates/infinity-desktop/src/system.rs`, `rust-os/crates/infinity-control/src/settings.rs`, `rust-os/desktop/infinity-session.sh`, `WORKING.md`
- **Checked:** cargo check workspace PASS, desktop tests 10/10, sh -n session PASS; QEMU retest after CI/release.
- **Not checked:** real hardware.
- **Next:** CI, download ISO, QEMU screenshots desktop + terminal open (taskbar must stay), Baig hardware retest.

### 2026-12-29 — Wi-Fi panel Connect clipped + rfkill permission + connect retry
- **Agent:** InfinityLinuxManager subagent (code by free API-key agents: Gemini gemini-3.5-flash + gemini-3.5-flash-lite, NaraRouter mistral-medium-free attempt rejected; reviewed/applied/tested by subagent, not pushed)
- **Commit:** pending
- **Changed:** Network popup height 438->560 (session clamp to taskbar-24, floor 360) and dynamic network-list height reserving the selected-network footer so Connect/Cancel always fit at 1366x768 and smaller; rfkill: netdev group created in rootfs, live user in netdev/plugdev, udev rule 70-infinity-rfkill.rules (misc/rfkill GROUP=netdev MODE=0660), session root chgrp/chmod /dev/rfkill once, Settings no longer surfaces raw rfkill permission error (nmcli radio via root NetworkManager is authoritative); connect(): best-effort rfkill unblock + radio on, password only via nmcli --ask stdin, one retry after deleting stale profiles + rescan, saved-profile failure deletes stale profile and asks for password; taskbar network rescan 20s->8s so tray globe/Wi-Fi glyph and SSID update promptly.
- **Files:** `rust-os/crates/infinity-desktop/src/bin/infinity-panel.rs`, `rust-os/crates/infinity-desktop/src/network.rs`, `rust-os/crates/infinity-control/src/settings.rs`, `rust-os/desktop/infinity-session.sh`, `build-live-iso.sh`, `WORKING.md`
- **Checked:** reviewer cargo check + shell syntax + rc.xml parse (see slice report); hardware retest pending.
- **Not checked:** real Wi-Fi hardware connect, rfkill on laptop, panel layout on display.
- **Next:** boot ISO on laptop, connect at 1366x768, verify Connect visible, Settings Turn Wi-Fi on has no rfkill error, tray glyph switches to Wi-Fi + SSID.

### 2026-12-29 — fix3 integration prep (boot + taskbar/smooth + mount + icons/Brave + FM glass)
- **Agent:** InfinityLinuxManager integrator (code only by Baig free agents in the 5 slices; integrator merged/reviewed/tested mechanically, no code authored, not pushed — Wi-Fi slice merges after)
- **Commit:** `pending` (integration prep on OS `724822c` + File Manager `a0d96cd`, both verified = remote main)
- **Changed:** Merged 5 slices: boot splash continuous animation/text suppression; labwc taskbar vanishing fix (guarded windowRules + reconfigure watchdog) + smooth floating pill/high-contrast palettes; disk mount without password (udisks2 mount-class polkit rule live+installed, plugdev, GVfs automounter, FM mount-button contrast); menu icons everywhere + Brave dark strip + real Infinity Terminal icon (PNG/b64/SVG/hicolor); File Manager glass actually applying from Settings (opaque/glass + 60-95% opacity, single alpha layer). Only conflict was WORKING.md top entry (boot/taskbar/icons stacked verbatim); session/panel/build/install and FM paint/theme/win hunks were disjoint and applied cleanly.
- **Files:** see slice entries below + mount/fmglass patches (OS 17 files incl. new terminal SVG; FM 6 files)
- **Checked:** `cargo check --workspace` PASS (2 pre-existing panel warnings); `cargo test -p infinity-desktop --lib` 10/10; Settings FM-glass tests 3/3; FM `cargo test` 47/47 (stub pkg-config for missing GTK dev .pc, /tmp only); `sh -n` POSIX scripts + `bash -n` bash scripts PASS; rc.xml + terminal SVG XML parse PASS; terminal PNG identical to icons slice; `git diff --check` clean.
- **Not checked:** real hardware (boot splash/Esc, taskbar under Brave/Settings after reconfigure, smooth pill light/dark, disk mount, Wi-Fi, FM glass, Brave strip, menu/terminal icons), QEMU/CI ISO build, installed reboot.
- **Next:** merge Wi-Fi slice, push OS + FM, CI/QEMU, Baig hardware retest.

### 2026-12-29 — Boot splash continuous animation + text suppression
- **Agent:** InfinityLinuxManager subagent (code by free agents: Gemini gemini-3.5-flash, NaraRouter mistral-medium-free; reviewed/tested by subagent, not pushed)
- **Commit:** `pending`
- **Changed:** Splash paints full dark-black screen, bright art/ring (no dim), reasserts raw tty + sleep pacing so ring keeps revolving, Esc toggles boot text, cleanup leaves black. Printk stays quiet across initramfs→session handoff; session splash runs through udev/services/compositor start and stops only at login gate; session/init/udev text goes to boot log + serial, not tty0; infinity-init starts session before udev-rs, redirects udev-rs output, does not remount over existing /run; live+installed cmdline loglevel=3, udev log priority 3, cursor off.
- **Files:** `rust-os/boot/infinity-splash.sh`, `rust-os/boot/initramfs-init.sh`, `rust-os/boot/initramfs-tools/scripts/init-bottom/infinity-splash`, `rust-os/boot/limine.conf`, `rust-os/crates/infinity-init/src/main.rs`, `rust-os/desktop/infinity-session.sh`, `rust-os/desktop/infinity-install.sh`, `WORKING.md`
- **Checked:** `sh -n` splash/initramfs/session/init-bottom, `bash -n` installer, `cargo check -p infinity-init`, PTY splash test (frames advance, Esc both ways, survives termios reset, black cleanup).
- **Not checked:** Real hardware, QEMU, ISO build, installed reboot.
- **Next:** Integrate with other fix3 slices, CI/QEMU, Baig hardware boot photo.

### 2026-12-29 — fix labwc taskbar vanishing under Brave/Settings, harden panel window rules, smooth pill styling & palette cache
- **Agent:** InfinityLinuxManager subagent (code only by Baig free agents: Gemini gemini-3.5-flash-lite, NaraRouter mistral-medium-free; reviewed/applied/tested by subagent)
- **Commit:** pending (uncommitted in taskbar clone, not pushed)
- **Changed:** Guarded all 10 shell windowRules with `If query omnipresent=no` sentinels to prevent bare `ToggleAlwaysOnTop`/`ToggleOmnipresent`/`ToggleAlwaysOnBottom` from flipping layer/omnipresent off during settings reconfigure; moved `MoveTo`/`ResizeTo`/`Raise` outside the guard. Added panel watchdog to stamp labwc config files before reconfigure (rc.xml, environment, themerc-override, Infinity themerc) with debounced panel restart, ensuring reconfigures don't trigger crash backoffs. Set panel windows to `WindowLevel AlwaysOnTop`. Implemented smooth complete floating pill with 12px side/6px vertical margins, radius half height, layered visible shadow, top highlight, and 1.5 border_strong. Added smooth-only high-contrast light/dark palettes (panel_acrylic alpha 245, visible borders) while keeping classic palette and classic bar unchanged. Updated palette cache to be smooth-aware for taskbar-only (popups remain classic); light/smooth changes now reapply palette and request repaint. Added WCAG contrast tests including panel_acrylic composited over black/white and classic exact values.
- **Files:** rust-os/desktop/labwc/rc.xml, rust-os/desktop/infinity-session.sh, rust-os/crates/infinity-desktop/src/theme.rs, rust-os/crates/infinity-desktop/src/bin/infinity-panel.rs, WORKING.md
- **Checked:** cargo check --workspace PASS (2 pre-existing panel warnings); cargo test -p infinity-desktop --lib PASS 10/10 incl. test_smooth_palette_contrast_and_classic; rc.xml XML parse + placeholder substitution + guard simulation PASS (10 shell rules, layer+omnipresent stay on after 3 rule applications, no bare Toggle); sh -n infinity-session.sh PASS; watchdog debounce simulation PASS
- **Not checked:** real hardware/labwc runtime (If action inside windowRule, reconfigure behaviour, pill visuals), QEMU/CI ISO
- **Next:** integrator merge, push, CI, Baig hardware test open Brave/Settings apply theme/pointer, toggle smooth/light/classic

### 2026-12-29 — Menu icons, Brave white strip, real Infinity Terminal icon
- **Agent:** InfinityLinuxManager subagent (code by free API-key agents only: Gemini gemini-3.5-flash-lite, NaraRouter mistral-medium-free; reviewed/applied/tested by subagent, uncommitted, not pushed)
- **Commit:** pending (icons slice clone)
- **Changed:** desktop right-click menu: every row now has a real visible coloured 18px icon (was blank for Remove/Back via `_ => {}`, wrong refresh glyph for Add-app rows); Add-app rows show each app's real icon texture with glyph fallback; light/dark contrast detail colour. Panel menus: Bluetooth and volume/mute icons added (were MenuIcon::None), pin rows show Pin vs Unpin correctly with distinct glyphs. Brave: wrapper forces `--force-dark-mode` unless OS theme is light + managed BrowserThemeColor policy, so Brave's tab/title strip is dark under the labwc titlebar instead of white; sandbox unchanged. Infinity Terminal: new real terminal artwork (dark window, titlebar dots, green `>_` prompt) as bundled PNG+b64 (desktop/taskbar/Start/terminal window), scalable SVG + PNGs at 16/24/32/48/64/96/128/256 in hicolor under `infinity-terminal` and generic `utilities-terminal` alias (File Manager/Settings/GTK lookup, labwc titlebar/Alt+Tab via app_id), desktop entry Categories=System;TerminalEmulator; + StartupWMClass + Keywords.
- **Files:** `rust-os/crates/infinity-desktop/src/main.rs`, `rust-os/crates/infinity-desktop/src/bin/infinity-panel.rs`, `build-live-iso.sh`, `rust-os/crates/infinity-desktop/assets/infinity-terminal.png` (+`.b64`, new `.svg`), `WORKING.md`
- **Checked:** `cargo check -p infinity-desktop` pass; `cargo test -p infinity-desktop --lib` 9/9 pass; `bash -n build-live-iso.sh`; rc.xml + terminal SVG XML parse; Brave wrapper simulated dark/light/missing-settings (force-dark only when not light) and policy JSON parses; terminal icon install block simulated in fake rootfs: SVG + all 8 PNG sizes + utilities-terminal aliases created (PIL resize fallback when no SVG rasterizer); b64 roundtrip; terminal icon preview checked at 16-256px.
- **Not checked:** UI on a display/hardware (menu rendering, Brave strip on real Brave profile, labwc titlebar icon); full ISO build.
- **Next:** integrate with other fix slices, push, CI ISO, hardware retest right-click menu + Brave + terminal icon everywhere.

### 2026-12-28 — Boot animation fix (splash actually shows live + installed)
- **Agent:** InfinityLinuxManager subagent (code by free API-key agents: Gemini gemini-3.5-flash/flash-lite, NaraRouter mistral-medium-free; reviewed/applied/tested by subagent, not pushed)
- **Commit:** pending (boot-work copy, staged mega-fix preserved)
- **Changed:** diagnosis: splash silently exited on 0x0/small tty size before fbcon/DRM, callers kill-0 after 0.2s then suppressed tty0+printk forever, no ready handshake, display modules loaded after splash, rm/setsid missing in live initramfs, session stopped splash 3s after labwc launch, installed init-top/init-bottom silent paths. Fix: default 80x25 + compact layout instead of exit, size re-check, ready file after first frame, callers wait for ready and fail-safe to visible text + restore printk, modules (drm/simpledrm/i915/...) before splash, setsid launch, Esc toggle kept, centred Infinity icon + name + circular revolving ring, stop before switch_root (live) / init-bottom (installed) / before compositor (session), consoleblank=0 Limine+GRUB, no Plymouth, serial ttyS0 markers preserved.
- **Files:** rust-os/boot/infinity-splash.sh, rust-os/boot/initramfs-init.sh, rust-os/boot/limine.conf, rust-os/boot/initramfs-tools/hooks/infinity-splash, rust-os/boot/initramfs-tools/scripts/init-top/infinity-splash, rust-os/boot/initramfs-tools/scripts/init-bottom/infinity-splash, rust-os/desktop/infinity-session.sh, rust-os/desktop/infinity-install.sh, build-live-iso.sh, WORKING.md
- **Checked:** sh -n all POSIX scripts, bash -n build+installer, PTY sim: 0x0 dummy VT now draws full splash+ready, 80x25 full, 40x10 compact, Esc to text and back, disabled cmdline logs+exits, stop removes pid/ready, prereqs exit 0, ANSI snapshot layout centred
- **Not checked:** real hardware live/installed boot, QEMU/CI ISO build, fbcon takeover timing, Esc on real keyboard
- **Next:** parent review, merge with staged mega-fix, push, CI QEMU serial check, Baig hardware screenshots live+installed

### 2026-12-28 — Mega-fix integration (taskbar, network, desktop/terminal, files, polish)
- **Agent:** InfinityLinuxManager integrator (code by free API-key agents + Freebuff; integrator merged/reviewed/tested/pushed only)
- **Commit:** pending
- **Changed:** Merged the five worker rounds below into one tree. Desktop reconciliation: custom DeskItems (remove/add/drag/resize, desktop_icons.conf) are canonical; ~/Desktop files sync in as items (new files appear, deleted Desktop-path items prune), templates create via the atomic files-agent path and add an icon, terminal-here covers target folder/file-parent/Trash/Desktop, light menus kept. Polish: Settings focus rings, live menu theme, Start icon decode fix, terminal-here. Login/boot round was blocked with no changes and is excluded pending Baig approval.
- **Files:** see worker entries below
- **Checked:** see integration report (cargo check/test, rc.xml parse, shell syntax)
- **Not checked:** real hardware (taskbar/pill/Start drag, Wi-Fi connect, desktop drag/resize, templates, USB automount, light menus)
- **Next:** Baig hardware test of the new ISO; login/boot round after approval.

### 2026-12-28 — Taskbar disappearing root-cause fix, floating smooth pill, expandable Start, drag reorder
- **Agent:** InfinityLinuxManager subagent (code by free Gemini gemini-3-flash-preview; reviewed/applied/tested by agent)
- **Commit:** pending (uncommitted in isolated clone, not pushed)
- **Changed:** Removed `matchOnce="yes"` from all shell window rules (labwc docs: matchOnce applies only to the FIRST instance, so watchdog-restarted taskbar and later popups got no pinning/always-on-top/omnipresent — taskbar disappeared behind apps); desktop window height now excludes taskbar strip (`@DESKTOP_H@`); taskbar rule adds Raise; transparent eframe clear colour for all panel windows so smooth pill sides are truly transparent; smooth pill 16x7 margins radius 21 with layout inside pill; expandable Start menu (Expand/Collapse, 536x486 <-> 760x640, 4 <-> 6 columns, persisted `start_menu_expanded`, always-expanded transparent window, card drawn bottom-centre); drag-to-reorder pinned taskbar icons persisted to pinned.conf; heartbeat includes pid.
- **Files:** `rust-os/desktop/labwc/rc.xml`, `rust-os/desktop/infinity-session.sh`, `rust-os/crates/infinity-desktop/src/bin/infinity-panel.rs`, `rust-os/crates/infinity-desktop/src/system.rs`, `WORKING.md`
- **Checked:** cargo check --workspace PASS (2 warnings: deprecated allocate_ui_at_rect, pre-existing ToastApp accent), rc.xml parse + placeholder/rule simulation PASS, sh -n session PASS, drag-reorder formula simulation PASS.
- **Not checked:** real hardware/labwc runtime, visual pill, drag feel, Start resize anchoring.
- **Next:** Baig hardware test: open/maximize apps, restart panel, toggle smooth, expand Start, drag pinned icons.

### 2026-12-28 — Fix Wi-Fi connection UI and nmcli integration
- **Agent:** mistral-medium-free via NaraRouter (Baig free key)
- **Commit:** `pending`
- **Changed:** Layout, selection retention, autofocus, Enter/Escape handling, password validation, nmcli profile management, security UI, tray/quick panel icons, Ethernet labels, and secret handling.
- **Files:** `network.rs`, `infinity-panel.rs`
- **Checked:** `cargo check -p infinity-desktop` passes; unit tests for parsing, validation, and redaction.
- **Not checked:** Real Wi-Fi hardware, visual layout, enterprise AP, `nmcli --ask` stdin prompt on live ISO.
- **Next:** Baig hardware test: screenshot + connect secured AP, wrong password retry, forget.

### 2026-12-28 — Desktop Interaction, Terminal Keybinds, and Icon Refinement

* **Agent:** InfinityLinuxManager (Gemini Flash-lite/Flash)
* **Commit pending:** Yes
* **Changed:** Resolved issues #2, #4 (desktop), #11, and light right-click menus. Implemented "Open Terminal here" via `INFINITY_TERMINAL_CWD` and `BackendSettings`. Fixed `Ctrl+C/V/X/U` input handling by distinguishing `egui-winit` Copy events from manual keybindings. Integrated desktop icon persistence (`desktop_icons.conf`), drag/resize handles, and configuration migration. Corrected `infinity-terminal.png` transparency/premultiplication and added it to `hicolor` paths.
* **Files:**
    * build-live-iso.sh
    * rust-os/crates/egui_term/src/backend/mod.rs
    * rust-os/crates/egui_term/src/backend/settings.rs
    * rust-os/crates/egui_term/src/bindings.rs
    * rust-os/crates/egui_term/src/view.rs
    * rust-os/crates/infinity-desktop/assets/infinity-terminal.png
    * rust-os/crates/infinity-desktop/src/apps.rs
    * rust-os/crates/infinity-desktop/src/icons.rs
    * rust-os/crates/infinity-desktop/src/main.rs
    * rust-os/crates/infinity-desktop/src/terminal.rs
    * rust-os/crates/infinity-desktop/src/theme.rs
    * WORKING.md
* **Checked:** `cargo check workspace`, `cargo test egui_term` (8), `cargo test infinity-desktop` (4+1), `bash -n`, icon pixel statistics.
* **Not checked:** Hardware UI integration, Wayland scaling behavior, visual aesthetics of light menus, and fine-tuning drag-and-drop tactile feel.
* **Next:** Finalize Wayland display scaling, implement multi-monitor drag support, and perform full-system integration test on live ISO.

### 2026-12-28 — desktop polish, templates, terminal-here, gvfs volume monitor and file manager icon
- **Agent:** Freebuff / Gemini (via InfinityLinuxManager)
- **Commit:** `pending`
- **Changed:** Added gvfs and gvfs-backends to core rootfs packages for robust udisks2 volume monitoring. Seeded live user home with full XDG directories and standard templates (Text, Markdown, HTML, Shell Script). Added desktop context menu / file manager "Open Terminal Here" integration. Fixed file manager icon pipeline with rsvg-convert fallback to bundled shining-blue assets/files.png. Added IconKind::Files preference mapping.
- **Files:** `build-live-iso.sh`, `crates/infinity-desktop/src/main.rs`, `crates/infinity-desktop/src/theme.rs`, `crates/infinity-desktop/src/icons.rs`, `crates/infinity-desktop/src/bin/infinity-terminal.rs`, `crates/infinity-desktop/assets/files.png`, `WORKING.md`
- **Checked:** Reviewer to run `cargo test` and `sh -n` (do not claim pass).
- **Not checked:** Hardware USB boot or live ISO execution.
- **Next:** Build the live ISO and test on target hardware / VM.

### 2026-12-27 — Shining-blue File Manager icon end-to-end
- **Agent:** OSBuilder (free model glm-5.3-flash-free via NaraRouter designed/wrote; OSBuilder reviewed/applied/tested)
- **Commit:** uncommitted; follow-up push after CI run 60
- **Changed:** File Manager icon is now the shining-blue frosted-glass folder (vivid azure/cobalt gradients, gloss shine sweep, cyan rim) in infinity-file-manager.svg (same folder paths, viewBox 217 210 600 600); window icon falls back to the hicolor icon name in the ISO layout; build-live-iso.sh rasterizes the SVG to 512/256 hicolor PNGs with rsvg-convert so the PNG-only shell (desktop/taskbar/Start) shows it; CI installs librsvg2-bin
- **Files:** build-live-iso.sh, .github/workflows/build-live-iso.yml, WORKING.md (and in the File Manager repo: infinity-file-manager.svg, rs/src/win.rs)
- **Checked:** SVG XML-valid; folder path data unchanged; test-rendered to PNG and visually verified shining blue; shell syntax check; win.rs parse-checked with rustfmt; gtk 0.18 set_icon_name/set_icon_from_file signatures verified in registry source (cargo check blocked in VM by missing gdk-pixbuf-2.0 pkg-config / GTK dev libs, pre-existing environment gap)
- **Not checked:** live ISO/taskbar rendering; GTK SVG pixbuf loader in rootfs; bundled fallback assets/files.png still old artwork (binary, not snapshot-pushable)
- **Next:** push after CI run 60, verify on next ISO

### 2026-12-27 — infinity-lock login/lock screen enhancement
- **Agent:** OSBuilder via Baig free models only (Gemini 3.5 Flash; NaraRouter mistral-medium-free small fix)
- **Commit:** `pending`
- **Changed:** infinity-lock login/lock screen enhancement on top of unpushed Win11 modernization: power menu now Sleep (UPower Suspend via zbus, refused with notice on live USB incl. normal lock via is_live_boot), Lock (clears password, notice), Restart/Shut down via existing infinity-power helper; keyboard Up/Down+Enter+Esc for menu, Esc clears password; prominent full-width Sign in/Unlock button under password box and live Enter Desktop button with hover ring/lighten, press pulse (also on Enter key), busy spinner; bigger clock with shadow + frosted date pill; blinking caret, hover/focus states; 480ms success transition (slide up + fade to blurred wallpaper, Welcome hint) only after PAM success or live Enter/click; live click-anywhere (except power menu) enters desktop. Preserved: PAM fail-closed, live Enter/click, installed password required, exit codes 0/2, ext-session-lock, US keyboard.
- **Files:** rust-os/crates/infinity-desktop/src/bin/infinity-lock.rs, WORKING.md
- **Checked:** cargo check -p infinity-desktop and cargo check --workspace (rust-os/Cargo.toml) pass (pre-existing panel dead-code warning only); rustfmt --check on touched file fails but file was already not rustfmt-clean before this change, left unformatted to avoid churn.
- **Not checked:** runtime on display/QEMU/hardware (animations, hover, UPower sleep, power actions, PAM login, live gate), visual layout at 720p/1080p.
- **Next:** parent review/push with Win11 modernization; Baig live-ISO + installed check of login, sleep, restart/shutdown.

### 2026-12-27 — Plymouth-like boot splash
- **Agent:** OSBuilder via Baig free models only (Gemini 3.5 Flash; NaraRouter draft rejected)
- **Commit:** `pending`
- **Changed:** Added POSIX sh ANSI animator (infinity-splash.sh) with blue infinity-loop outline, shining point, fading trail, title, progress bar, hint; Esc toggles splash ↔ boot-log text view; run/stop/enabled subcommands; disabled via cmdline flags; fail-safe exit. Integrated into initramfs (initramfs-init.sh), live ISO (build-live-iso.sh), session (infinity-session.sh), and installer (infinity-install.sh). Added initramfs-tools hooks/scripts for installed systems. Updated limine.conf and GRUB defaults.
- **Files:** rust-os/boot/infinity-splash.sh, rust-os/boot/initramfs-init.sh, rust-os/boot/limine.conf, rust-os/boot/initramfs-tools/hooks/infinity-splash, rust-os/boot/initramfs-tools/scripts/init-top/infinity-splash, rust-os/boot/initramfs-tools/scripts/init-bottom/infinity-splash, rust-os/desktop/infinity-session.sh, rust-os/desktop/infinity-install.sh, build-live-iso.sh, WORKING.md
- **Checked:** dash -n/sh -n on all POSIX scripts; bash -n on build-live-iso.sh + infinity-install.sh; pty simulation (80x24, dash): frames render ANSI, Esc toggles views, stop exits cleanly, cursor restored; cmdline matrix (enabled/disabled); installer GRUB/copy block (idempotent, quiet → quiet splash loglevel=4); initramfs-tools prereqs exit 0.
- **Not checked:** Real ISO/QEMU/hardware boot, busybox ash runtime, Esc on real VT, update-initramfs hook on installed system, GRUB boot, visual on laptop, CI serial log.
- **Next:** Parent pushes with Win11 modernization; CI QEMU boot must grep session lines on serial; Baig live-ISO check splash + Esc toggle; installed-boot check after installer run.

### 2026-12-27 — Win11 modernization
- **Agent:** OSBuilder via Baig free models/Freebuff only
- **Commit:** pending
- **Changed:** matchOnce shell windowRules fixing taskbar disappearing; desktop label pill removed; smooth secondary taskbar style; Win11 acrylic menus/dialogs with real check/toggle icons replacing dots; full taskbar right-click; globe/WiFi tray icon; blank icon fixes; per-component theme settings for all components; modern login/lock; nmcli password via stdin.
- **Files:** `WORKING.md`, `rust-os/crates/infinity-control/src/bin/infinity-polkit-agent.rs`, `rust-os/crates/infinity-control/src/lib.rs`, `rust-os/crates/infinity-control/src/settings.rs`, `rust-os/crates/infinity-desktop/src/apps.rs`, `rust-os/crates/infinity-desktop/src/bin/infinity-lock.rs`, `rust-os/crates/infinity-desktop/src/bin/infinity-panel.rs`, `rust-os/crates/infinity-desktop/src/icons.rs`, `rust-os/crates/infinity-desktop/src/main.rs`, `rust-os/crates/infinity-desktop/src/network.rs`, `rust-os/crates/infinity-desktop/src/system.rs`, `rust-os/crates/infinity-desktop/src/terminal.rs`, `rust-os/crates/infinity-desktop/src/theme.rs`, `rust-os/desktop/infinity-session.sh`, `rust-os/desktop/labwc/rc.xml`
- **Checked:** cargo check workspace pass; rc.xml parse; sh -n
- **Not checked:** runtime/hardware
- **Next:** Baig live ISO screenshots

### 2026-12-26 — CI runs 56-58 root cause: Task Manager OnceLock<Settings> not Sync
- **Agent:** OSBuilder (CI watch)
- **Commit:** `pending`
- **Changed:** Run 58 annotations identified the failure: Infinity Task Manager did not compile — `static OnceLock<Option<gio::Settings>>` violates Sync (`*mut c_void` cannot be shared between threads), so fetch-upstream-apps correctly failed hard on the missing app. Fixed in Infinity-Task-Manager `841f825` by caching the Settings object thread-locally and cloning it out. fetch-upstream-apps.sh now also logs the exact upstream HEAD cloned for each app, so the ISO's upstream versions are provable from the build log (latest default-branch code, unpinned, no stale staging on a fresh runner).
- **Files:** rust-os/scripts/fetch-upstream-apps.sh, WORKING.md (Task Manager fix is in its own repo)
- **Checked:** bash -n fetch script; run 58 annotations; local File Manager + Notepad release builds pass.
- **Not checked:** Task Manager compile until this CI run; ISO boot/runtime/hardware.
- **Next:** watch CI to green (ISO + QEMU + release publish), verify single rolling v1.0.0-beta release/tag.

### 2026-12-26 — CI run 56 fetch failure: per-app logs + error annotations
- **Agent:** OSBuilder (CI watch)
- **Commit:** `pending`
- **Changed:** CI run 56 (a78a3d7) failed in "Fetch upstream apps" after 7m09s; action logs need auth and no ci-build-log.txt was committed for a fetch-step failure, so the failing app could not be identified from outside. Local release builds of Infinity File Manager (0d27429) and InfinityNotepad (9774a71) both pass; Task Manager compile remains unverified (its Release workflow skips the build when the tag exists). fetch-upstream-apps.sh now captures a per-app log under build/apps/fetch-logs/ and, on any fetch failure or missing required app, emits GitHub ::error:: annotations naming the app and the tail of its log (readable via the public annotations API).
- **Files:** rust-os/scripts/fetch-upstream-apps.sh, WORKING.md
- **Checked:** bash -n fetch script; local cargo build --release for File Manager and Notepad.
- **Not checked:** which upstream app failed in run 56; Task Manager compile; ISO boot.
- **Next:** watch the next CI run; if fetch fails again, read annotations to identify the app and fix it.

### 2026-12-26 — Task Manager popup + Ctrl+Shift+Esc hardening
- **Agent:** OSBuilder
- **Commit:** `pending`
- **Changed:** Ctrl+Shift+Esc (and Super+M) keybinds in rc.xml now Execute the absolute `/usr/bin/infinity-task-manager` instead of relying on session PATH. Verified end to end in source: template rc.xml is regenerated into ~/.config/labwc/rc.xml by infinity-session.sh (placeholder sed preserves keybinds), fetch-upstream-apps.sh stages usr/bin/infinity-task-manager, build-live-iso.sh copies it to ROOTFS/usr/bin (0755), session PATH includes /usr/bin. The startup popup was in the Task Manager repo (inherited Mission Center first-run dialog auto-shown when first-time-running; always true on live ISO) — auto-show removed there, menu action kept.
- **Files:** rust-os/desktop/labwc/rc.xml, WORKING.md
- **Checked:** rc.xml XML parse; cargo check (see report).
- **Not checked:** shortcut on real hardware/display; cage fallback has no labwc keybinds.
- **Next:** CI ISO build compiles Task Manager from source; Baig hardware test.

### 2026-12-26 — Phase 6: NM supervisor, apt-safe drop-ins, stale docs cleanup
- **Agent:** OSBuilder (Master Fix Plan continuation)
- **Commit:** `pending`
- **Changed:** Login gate verified in source (live Enter bypass only for live user, installed PAM fail-closed incl. cage gate), no gap fix needed. NetworkManager supervised with backoff + rfkill unblock on restart (wifi radio on/rescan already present). Apt safety: NM settings moved to conf.d/90-infinity.conf drop-in (package NetworkManager.conf untouched; installer strips auth-polkit from drop-in), GTK defaults to /etc/xdg/gtk-*/settings.ini, copy_dir is no-clobber so rootfs packages win over host trees. Stale docs fixed (README login + Notepad, DESKTOP-CUSTOMIZATION Notepad section, AGENTS fetch table); removed ci-build-log.txt (authorised). No repo AI-MEMORY.md present.
- **Files:** infinity-session.sh, infinity-install.sh, build-live-iso.sh, README.md, AGENTS.md, docs/DESKTOP-CUSTOMIZATION.md, ci-build-log.txt (deleted), WORKING.md
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml` passed; `sh -n rust-os/desktop/infinity-session.sh`, `bash -n build-live-iso.sh rust-os/scripts/fetch-upstream-apps.sh`, rc.xml XML parse passed.
- **Not checked:** runtime/hardware (live ISO boot, real USB/NTFS/exFAT, Wi-Fi, GPU, login gate) — no ISO build in VM.
- **Next:** push to main (approval), watch CI, hardware verification.

### 2026-12-26 — Phase 5: terminal inset, upstream Notepad/File Manager install fixes
- **Agent:** OSBuilder (Master Fix Plan continuation)
- **Commit:** `pending`
- **Changed:** Terminal text insets/wraps before Settings popover (PTY resize, red/green prompt untouched); Settings repaint 250ms->750ms (no unthrottled loops found). Core Mesa/VA-API packages fail-hard (Phase 3 split; intel-media-va-driver stays warn-only), firmware not stripped, softgpu/renderD verified. Cross-repo: fetch_infinity_notepad now builds Rust/iced InfinityNotepad (runtime optional, no Helix env, GUI launcher execs directly, default text handler kept); File Manager built from full checkout, binary placed for install.sh, ISO runs DESTDIR=<rootfs> bash install.sh --system (base64 required) installing InfinityFileIcons.ttf, staged-font fallback, missing FM/Notepad now die instead of warn.
- **Files:** terminal.rs, settings.rs, fetch-upstream-apps.sh, build-live-iso.sh, WORKING.md
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml` passed; `sh -n rust-os/desktop/infinity-session.sh`, `bash -n build-live-iso.sh rust-os/scripts/fetch-upstream-apps.sh`, rc.xml XML parse passed.
- **Not checked:** runtime/hardware (live ISO boot, real USB/NTFS/exFAT, Wi-Fi, GPU, login gate) — no ISO build in VM.
- **Next:** push to main (approval), watch CI, hardware verification.

### 2026-12-26 — Phase 4: dynamic app scan gaps and pointer persistence
- **Agent:** OSBuilder (Master Fix Plan continuation)
- **Commit:** `pending`
- **Changed:** App scan now honours XDG_DATA_DIRS/XDG_DATA_HOME, recurses subdirectories with spec desktop ids, respects OnlyShowIn/NotShowIn/TryExec, keeps DBusActivatable entries (gio launch), and no longer drops same-name distinct apps; Hidden/NoDisplay overrides still remove system entries. Session reapplies natural_scroll/tap_click from settings.conf into regenerated rc.xml so they persist across reboot (cursor env preservation done in Phase 3). Super_L/Super_R toggle, scrolling popups/settings, and rc.xml iconify/max/close + serverDecoration rules verified present, no change needed.
- **Files:** apps.rs, infinity-session.sh, WORKING.md
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml` passed; `sh -n rust-os/desktop/infinity-session.sh`, `bash -n build-live-iso.sh rust-os/scripts/fetch-upstream-apps.sh`, rc.xml XML parse passed.
- **Not checked:** runtime/hardware (live ISO boot, real USB/NTFS/exFAT, Wi-Fi, GPU, login gate) — no ISO build in VM.
- **Next:** push to main (approval), watch CI, hardware verification.

### 2026-12-26 — Phase 3: fix This PC mounts, wallpaper tiles and GTK dark sync
- **Agent:** OSBuilder (Master Fix Plan continuation)
- **Commit:** `pending`
- **Changed:** This PC keeps udisks2 /run/media mounts visible, includes System drive with usage bars, UTF-8 labels, NTFS hibernation error; egui_extras file feature fixes wallpaper triangles; gsettings failures surfaced/logged, mode coupled to GTK theme variant + GTK_THEME in labwc environment (preserving other vars); core packages (udisks2/ntfs-3g/exfatprogs, Mesa, gsettings/schema/dconf, labwc) fail-hard with schema build check; udisksd supervised with missing-binary log. Power-card padding and desktop label pill verified present in code, no change needed.
- **Files:** infinity-panel.rs, settings.rs, Cargo.toml x2, build-live-iso.sh, infinity-session.sh, WORKING.md
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml` passed; `sh -n rust-os/desktop/infinity-session.sh`, `bash -n build-live-iso.sh rust-os/scripts/fetch-upstream-apps.sh`, rc.xml XML parse passed.
- **Not checked:** runtime/hardware (live ISO boot, real USB/NTFS/exFAT, Wi-Fi, GPU, login gate) — no ISO build in VM.
- **Next:** push to main (approval), watch CI, hardware verification.

### 2026-12-26 — Master Fix Plan Phase 1: taskbar persistence, light theme, right-click options
- **Agent:** OSBuilder (Muse subagent, Baig-approved Master Fix Plan)
- **Commit:** `pending`
- **Changed:** Fixed `wlr-foreign-toplevel` state decoding (array of u32 enum values 0/1/2/3, not a bitmask; added `fullscreen`), stable window order, and real Unmaximize/Unminimize commands wired to every "Restore" menu item. Removed the 14px white-alpha overlay + bright hairline that made the taskbar look double-paned/lined; one solid fill + 1px border now. Taskbar and popups follow `theme_mode` (new light palette in `theme.rs`, `DesktopPrefs.theme_mode`, atomic `system::set_setting`); Settings Mode/Taskbar controls already existed and now actually recolour the shell. Right-click on empty taskbar opens a new `--taskbarmenu` popup (Light/Dark, Centered/Left, pin/unpin built-in apps, Taskbar settings) persisted in `settings.conf`/`pinned.conf`; alignment already applied live and icon slots now shrink instead of growing into the tray. Watchdog: exponential backoff (1s→30s cap, reset after 60s uptime), zombie rejection (argv[0] + `/proc/<pid>/stat` state), hung-panel detection via a 1s heartbeat file (stale >15s after 20s grace, cmdline-checked TERM/KILL), popup pid files no longer deleted on restart, labwc/panel matched by desktop UID. Desktop window is no longer fullscreen (sized by the rc.xml rule) and desktop/taskbar/popups are `ToggleOmnipresent` so workspace switches cannot lose the bar. Grouping/pinning verified present in code and kept.
- **Files:** `rust-os/crates/infinity-desktop/src/windows.rs`, `src/system.rs`, `src/theme.rs`, `src/apps.rs`, `src/main.rs`, `src/bin/infinity-panel.rs`, `rust-os/desktop/infinity-session.sh`, `rust-os/desktop/labwc/rc.xml`, `rust-os/crates/infinity-control/src/settings.rs`, `WORKING.md`
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml` passed; `sh -n rust-os/desktop/infinity-session.sh` passed; rc.xml parsed as XML. Fetched origin/main first (was `34bcc0b`, no divergence).
- **Not checked:** No UI/hardware run: taskbar visibility with maximized apps, light theme look, right-click menu, watchdog restart behaviour and omnipresent stacking are code-verified only and need an ISO boot to confirm.
- **Next:** Phase 3 (This PC `/run/media` filter, wallpaper `file` feature, GTK dark sync), then Phase 4.

### 2026-12-25 — Phase 6b: Login gate in the cage fallback and upstream apps built from source
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending`
- **Changed:**
  - **Cage login gate:** the cage fallback in `infinity-session.sh` now runs
    the same `infinity-lock --login` gate as labwc. New wrapper
    `infinity-session-gate` (installed as `/usr/bin/infinity-session-gate`)
    runs `infinity-lock --login` inside the cage session and starts
    `infinity-desktop` only after unlock (live Enter) or PAM login (installed).
    Live image: fail safe and continue on a gate error. Installed system: fail
    closed — if the gate is missing, fails or cannot run, no desktop starts;
    the wrapper writes `$XDG_RUNTIME_DIR/infinity-login-failed` and
    `run_compositor` stops cage without restarting it (console shell instead).
    If `infinity-session-gate` is missing, cage is not started at all.
  - **Upstream apps from source (no release downloads):**
    `rust-os/scripts/fetch-upstream-apps.sh` now clones and builds all three
    Infinity apps from their default branch, removing the old release/AppImage/
    tarball download code and auto-update helpers.
    - **Infinity Task Manager** (now GTK4 + libadwaita + Rust, meson + cargo):
      built natively when the host has meson, blueprint-compiler, cargo and
      libadwaita-1 >= 1.9; otherwise built in an `ubuntu:26.04` docker
      container. Installed into `APPS_DIR/infinity-task-manager/usr`; the ISO
      copies that tree into `/usr` (binary, gresource, GSettings schema,
      icons, translations) and compiles schemas.
    - **Infinity File Manager** (now GTK3 + Cairo + Rust in `rs/`): built with
      `cargo build --release` in `rs/`, binary plus SVG icon
      (`infinity-file-manager.svg`). The ISO wrapper drops the old Slint
      environment and installs a D-Bus `org.freedesktop.FileManager1` service.
    - **Infinity Notepad** (Helix fork, Rust, terminal UI, no releases): built
      from source (`helix-term` -> `hx`), shipped as `infinity-notepad` with
      its `runtime/` files. The ISO launcher opens it inside an Infinity
      Terminal window (`INFINITY_TERMINAL_SHELL` with a per-launch helper that
      passes the file arguments safely) and sets `HELIX_RUNTIME`, replacing
      the old release auto-update helper.
    - `build-live-iso.sh` also adds the GTK4/libadwaita/GTK3 runtime libraries
      to the optional rootfs package list. `README.md` and `rust-os/README.md`
      are updated to match.
- **Files:** `rust-os/desktop/infinity-session-gate.sh` (new),
  `rust-os/desktop/infinity-session.sh`,
  `rust-os/scripts/fetch-upstream-apps.sh`, `build-live-iso.sh`, `README.md`,
  `rust-os/README.md`, `WORKING.md`.
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`
  passed (exit 0, only the existing unused workspace `license` warning);
  `sh -n rust-os/desktop/infinity-session.sh` passed; `sh -n
  rust-os/desktop/infinity-session-gate.sh` passed; `bash -n
  rust-os/scripts/fetch-upstream-apps.sh` passed; `bash -n build-live-iso.sh`
  passed; `rc.xml` parsed with Python ElementTree; the Notepad launcher
  argument-escaping snippet was run in `sh` and produced correct single-quoted
  arguments. Latest upstream repository contents and build files were read
  from the GitHub API.
- **Not checked:** No display, Wayland session, installed rootfs, docker or
  Ubuntu 26.04 build host here. Not run: the cage gate (live and installed),
  the task manager container source build, the file manager and notepad source
  builds, the new ISO install steps and the launcher inside a real terminal
  window. The next `main` ISO workflow run must confirm all three apps build
  and are included; if the docker build is unavailable on the runner, the
  fetch step will fail with a clear missing-app error.
- **Next:** Watch the CI run after this push; boot the ISO and check Infinity
  Notepad in Infinity Terminal, Infinity File Manager and Infinity Task
  Manager; test the cage gate by forcing labwc to fail on a disk installation.

### 2026-12-25 — Phase 6: Login gate (live Enter vs. installed PAM) and networking hardening
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending`
- **Changed:**
  - **Login gate:** `infinity-lock` has a new `--login` mode used as the
    session gate before the taskbar starts. Live boot is detected with
    `is_live_boot`: the root filesystem is the initramfs `overlay` and
    `/mnt/live-ro/usr/bin/infinity-session` exists (the installer excludes
    `/mnt`, so an installed disk never matches). On the live image only
    (`user == "live"`), `--login` shows a welcome screen with no password
    field and an **Enter Desktop** button: Enter or a left click unlocks
    immediately without PAM. On every other case (installed disk, non-live
    root, unknown user) the normal password screen stays and PAM `login`
    authentication is required; an account without a usable password never
    bypasses authentication. `--login` exits 0 only after unlock and 2 on any
    failure (no Wayland, no `ext-session-lock-v1`, no outputs, refused lock);
    the normal lock (`W-l`) behavior is unchanged.
  - **Session gate:** `infinity-session.sh` runs `infinity-lock --login` as
    the desktop user after the labwc socket exists and before starting the
    `infinity-panel` watchdog. If the gate cannot start or fails: on the
    unmistakable live session it logs a warning and continues (fail safe); on
    an installed system it logs an error, kills the autostarted
    `infinity-desktop` and does not start the taskbar (fail closed).
  - **Networking hardening:** `rfkill unblock all` now also runs in the
    NetworkManager startup subshell before `nmcli radio wifi on` (in addition
    to the earlier unblock) and in Settings → Network & internet **Turn Wi-Fi
    on**. `NetworkManager.conf` sets `rc-manager=file` with `dns=default`, so
    NetworkManager writes `/etc/resolv.conf` itself after every connect
    (`/etc/resolv.conf` is a plain file, not a systemd-resolved stub).
    Firmware copy keeps compressed `.zst`/`.xz`/`.gz` files under their real
    names when decompression is unavailable instead of writing compressed
    bytes under the plain firmware name, and covers Realtek Bluetooth
    (`rtl_bt`), Cypress and NXP firmware directories. The **Save Wi-Fi
    report** button in Settings → Network & internet still runs
    `/usr/bin/infinity-wifi-report` in one click and saves
    `~/wifi-report.txt`.
- **Files:** `rust-os/crates/infinity-desktop/src/bin/infinity-lock.rs`,
  `rust-os/desktop/infinity-session.sh`, `build-live-iso.sh`,
  `rust-os/crates/infinity-control/src/settings.rs`, `WORKING.md`.
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`
  passed (exit 0, only the existing unused workspace `license` warning);
  `sh -n rust-os/desktop/infinity-session.sh` passed; `bash -n build-live-iso.sh`
  passed; `python3 -c 'import xml.etree.ElementTree as ET; ET.parse("rust-os/desktop/labwc/rc.xml")'`
  passed.
- **Not checked:** No display, Wayland session, installed rootfs or root ISO
  build here. Not viewed or run: the live welcome gate (Enter, click on
  **Enter Desktop**, clock/wallpaper), the installed password gate and real
  PAM login on a disk installation, fail-closed behavior without
  `ext-session-lock-v1`, Wi-Fi radio unblocking, firmware loading and DNS
  after connect on real Intel/Realtek/Broadcom/MediaTek/Atheros hardware,
  and the `infinity-wifi-report` output on a live laptop.
- **Next:** Boot the live ISO in QEMU/laptop and confirm Enter enters the
  desktop; install to a spare disk and test the PAM password gate on reboot;
  test Wi-Fi and DNS on real Wi-Fi hardware.

### 2026-12-25 — Phase 5: Super key menu, disk mounting, pointer settings and Settings persistence
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending`
- **Changed:**
  - **Windows / Super key opens Start:** `rc.xml` binds `Super_L` and `Super_R`
    with `onRelease="yes"` to the new `infinity-panel --toggle-start`, which
    closes the Start menu when it is open and opens it when it is closed
    (`apps::toggle_popup`). `onRelease` fires only when Super is tapped alone,
    so `W-l` (`infinity-lock`), `W-f`, `W-Return` and the other Super
    shortcuts do not open the menu. `W-space` uses the same toggle. No
    `WAYLAND_DISPLAY` export or placeholder changes were made.
  - **This PC / udisks2:** `load_drives` now also requests `NAME` from `lsblk`
    (the old command never returned it, so unlabeled partitions had an empty
    title) and lists partitions whose `FSTYPE` is still empty (fresh USB,
    late udev) with an "unknown filesystem" label instead of hiding them.
    `crypto_LUKS`, `swap`, `LVM2_member`, `linux_raid_member`, `squashfs`,
    `iso9660` and `udf` stay hidden. Mount and Unmount use `timeout 25
    udisksctl` with argv; `udisks_error_message` turns busy, not-authorized,
    unsupported filesystem (NTFS/exFAT) and missing-device errors into clear
    messages. A timeout (exit 124) has its own message. The UI now has both
    **Mount** and **Mount & Open**; a successful mount without opening shows
    "Mounted at ..." instead of the old wrong "Unmounted" message, and both
    success and error refresh the list. `ntfs-3g`, `exfatprogs` and `udisks2`
    were already in the rootfs package loop.
  - **Pointer customization:** Settings → Mouse & touchpad now has Pointer
    theme, Pointer size (16-64 px), Pointer colour (Default, White, Black,
    Blue, Cyan, Green, Orange, Pink) and **Apply pointer settings**. The
    colour is real: `ensure_cursor_theme` copies the selected base Xcursor
    theme from `~/.local/share/icons`, `~/.icons` or `/usr/share/icons` to
    `~/.local/share/icons/Infinity-<theme>-<colour>` and recolours the ARGB
    pixels of every Xcursor image chunk with `recolor_xcursor` (alpha and
    shading kept; other files and symlinks copied). The resulting theme name
    is written to `~/.config/labwc/environment` (`XCURSOR_THEME`,
    `XCURSOR_SIZE`, `XKB_DEFAULT_LAYOUT`), GTK 3/4 `settings.ini
    (gtk-cursor-theme-name/size)` and `gsettings cursor-theme/cursor-size`,
    then labwc reloads with `labwc --reconfigure`. `cursor_color` is saved in
    `settings.conf` (default `cursor_color=default` in the live image).
  - **Settings persistence fixes:** `apply_keyboard` no longer hardcodes
    `XCURSOR_THEME=Adwaita` in the labwc environment and now applies the
    current theme/size/colour. The rc.xml libinput update checked for
    `</openbox_config>` but the generated file ends in `</labwc_config>`, so
    natural scrolling and tap-to-click never reached labwc;
    `apply_libinput_settings` now matches `</labwc_config>` (with the old tag
    as fallback). Theme Mode, Taskbar layout, GTK theme, Icon pack, Cursor
    theme and Cursor colour apply and save as soon as they change instead of
    waiting for the Apply button. Reset Infinity defaults also resets the
    cursor colour.
  - **Infinity File Manager:** the File Manager is built from the separate
    `zawarbaigofficial/Infinity-File-Manager` repository, which was recreated
    at 2026-12-25 10:47Z as a GTK3/Cairo rewrite (`lunar`). The old source
    with the settings popover (Dark theme, Thumbnail size, Thumbnail memory
    limit, Icon style) is not in that repository's history or branches, so
    the "Thumbnail memory limit" clipping fix and its dark/light toggle sync
    could not be applied from this repository. The Infinity side of the
    sync is unchanged and correct: Settings writes GTK 3/4 `settings.ini`,
    `gsettings color-scheme` (`prefer-dark`/`default`) and restores it at
    login from `theme_mode`.
- **Files:** `rust-os/desktop/labwc/rc.xml`,
  `rust-os/crates/infinity-desktop/src/bin/infinity-panel.rs`,
  `rust-os/crates/infinity-control/src/settings.rs`, `build-live-iso.sh`,
  `WORKING.md`.
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`
  passed (exit 0, only the existing unused workspace `license` warning);
  `sh -n rust-os/desktop/infinity-session.sh` passed;
  `bash -n build-live-iso.sh` passed;
  `python3 -c 'import xml.etree.ElementTree as ET; ET.parse("rust-os/desktop/labwc/rc.xml")'`
  passed.
- **Not checked:** No display, Wayland session, udisks2, GTK or root build
  here. Not viewed or run: a Super-key tap under labwc 0.9.3 and the toggle
  close/open with a second tap, Mount/Unmount and busy/unsupported error
  messages on real internal, USB, NTFS and exFAT partitions, the generated
  coloured Xcursor theme on labwc/XWayland/GTK apps, GTK settings and
  gsettings live updates, natural-scroll/tap-to-click rc.xml edit, and the
  new Settings layout. The File Manager clipping/toggle fix was not done
  because the source is gone from the upstream repository.
- **Next:** Review Phase 5. On a real boot, press Super once and twice, plug
  in exFAT/NTFS USB sticks and mount/unmount (including while a file is
  open), change pointer colour/size and check labwc + GTK apps, toggle
  natural scrolling and tap-to-click, then restart Settings to confirm the
  saved values. The Phase 1-4 changes are still uncommitted.

### 2026-12-25 — Phase 4: terminal polish and universal iGPU/GPU offload
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending`
- **Changed:**
  - **Red/green terminal:** `/etc/profile.d/infinity-shell.sh` (written by
    `build-live-iso.sh`) now sets `PS1` so `user@Infinitylinux` is bold red
    (`\e[1;31m`) and the path and prompt tail are green (`\e[1;32m`). The
    terminal ANSI palette in `terminal.rs` keeps the green foreground and dark
    green background, and makes red/bright red clearly red (`#FF4D4D` /
    `#FF8080`).
  - **Scrollback and wrapping:** `egui_term` uses a 50,000-line scrollback
    history (was the 10,000 default) so long output such as
    `apt list --upgradable` stays scrollable. Mouse wheel and pointer events
    now work whenever the pointer is over the terminal, even when the Settings
    popover or toolbar took keyboard focus; keyboard input still needs focus.
    Alacritty's grid keeps wrapped long lines in the scrollback.
  - **Terminal customization:** the terminal **Settings** popover is now
    interactive: font size slider (9-32 px), text colour buttons (Green, Red,
    White, Cyan), background colour buttons (Forest, Black, Navy, Plum) and a
    reset button. Values are saved to `~/.config/infinity-desktop/settings.conf`
    as `terminal_font_size`, `terminal_fg` and `terminal_bg` (written in place,
    other lines kept) and loaded at start. The terminal viewport and font use
    the saved values immediately.
  - **Mesa and VA-API:** `build-live-iso.sh` installs (non-fatally, in the
    optional package loop) `libgl1-mesa-dri`, `libegl1`, `libgles2`, `libgbm1`,
    `mesa-vulkan-drivers`, `mesa-va-drivers` and `intel-media-va-driver`, and
    copies `/usr/share/vulkan` when the rootfs does not have it. Firmware copy
    now also includes `radeon` and pass 2 reads `modinfo -F firmware` from the
    GPU DRM modules (`drivers/gpu/drm/*`) as well as network/Bluetooth, so
    Intel (`i915`/`xe`) and AMD (`amdgpu`/`radeon`) blobs are not left out.
  - **Auto-detect renderer:** `infinity-session.sh` no longer forces pixman on
    normal boots. `infinity.softgpu=1` forces pixman + `XWAYLAND_NO_GLAMOR=1` +
    `LIBGL_ALWAYS_SOFTWARE=1`; `infinity.gl=1` or a present
    `/dev/dri/renderD*` node uses hardware EGL/DRM with no vendor overrides
    (wlroots can still fall back because `WLR_RENDERER_ALLOW_SOFTWARE=1`).
    No `WAYLAND_DISPLAY` export before labwc was added.
  - **Idle CPU audit:** no unthrottled repaint loops were found. `infinity-desktop`
    and the taskbar repaint once per second; open popups 120-300 ms; Settings
    250 ms; the PTY event thread repaints immediately on output. Only the idle
    terminal poll timer changed from 33 ms to 120 ms.
- **Files:** `rust-os/crates/egui_term/src/backend/mod.rs`,
  `rust-os/crates/egui_term/src/view.rs`,
  `rust-os/crates/infinity-desktop/src/terminal.rs`,
  `rust-os/crates/infinity-desktop/src/bin/infinity-terminal.rs`,
  `rust-os/desktop/infinity-session.sh`, `build-live-iso.sh`, `WORKING.md`.
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`
  passed (exit 0, only the existing unused workspace `license` warning);
  `sh -n rust-os/desktop/infinity-session.sh` passed;
  `bash -n build-live-iso.sh` passed;
  `python3 -c 'import xml.etree.ElementTree as ET; ET.parse("rust-os/desktop/labwc/rc.xml")'`
  passed.
- **Not checked:** No display, Wayland session or root build here. Not viewed
  running: the red/green prompt colours and ANSI palette, wheel scrollback and
  wrapped long output feel, the Settings popover and saved colour/font change.
  Not run: a rootfs/ISO build with the new packages and GPU firmware, hardware
  acceleration on Intel, AMD or VM GPUs (QEMU `renderD*`), the
  `infinity.softgpu=1` fallback, and real idle CPU usage.
- **Next:** Review Phase 4; commit/push Phases 1-4 when asked; start Phase 5
  only after review. On a real boot, check the prompt, scrollback, terminal
  settings persistence, `ls /dev/dri`, and `MESA_GL_VERSION` / renderer logs
  with and without `infinity.softgpu=1`.

### 2026-12-25 — Phase 3: dynamic app menu, taskbar pinning and per-app grouping
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending`
- **Changed:**
  - **Dynamic Start menu:** `apps::scan_desktop_apps` scans
    `/usr/share/applications`, `/usr/local/share/applications`,
    `~/.local/share/applications`,
    `/var/lib/flatpak/exports/share/applications` and
    `~/.local/share/flatpak/exports/share/applications`. It skips
    `NoDisplay=true`, `Hidden=true` and non-application entries, parses `Exec=`
    into an argv array (quotes and backslashes handled) and strips field codes
    (`%u`, `%U`, `%f`, `%F`, `%i`, ...; `%%` becomes `%`). Apps launch with
    `Command::new(argv[0]).args(...)`, never `sh -c`. Desktop entries that
    launch a built-in Infinity binary are skipped so the sharp built-in icons
    stay. The Start menu shows a **Pinned** grid (built-in apps) and an
    **Installed apps** grid (scanned entries, icon via `IconSet::texture_for_name`
    with the existing window-icon fallback), both filtered by the search box
    and both inside one always-visible scroll area.
  - **Taskbar pinning:** pin keys are saved in
    `~/.config/infinity-desktop/pinned.conf`, one line each: a built-in slug
    (`files`, `brave`, ...) or `desktop:<desktop-id>` for an installed app. A
    missing file gives the default pins; an existing file (even empty) is used
    as is. Unpin from the taskbar with right-click -> **Unpin from taskbar**,
    or from the Start menu / Installed apps context menu (right-click ->
    **Pin to taskbar** / **Unpin from taskbar**). The taskbar reloads the file
    every tick and re-scans installed apps every 5 seconds, so new pins show
    up immediately and new installs appear without a restart.
  - **Per-app grouping:** running windows from
    `wlr-foreign-toplevel-management` are grouped under their taskbar icon,
    matched by built-in app rules (`app_window_matches`), or for installed apps
    by desktop id / `StartupWMClass` / executable name
    (`desktop_app_matches`). Running apps that are not pinned get a grouped
    icon too (`win:<app_id>` key). The active group shows a wide accent pill and
    a border; a running group shows a short accent pill. Click: launch when no
    window exists; for one window focus or minimize it; for several windows
    open the new scrollable **window picker** popup (`infinity-panel
    --windowpick <key>`, rule `infinity-windowpick`, 360x340) where a click
    switches, `✕` closes one window, and right-click offers Switch / Minimize /
    Maximize / Close. Middle-click closes every window in the group. Right-click
    on an icon opens the app menu (`--windowmenu`): Switch to next window,
    Minimize, Maximize, Close, and Pin/Unpin. The separate per-window taskbar
    strip is replaced by this grouped layout; the window menu is now 232x236
    and still scrollable.
  - **Layout config:** `rc.xml` adds the `infinity-windowpick` rule and
    resizes `infinity-windowmenu` to 232x236; `infinity-session.sh` adds
    `Y_WINDOWPICK` (`@Y_WINDOWPICK@` placeholder) and updates
    `Y_WINDOWMENU`; both are clamped to 0. Existing `@SCREEN_W@`/`@Y_TASKBAR@`
    placeholders, `<margin bottom="56">` and all stacking rules are unchanged.
- **Files:** `rust-os/crates/infinity-desktop/src/apps.rs`,
  `rust-os/crates/infinity-desktop/src/icons.rs`,
  `rust-os/crates/infinity-desktop/src/bin/infinity-panel.rs`,
  `rust-os/desktop/labwc/rc.xml`, `rust-os/desktop/infinity-session.sh`,
  `WORKING.md`.
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`
  passed (exit 0, only the existing unused workspace `license` warning);
  `sh -n rust-os/desktop/infinity-session.sh` passed;
  `bash -n build-live-iso.sh` passed;
  `python3 -c 'import xml.etree.ElementTree as ET; ET.parse("rust-os/desktop/labwc/rc.xml")'`
  passed.
- **Not checked:** No display or Wayland session here, so none of this was
  seen running. Not verified: live `.desktop` discovery after an APT or Flatpak
  install, launching installed apps from their parsed `Exec` argv, pin/unpin
  persistence across taskbar restarts, grouped-icon click/minimize behaviour,
  the window picker and app menu popups, multi-window switching feel,
  middle-click on a group, and the system/Flatpak icon lookup. The Phase 1 and
  Phase 2 changes are still uncommitted.
- **Next:** Review Phase 3; commit/push the three phases when asked; then start
  Phase 4 only after review. On a real boot, install a small app, check that it
  appears in Start -> Installed apps, pin it, open two windows, check grouping,
  the picker and the pin persistence after `infinity-panel` restarts.

### 2026-12-25 — Phase 2: persistent taskbar, window controls, scrolling and desktop grid
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending`
- **Changed:**
  - **Persistent taskbar:** audited the `infinity-taskbar` rule in `rc.xml`
    (`serverDecoration no`, `skipTaskbar`, `skipWindowSwitcher`,
    `ignoreFocusRequest`, `fixedPosition`, `MoveTo`/`ResizeTo`,
    `ToggleAlwaysOnTop`, `<margin bottom="@TASKBAR_H@">`) and the watchdog in
    `infinity-session.sh`; both already work as required. The watchdog now
    also writes its start and exit-status lines to `/tmp/infinity-desktop.log`,
    clears stale popup pid files after a restart, and `taskbar_running` still
    checks `/proc/<pid>/cmdline` so popups are not counted as the taskbar.
  - **Window controls:** `rc.xml` `core` keeps `server` decoration and
    `icon:iconify,max,close`. Added explicit `serverDecoration="yes"` rules for
    `*brave*` and `*gnome-software*` next to the existing `infinity-*`,
    `*notepad*`, `*file-manager*` and `*task-manager*` rules. No
    `SnapToRegion` or `ToggleShowDesktop`.
  - **Settings scrolling:** the left sidebar list is now in its own
    `ScrollArea::vertical()` with an always-visible scrollbar (header and
    footer stay pinned). The right content pane scroll area has a stable id
    and an always-visible scrollbar.
  - **Panel popups scrolling:** Start menu, Quick settings, Network & Wi-Fi,
    window menu and This PC use `ScrollArea::vertical()` with
    `ScrollBarVisibility::AlwaysVisible`. Quick settings and Network & Wi-Fi
    bodies are wrapped so nothing clips at the bottom.
  - **This PC (`--drives`):** window height increased from 380 to 460 in
    `infinity-panel.rs`, `rc.xml` (`ResizeTo` height 460) and
    `infinity-session.sh` (`Y_DRIVES`); the drive list uses the remaining
    available height with a visible scrollbar. The Polkit popup position in
    the session script was also brought in line with Phase 1 (480×540).
  - **Desktop icons:** grid padding and cell spacing increased (20/24 px
    margins, 116×120 cells, 100×104 icon cells). Labels now wrap to a second
    line inside the cell and draw the dark pill + text shadow around the
    wrapped label.
- **Files:** `rust-os/crates/infinity-desktop/src/bin/infinity-panel.rs`,
  `rust-os/crates/infinity-desktop/src/main.rs`,
  `rust-os/crates/infinity-control/src/settings.rs`,
  `rust-os/desktop/labwc/rc.xml`, `rust-os/desktop/infinity-session.sh`,
  `WORKING.md`.
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`
  passed (only the existing unused workspace `license` warning);
  `sh -n rust-os/desktop/infinity-session.sh` passed;
  `bash -n build-live-iso.sh` passed;
  `python3 -c 'import xml.etree.ElementTree as ET; ET.parse("rust-os/desktop/labwc/rc.xml")'`
  passed.
- **Not checked:** No display or ISO boot here. Taskbar persistence while
  opening/closing Brave, Settings and File Manager; the watchdog restart on a
  real session; window buttons on Brave and GNOME Software; mouse-wheel scroll
  feel in Settings and every popup; the new desktop icon label wrapping on
  Sunset; and the taller This PC popup were not viewed running. The Phase 1
  and Phase 2 changes are still uncommitted.
- **Next:** Review Phase 2; then commit/push both phases and start Phase 3
  only after review. On a real boot, check taskbar stacking, window buttons,
  scrolling in Settings and popups, This PC height, and desktop labels.

### 2026-12-25 — Phase 1: dialog clipping, label contrast, theme sync and Power card
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending`
- **Changed:**
  - **Polkit dialog clipping:** `infinity-polkit-agent` now opens at 480×540
    (minimum 420×380). The Request and Account cards scroll inside a
    `ScrollArea`; the busy spinner, **Cancel** and **Authenticate** buttons and
    the password note are pinned below it, so they stay visible on a long
    message or PAM error.
  - **Desktop icon label contrast:** `infinity-desktop` draws a soft dark
    rounded pill behind each label, then the existing text shadow on top, so
    white labels stay readable on bright wallpapers such as Sunset.
  - **Personalization glyphs:** no red warning triangles (`▲`) or square
    boxes (`□`) remain in `infinity-control/src/settings.rs`. Wallpaper card
    checks and Settings icons already use vector `paint_badge` shapes; checked,
    no code change needed.
  - **Dark/light theme sync:** `apply_theme_system` already sets
    `org.gnome.desktop.interface color-scheme` to `prefer-dark` / `default`
    through argv-only `gsettings` calls (comment added). The live session now
    also restores that key from `settings.conf` `theme_mode` when the session
    bus is ready, so GNOME Software / GTK4 apps match after login.
  - **Settings → System → Power card:** custom card frame with a 14/16 px
    top/bottom margin, 8 px space after the title, 2 px space below the row,
    and a thin vertical split between Restart / Power off and Task Manager.
- **Files:** `rust-os/crates/infinity-control/src/bin/infinity-polkit-agent.rs`,
  `rust-os/crates/infinity-control/src/settings.rs`,
  `rust-os/crates/infinity-desktop/src/main.rs`,
  `rust-os/desktop/infinity-session.sh`, `WORKING.md`.
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`
  passed; `sh -n rust-os/desktop/infinity-session.sh` passed;
  `bash -n build-live-iso.sh` passed;
  `python3 -c 'import xml.etree.ElementTree as ET; ET.parse("rust-os/desktop/labwc/rc.xml")'`
  passed.
- **Not checked:** No display here. The Polkit dialog height and scrolling,
  Sunset wallpaper label contrast, GNOME Software dark/light mode, and the
  Power card spacing and divider were not viewed running. The
  `color-scheme` restore at login and the `gsettings` write depend on the
  session bus and `dconf-service` in the ISO; not run here.
- **Next:** Review Phase 1, then start Phase 2. Boot the ISO and view the
  Polkit dialog, Settings → System → Power, Personalization, desktop labels on
  Sunset, and GNOME Software in both modes.

### 2026-12-23 — CI run 54 passed; v1.0.0-beta has the full ISO and checksum
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending` (`WORKING.md` only; no ISO run)
- **Changed:** Recorded the result of the push from `a118fef`.
  - **CI run 54:** build and QEMU boot test passed; release job passed. The
    other releases/tags were removed first; only `v1.0.0-beta` remains
    (`Infinity-OS 1.0 Beta`, prerelease, tag commit `a118fef`).
  - **Release assets:** `infinity-os-1.0.0-beta-x86_64-live.iso`
    1,469,319,168 bytes (matches the ISO volume size) and
    `infinity-os-1.0.0-beta-x86_64-live.iso.sha256` 105 bytes.
  - **Downloaded release check:** SHA-256 of the downloaded ISO matches the
    published checksum
    (`96f58728ff2432e01887846888475b3649e7b9b6faf8c11d61eefcc5802d74b6`). The
    squashfs inside contains Infinity Notepad v0.4.0
    (`/opt/infinity-notepad/infinity-notepad`, `/usr/bin/infinity-notepad`),
    Infinity Task Manager v1.0.0 (AppDir with `AppRun`, wrapper execs
    `${APPDIR}/AppRun`), Infinity File Manager and Brave. No Noto/fonts-noto
    files are installed.
- **Files:** `WORKING.md`.
- **Checked:** GitHub API run/job/release/tag state; downloaded ISO size and
  SHA-256; squashfs file list and wrapper scripts from the downloaded ISO.
- **Not checked:** No display here: Notepad/Task Manager windows, the taskbar
  watchdog fallback and emoji/vector rendering were not viewed running. Boot
  to the desktop was checked by the CI QEMU smoke test only.
- **Next:** Boot this ISO on the laptop and test Notepad, Task Manager, File
  Manager and the taskbar.

### 2026-12-23 — Release job: verify asset upload and keep draft until complete
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending` (this commit)
- **Changed:** CI run 53 passed the build and QEMU boot test, but the published
  `v1.0.0-beta` ISO is truncated: the release asset is 748,407,385 bytes while
  the ISO volume (and the build artifact) is 1,469,319,168 bytes, and the
  `.sha256` asset is missing. The release job now creates a draft release,
  uploads the ISO and `.sha256` separately with up to 3 attempts, checks that
  the uploaded asset sizes match the artifact before publishing, and leaves the
  release as a draft and fails if they do not. The old release/tag cleanup
  still runs before the new release is created.
- **Files:** `.github/workflows/build-live-iso.yml`, `WORKING.md`.
- **Checked:** workflow text review (exit 0); run 53 build/boot result read from
  the GitHub API; downloaded release ISO parsed to confirm the truncation.
- **Not checked:** The replacement run is not complete yet.
- **Next:** Watch the new run, confirm `v1.0.0-beta` has a full-size ISO and its
  `.sha256`, and that the QEMU boot test passes.

### 2026-12-23 — Workflow apt step: non-interactive and time-limited
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending` (this commit)
- **Changed:** CI run 52 stayed in “Install build tools and the desktop runtime” for 50 minutes. The workflow apt commands now run with `DEBIAN_FRONTEND=noninteractive` and a per-command `timeout` (`add-apt-repository` 180 s, `apt-get update` 240 s, each package install 300 s) so a debconf prompt or stalled package download cannot block the whole ISO job.
- **Files:** `.github/workflows/build-live-iso.yml`, `WORKING.md`.
- **Checked:** YAML parse and `git diff` review (exit 0); the new run will confirm the workflow.
- **Not checked:** The GitHub Actions run itself is not complete yet.
- **Next:** Watch the new run, then check the QEMU boot and the replaced `v1.0.0-beta` release.

### 2026-12-23 — Fix missing Notepad/Task Manager, fonts, taskbar fallback; push Phase F
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending` (this commit; pushed with Phase F at the user's request)
- **Changed:**
  - **Emoji font loading:** removed `install_fonts` from both
    `infinity-control` (`lib.rs`) and `infinity-desktop` (`theme.rs`).
    `NotoColorEmoji.ttf` is a bitmap-only CBDT font that `ab_glyph`/epaint
    cannot parse, so it was always rejected; the other Noto candidates came
    only from the large `fonts-noto-core` package, which is no longer needed
    because the indicators and Settings controls use painter-drawn vector
    badges. Removed `fonts-noto-color-emoji` and `fonts-noto-core` from the
    rootfs package list and removed `ab_glyph` from `infinity-control`
    (`infinity-desktop` still uses it for `infinity-lock`). This supersedes
    the font-loading lines in the Phase F entry.
  - **Taskbar fallback:** `panel_watchdog` now accepts an empty socket name,
    finds the Wayland socket itself while labwc is alive, and starts
    `infinity-panel` once the socket appears. `run_compositor` always starts
    the watchdog even when the 4 s socket lookup fails. The existing
    `taskbar_running` check (`/proc/<pid>/cmdline` argv check) prevents a
    second taskbar copy.
  - **Why Notepad and Task Manager were missing from the last ISO:** the
    published ISO (run 51, `5213e11`) was inspected: it contained
    `/usr/lib/infinity/infinity-file-manager` and Brave, but no
    `/usr/bin/infinity-notepad`, `/opt/infinity-notepad`,
    `/opt/infinity-task-manager` or `/usr/bin/infinity-task-manager`.
    - Task Manager: the `v1.0.0` AppImage uses a new `sharun` layout with
      `AppRun`, `bin/`, `lib/` at the root and **no** `squashfs-root/usr`.
      `fetch-upstream-apps.sh` required `squashfs-root/usr` and skipped it. It
      now accepts either layout (and the same for the `dest` present check
      and the in-image updater). `build-live-iso.sh` now runs
      `${APPDIR}/AppRun` directly instead of `/bin/bash AppRun` (AppRun is an
      ELF binary, so bash could never start it), copies `share/icons` and
      installs the AppDir icon as `infinity-task-manager.svg`.
    - Notepad: the download was skipped silently when the unauthenticated
      GitHub API lookup failed or was rate-limited. `fetch-upstream-apps.sh`
      now uses `GITHUB_TOKEN` (passed from the ISO workflow) with a direct
      `releases/latest/download/<asset>` fallback, and resolves the tag from
      the release redirect for the updater version file. The script now fails
      if Task Manager, File Manager, Notepad or Brave is missing, and the
      workflow step is no longer `continue-on-error`.
    - File Manager: the fetch script already clones the latest upstream code
      (`master` = `f93deb2d`, release v1.0); no change needed.
  - **Release cleanup:** the workflow release job already deletes every old
    release/tag before publishing `v1.0.0-beta`; the repository had only that
    release and tag before this push.
- **Files:** `rust-os/crates/infinity-control/src/lib.rs`,
  `rust-os/crates/infinity-control/Cargo.toml`, `rust-os/Cargo.lock`,
  `rust-os/crates/infinity-desktop/src/theme.rs`,
  `rust-os/desktop/infinity-session.sh`, `rust-os/scripts/fetch-upstream-apps.sh`,
  `build-live-iso.sh`, `.github/workflows/build-live-iso.yml`, `WORKING.md`.
- **Checked:** `bash -n rust-os/scripts/fetch-upstream-apps.sh` (exit 0),
  `sh -n rust-os/desktop/infinity-session.sh` (exit 0),
  `bash -n build-live-iso.sh` (exit 0), `rc.xml` XML parse (exit 0),
  `cargo check --workspace --manifest-path rust-os/Cargo.toml` (exit 0; only
  the pre-existing `unused field license in workspace.package` warning),
  fetched Task Manager v1.0.0 and Notepad v0.4.0 locally with the new fetch
  script (SHA-256 verified, `AppRun` and binary present), and extracted the
  old ISO squashfs to confirm the missing files.
- **Not checked:** No display, Wayland session, D-Bus, polkitd, PAM, battery,
  real laptop or booted ISO here. Not verified at runtime: Task Manager
  starting from `AppRun` and its sharun libraries in the live session,
  Notepad starting on labwc, the watchdog fallback starting the taskbar,
  emoji/symbol rendering without Noto fonts (vector badges are used), and the
  new ISO build/QEMU boot/release (left to the GitHub workflow).
- **Next:** Push to `main`; watch the live ISO workflow, confirm the boot test
  passes and `v1.0.0-beta` is replaced with the new ISO, then test Notepad,
  Task Manager, File Manager and the taskbar on real hardware.

### 2026-12-23 — Phase F: live ISO fixes, taskbar watchdog, colored badges and card UI
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending` (waiting for user review; not pushed)
- **Changed:**
  - **Polkit new-process race:** `infinity-polkit-agent` now checks
    `/proc/loadavg` (last-created pid) every 30 ms and rescans `/proc`
    immediately when it changes, with a 1 s full rescan for recycled pids
    (was a fixed 2 s poll). `/proc/<pid>` owner uid is used as a cheap filter
    before reading the real uid. This supersedes the “scans `/proc` every 2 s”
    line in the Task D entry; a new process is registered within tens of ms.
  - **Setuid on the live ISO:** `build-live-iso.sh` now runs `chown root:root`
    and `chmod 4755` on `/usr/bin/sudo` and `/usr/bin/infinity-power` right
    before `mksquashfs`; the pack command keeps ownership/setuid (no
    `-all-root`). Also added `fonts-noto-color-emoji` and `fonts-noto-core` to
    the rootfs package list.
  - **Taskbar watchdog / vanishing panel:** `infinity-session.sh` has
    `wayland_socket_name`, `taskbar_running` and `panel_watchdog`. After labwc
    is up the watchdog starts `infinity-panel` as the desktop user with only
    `WAYLAND_DISPLAY` in its child env (never exported in the session script),
    logs “infinity-panel exited with status N; restarting” to
    `/tmp/infinity-desktop.log`, clears stale popup pid files and restarts it
    after 1 s. It stops when labwc is gone. The labwc autostart generated by
    `build-live-iso.sh` now only starts `infinity-desktop` (the panel is
    supervised by the session) and appends to the shared log. The taskbar
    window ignores close requests (`ViewportCommand::CancelClose`) and logs
    its exit result in `infinity-panel`. The `infinity-taskbar` rule in
    `rc.xml` already had `serverDecoration=no`, `skipTaskbar`,
    `skipWindowSwitcher`, `ignoreFocusRequest`, `fixedPosition`, `MoveTo`,
    `ResizeTo` and `ToggleAlwaysOnTop`; placeholders and the 56 px `<margin>`
    are unchanged.
  - **Fonts and vector badges:** `infinity-control` (`apply_theme`) and
    `infinity-desktop` (`theme::apply`) load Noto emoji/symbol/script fonts
    from disk when present via `FontDefinitions`; each file is checked with
    `ab_glyph` before loading because epaint panics on fonts it cannot parse
    (for example bitmap-only color emoji). `ab_glyph = "0.2"` was added to
    `infinity-control/Cargo.toml` (same version already in `Cargo.lock`).
    New painter-drawn badges in `infinity-control/src/lib.rs` replace the
    missing-glyph symbols (◈ ▣ ◎ ⌘ ♙ ◷ ⌨ ● ○ « » ⚙) in the Settings sidebar,
    collapsed/expand chevron, wallpaper selection, accent swatches, status
    pills and app rows. Infinity Terminal tabs get a colored status dot and
    the toolbar actions get colored indicator dots; its “•” bullets became
    ASCII. Zero font-glyph boxes or red missing-glyph triangles remain in
    these controls.
  - **Settings UI cards:** System → Device information is a 2-column grid of
    rounded stat cards (OS version, base system, kernel, CPU, RAM with usage
    bar, disk `/` with usage bar, session type) built from real `/proc/meminfo`,
    `/proc/cpuinfo` and `df -kP /` data. Apps lists real `/usr/share/applications`
    (plus system/user Flatpak exports) as rows with badge, name, source and an
    argv-only `Open` button; the raw package text block is gone. Privacy uses
    toggle rows with descriptions and a firewall status pill; Firewall & updates
    uses Active/Inactive pills and only shows a collapsible scrollable output
    box when text exists. Network, Devices, Time and About CLI output is also
    collapsible.
  - **Version and paths:** System shows `Infinity OS 1.0 Beta (1.0.0-beta)`
    (`OS_VERSION_NAME`/`OS_VERSION_NUMBER`), matching `RELEASE` and the
    workspace version; the `os_pretty_name` fallback and About card use the
    same name. `home_dir()` falls back to the real uid's `/etc/passwd` home
    instead of `/home/live`. Desktop icon grid spacing increased (18/20 px
    margins, 112x108 cells) with room above the 56 px taskbar.
- **Files:** `rust-os/crates/infinity-control/src/bin/infinity-polkit-agent.rs`,
  `rust-os/crates/infinity-control/src/lib.rs`,
  `rust-os/crates/infinity-control/src/settings.rs`,
  `rust-os/crates/infinity-control/Cargo.toml`, `rust-os/Cargo.lock`,
  `rust-os/crates/infinity-desktop/src/theme.rs`,
  `rust-os/crates/infinity-desktop/src/terminal.rs`,
  `rust-os/crates/infinity-desktop/src/main.rs`,
  `rust-os/crates/infinity-desktop/src/bin/infinity-panel.rs`,
  `rust-os/desktop/infinity-session.sh`, `build-live-iso.sh`, `WORKING.md`.
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`
  (exit 0; only the pre-existing `unused field license in workspace.package`
  warning), `sh -n rust-os/desktop/infinity-session.sh` (exit 0),
  `bash -n build-live-iso.sh` (exit 0), `python3 -c 'import xml.etree.ElementTree
  as ET; ET.parse("rust-os/desktop/labwc/rc.xml")'` (exit 0).
- **Not checked:** No display, Wayland session, D-Bus, polkitd, PAM, battery,
  real laptop or booted ISO here. Not verified at runtime: real laptop display,
  Brave/maximized-window + taskbar interaction, the watchdog restarting a
  crashed panel, `sudo apt update` and `infinity-power` setuid inside a rebuilt
  ISO, Noto/emoji font rendering, the new Settings cards/badges, terminal
  indicator colors, and whether the ~30 ms `/proc/loadavg` scan closes every
  polkit new-process case.
- **Next:** Review these changes; commit and push only when the user asks.

### 2026-12-23 — Task D: PolicyKit authentication agent (`infinity-polkit-agent`)
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending` (waiting for user review before commit)
- **Changed:** Added a native Rust PolicyKit authentication agent and fixed the
  Settings idle sliders:
  - New binary `infinity-polkit-agent`
    (`rust-os/crates/infinity-control/src/bin/infinity-polkit-agent.rs`, SPDX
    header). No new crates: it uses `zbus` 4.4 and `eframe`/`egui` 0.29, already
    dependencies of `infinity-control`.
    - Daemon mode: connects to the **system bus**, serves
      `org.freedesktop.PolicyKit1.AuthenticationAgent` at
      `/org/freedesktop/PolicyKit1/AuthenticationAgent`, and calls
      `org.freedesktop.PolicyKit1.Authority.RegisterAuthenticationAgent` with a
      `unix-process` subject (`pid`, `start-time` from `/proc/<pid>/stat`,
      `uid` from the real uid; never `$USER`).
    - Session tracking: Infinity OS has no systemd-logind or ConsoleKit, so
      polkitd cannot map an arbitrary desktop process to a login session for
      agent lookup. While it runs, the daemon scans `/proc` every 2 s and
      registers a `unix-process` subject for every process of the desktop
      user's real uid, so challenges from GNOME Software / udisks2 / other
      desktop apps (including `system-bus-name` subjects, which polkitd
      resolves to the process) reach this agent. It never registers another
      user's processes. "already exists" replies are ignored; failures are
      logged once per process.
    - `BeginAuthentication` shows the dialog by starting the same binary with
      `--prompt`; the request (action id, message, cookie, details, account
      list) is sent over a private stdin pipe, never argv or environment. A
      waiter future keeps the zbus executor free; `CancelAuthentication` or a
      new request kills the dialog. Closing or cancelling returns a
      `org.freedesktop.PolicyKit1.Error.Cancelled` error, helper failures
      return `...Failed`; success is reported only after the helper prints
      `SUCCESS`.
    - Dialog (`--prompt`): dark Windows 11 styled egui window (app id
      `infinity-polkit-agent`, 460x420) using the shared `infinity-control`
      theme. Shows the request description, action id, requesting process
      (`polkit.subject-pid`/`polkit.caller-pid`), an account selector
      defaulting to the real uid's `/etc/passwd` account, a masked password
      field, error/info lines, Cancel and Authenticate buttons, Enter to
      submit and Escape to cancel. The password is sent only to the helper's
      stdin and the buffer is zeroed afterwards; nothing is logged. Empty
      passwords, a missing helper, PAM failure, closed window, cancellation
      or a dead helper never authenticate (fail closed).
    - Authentication uses polkitd's setuid PAM helper
      (`/usr/lib/polkit-1/polkit-agent-helper-1`, then the
      `/usr/lib/policykit-1` and `/usr/libexec` paths), the standard
      mechanism every polkit agent uses; it reads the cookie from stdin and
      calls `AuthenticationAgentResponse2` itself (PAM service `polkit-1`).
      While the helper asks for a password the window stays open; a wrong
      password shows “Incorrect password. Try again.” and the next submit
      starts a fresh helper.
    - The daemon handles SIGTERM/SIGINT: it kills any open dialog, unregisters
      every subject it registered and exits. The dialog child sets
      `PR_SET_PDEATHSIG` so it closes if the daemon dies, and it is given
      `WAYLAND_DISPLAY=wayland-N` only when the daemon (started before labwc)
      has no display variable set.
  - `rust-os/crates/infinity-control/Cargo.toml`: new `infinity-polkit-agent`
    bin.
  - `rust-os/desktop/labwc/rc.xml`: new window rule for `infinity-polkit-agent`
    (server decoration, skip taskbar/switcher, fixed centred position, 460x420,
    `ToggleAlwaysOnTop`). The `<margin>` line, the taskbar height placeholders
    and all existing rules are unchanged. New placeholders `@X_POLKIT@`,
    `@Y_POLKIT@`, `@POLKIT_W@`, `@POLKIT_H@` are filled by the session script.
  - `rust-os/desktop/infinity-session.sh`: computes the centred polkit dialog
    position from the real screen size, and starts `infinity-polkit-agent` as
    the desktop user after `polkitd` is started (system and session buses are
    up), logging start success or a warning.
  - `build-live-iso.sh`: installs `infinity-polkit-agent` to `/usr/bin` (0755)
    and sets `root:root 4755` on `polkit-agent-helper-1` where present (the
    live session has no systemd, so the systemd socket activation of polkitd
    127+ is not used). `polkitd` is already in the optional package loop.
  - `rust-os/crates/infinity-control/src/settings.rs`: the **Battery & idle**
    card now saves the dim/lock/suspend values only when a slider is released
    (`drag_stopped()` or a change without dragging), not on every drag step;
    the checkbox and lid-close list still save at once. A save happens only
    when a value differs from the saved config (single `write_config` call, so
    no repeated rewrites and no repeated “saved” message), and the message is
    only set when a save really occurred.
- **Files:** `rust-os/crates/infinity-control/src/bin/infinity-polkit-agent.rs`
  (new), `rust-os/crates/infinity-control/Cargo.toml`,
  `rust-os/crates/infinity-control/src/settings.rs`,
  `rust-os/desktop/labwc/rc.xml`, `rust-os/desktop/infinity-session.sh`,
  `build-live-iso.sh`, `WORKING.md`.
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`
  (exit 0; only the pre-existing `unused field license in workspace.package`
  warning, no warnings from the new code),
  `sh -n rust-os/desktop/infinity-session.sh` (exit 0),
  `bash -n build-live-iso.sh` (exit 0), `python3 -c 'import
  xml.etree.ElementTree as ET;
  ET.parse("rust-os/desktop/labwc/rc.xml")'` (exit 0), placeholder and
  `<margin>` checks.
- **Not checked:** No display, Wayland session, D-Bus system/session bus,
  `polkitd`, PAM login or installed disk here. Not run at runtime: real
  `polkitd` agent registration (and whether the `/proc` scan is accepted for
  each desktop process without logind), GNOME Software / udisks2 / `pkexec`
  prompts, `AuthenticationAgentResponse2` via the setuid helper (including
  whether Ubuntu 26.04's `polkitd` package ships the helper non-setuid), the
  PAM `polkit-1` stack, the dialog look and its labwc rule (centring, always
  on top, titlebar), the password masking/clearing, cancel/close paths and
  the daemon signal shutdown. `infinity-session.sh` now logs the agent start
  line; the CI QEMU boot test does not trigger an authentication prompt. The
  Settings slider release behaviour and status message were compiled only and
  not clicked in a window.
- **Next:** Review this diff; after review, run CI and test on an installed
  system (or the live ISO with a password-protected user): confirm
  `/tmp/infinity-polkit-agent.log` shows the agent registered, trigger a
  prompt (for example `pkexec id` or a udisks2 mount), check the dialog is
  centred and on top, test a right and a wrong password, Cancel, Escape and
  closing the window, and check `settings.conf` is written only once after
  releasing a slider.

### 2026-12-23 — Task C: Power & idle management daemon (`infinity-powerd`)
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending` (waiting for user review before commit)
- **Changed:** Added a native Rust background daemon for battery, lid and idle
  policy, plus settings and session wiring:
  - New binary `infinity-powerd`
    (`rust-os/crates/infinity-control/src/bin/infinity-powerd.rs`, SPDX header):
    - Battery/power state is read from UPower on the system bus via zbus
      (`/org/freedesktop/UPower/devices/DisplayDevice`, `Percentage`, `State`,
      `IsPresent`). If UPower is not running, it falls back to
      `/sys/class/power_supply` (`BAT*` capacity/energy/charge and status).
    - Low-battery warnings use `org.freedesktop.Notifications` on the session
      bus (Task A's `infinity-notify`). If that call fails, it starts
      `infinity-panel --toast` directly. Warns once at <= 15% and once at <= 5%
      while discharging; the flags reset above 20% or while charging/full.
    - Lid state is read from `/proc/acpi/button/lid/*/state`, falling back to
      UPower `LidIsClosed`. Policy key `lid_close_action` (`lock` default,
      `ignore`, `suspend`). A `suspend` policy checks whether the root file
      system is the live RAM overlay (`overlay`/`squashfs`/`tmpfs`) and locks
      instead of suspending on the live USB session. Suspend goes through
      UPower `Suspend`; a failed suspend locks the screen.
    - Idle detection uses Wayland `ext-idle-notify-v1` (one notification per
      enabled timeout). The daemon finds the labwc socket by itself
      (`wayland-0`..`wayland-3` in `XDG_RUNTIME_DIR`, or `WAYLAND_DISPLAY` if
      set); it does not need the session to export `WAYLAND_DISPLAY`. If the
      compositor does not advertise the protocol, idle actions are disabled
      with a log line and battery/lid monitoring stays active. A dropped
      Wayland connection is retried every few seconds.
    - Timeouts come from `settings.conf` and are clamped: `idle_enabled`
      (default true), `idle_dim_min` (default 5, 0-120), `idle_lock_min`
      (default 10, 0-240), `idle_suspend_min` (default 0 = off, 0-240). 0 turns
      an action off. Screen dim/blank runs `wlopm --off/--on <output>` for the
      connected DRM outputs (best effort; logs if `wlopm` is missing). Locking
      starts `infinity-lock`; an already running lock process is not started
      twice. Any `resumed` event restores the screen.
    - Settings are reloaded every 5 seconds; a change rebuilds the idle
      notifications without a restart. Logs go to stdout and
      `/tmp/infinity-powerd.log`.
  - `rust-os/crates/infinity-control/Cargo.toml`: new `infinity-powerd` bin;
    direct dependencies `zbus = "4.4"`, `wayland-client = "0.31"` and
    `wayland-protocols = "0.32"` with `client` + `staging` (all already in
    `rust-os/Cargo.lock`; no new crate versions).
  - `rust-os/crates/infinity-control/src/settings.rs`: the System page has a
    new **Battery & idle** card: idle enable checkbox, dim/lock/suspend minute
    sliders (0 = off) and the lid-close action list. Changes are saved to
    `settings.conf` at once.
  - `rust-os/desktop/infinity-session.sh`: starts `infinity-powerd` as the
    desktop user after the session bus and `infinity-notify`, before labwc;
    the daemon attaches to the Wayland socket when the compositor is up.
    `stop_desktop` now also stops `infinity-lock` on a compositor restart.
  - `build-live-iso.sh`: installs `infinity-powerd` to `/usr/bin` (mode 0755)
    and adds `wlopm` to the optional rootfs packages for screen blanking.
- **Files:** `rust-os/crates/infinity-control/src/bin/infinity-powerd.rs`
  (new), `rust-os/crates/infinity-control/Cargo.toml`, `rust-os/Cargo.lock`,
  `rust-os/crates/infinity-control/src/settings.rs`,
  `rust-os/desktop/infinity-session.sh`, `build-live-iso.sh`, `WORKING.md`.
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`
  (exit 0), `sh -n rust-os/desktop/infinity-session.sh` (exit 0),
  `bash -n build-live-iso.sh` (exit 0).
- **Not checked:** No display, Wayland session, D-Bus session/system bus,
  UPower service, battery, laptop lid or live USB boot here. The daemon was
  not started at runtime: UPower properties and `Suspend`, the sysfs fallback,
  low-battery D-Bus/toast notifications, `ext-idle-notify-v1` under labwc
  0.9.3 (whether labwc advertises it), `wlopm` screen blanking, idle lock via
  `infinity-lock`, lid-close handling and the live-session suspend guard were
  only compiled. The Settings card and its saved keys were not viewed.
- **Next:** Review this diff; after review, run CI and test on a laptop and in
  QEMU (battery drain, `wlopm` blank/unblank, idle lock, lid close, Settings
  sliders). Task D (polkit agent) is not started yet.

### 2026-12-23 — Task B: Wayland session lock screen (`infinity-lock`)
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending` (waiting for user review before commit)
- **Changed:** Added a native Rust lock screen binary that locks the session with
  the Wayland `ext-session-lock-v1` protocol (labwc 0.9 implements it):
  - New binary `infinity-lock`
    (`rust-os/crates/infinity-desktop/src/bin/infinity-lock.rs`, SPDX header):
    binds `wl_compositor`, `wl_shm`, `wl_seat`, the outputs and
    `ext_session_lock_manager_v1` from the registry, requests the lock, creates
    one `ext_session_lock_surface_v1` per output and waits for each
    `configure` event (acks the serial, then attaches the first buffer, as the
    protocol requires). Rendering uses the same crates the workspace already
    had in `Cargo.lock`: `tiny-skia` 0.11 for rectangles and `ab_glyph` 0.2 for
    text (DejaVu Sans from `/usr/share/fonts/truetype/dejavu`); pixels go to a
    memfd-backed `wl_shm` buffer (`ARGB8888`). It draws the current wallpaper
    (from `settings.conf` / `~/.local/share/backgrounds/infinity` /
    `/usr/share/backgrounds/infinity`, cover-cropped and darkened), or a solid
    dark gradient when no picture exists, a live clock and date (reusing
    `system::clock_strings`), the account name of the real uid (from
    `/etc/passwd`, never `$USER`), a masked password field (bullet glyphs) and
    an error line.
  - Keyboard: `wl_keyboard` key events with a fixed US key map and Shift from
    the `modifiers` event; Enter submits, Backspace deletes, Escape does
    nothing. Caps Lock, other layouts, dead keys and key repeat are not
    handled yet.
  - PAM: talks to `libpam.so.0` loaded with `dlopen` (no build-time
    `libpam0g-dev` needed) using service `login`. Fails closed: an empty
    password is rejected before PAM is called, a missing library or PAM error
    shows an error and keeps the screen locked, and `pam_acct_mgmt` must also
    succeed. The password is never logged or printed; the worker thread
    scrubs its copy after the attempt. Changing the password runs on a worker
    thread; the UI shows “Checking password…”.
  - Passwordless accounts (the live image user): `passwd -S <user>` status
    other than `P` (for example `NP` or `L`) shows a toast and log message and
    exits without locking, so the user is told instead of being trapped.
  - Unlock sends `unlock_and_destroy`, destroys the lock surfaces and buffers,
    then does a `wl_display.sync` roundtrip so the unlock reaches the
    compositor before exit. If the compositor refuses the lock (`finished`), a
    toast is shown. If the lock is still held when the loop ends unexpectedly,
    the process stays alive, because the protocol says a dead locker leaves
    the session locked.
  - `apps::lock_screen()` launches `infinity-lock`; the Start menu and Quick
    settings in `infinity-panel` get a **Lock** button; `rc.xml` binds `W-l`
    (`Super+L`) to `infinity-lock`; `build-live-iso.sh` installs the binary to
    `/usr/bin/infinity-lock` and adds the runtime PAM packages `libpam0g`,
    `libpam-runtime` and `libpam-modules` to the rootfs.
  - New direct dependencies in `rust-os/crates/infinity-desktop/Cargo.toml`:
    `tiny-skia = "0.11"`, `ab_glyph = "0.2"` and `wayland-protocols = "0.32"`
    with features `client` and `staging` (all three were already in
    `rust-os/Cargo.lock`; the lock now lists them under `infinity-desktop` and
    adds `png` 0.17.16, which `tiny-skia`/`sctk-adwaita` already resolved).
    No new crates beyond that and no `kwin`, `Qt`, `KF6`, `snapd` or
    `infinity-store`.
- **Files:** `rust-os/crates/infinity-desktop/src/bin/infinity-lock.rs` (new),
  `rust-os/crates/infinity-desktop/Cargo.toml`, `rust-os/Cargo.lock`,
  `rust-os/crates/infinity-desktop/src/apps.rs`,
  `rust-os/crates/infinity-desktop/src/bin/infinity-panel.rs`,
  `rust-os/desktop/labwc/rc.xml`, `build-live-iso.sh`, `WORKING.md`.
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`
  (exit 0), `sh -n rust-os/desktop/infinity-session.sh` (exit 0),
  `bash -n build-live-iso.sh` (exit 0) and the `rc.xml` XML parse (exit 0).
  The placeholders and `<margin bottom="@TASKBAR_H@">` in `rc.xml` are
  unchanged; only the `W-l` keybind was added.
- **Not checked:** No display, Wayland session, labwc or PAM login here: the
  lock screen was not started, `ext-session-lock-v1` rendering was not viewed
  on a screen or in QEMU, PAM authentication was not tried with a real
  password, the `W-l` keybind and the Lock buttons were not clicked, and the
  passwordless live-user path was not run at runtime. The US key map,
  wallpaper scaling and font drawing were only compiled. The CI QEMU boot
  test does not press `Super+L`.
- **Next:** Review this diff; after review, run CI and test in a real session
  (`Super+L`, type the installer password, press Enter, check a wrong password
  shows the error and remains locked). Task C (power/idle daemon) and Task D
  (polkit agent) wait for review.

### 2026-12-23 — Task A: D-Bus notification daemon (`org.freedesktop.Notifications`)
- **Agent:** Buffy (Freebuff)
- **Commit:** `pending` (waiting for user review before commit)
- **Changed:** Added a small D-Bus notification server using the `zbus` 4.4
  crate that is already in `Cargo.lock` (via `accesskit_unix`) and
  `futures-lite` 2.7 (also already in the lock):
  - New binary `infinity-notify` (`src/bin/infinity-notify.rs`) owns
    `org.freedesktop.Notifications` on `/org/freedesktop/Notifications` and
    implements `GetCapabilities`, `Notify`, `CloseNotification`,
    `GetServerInformation`, plus the `NotificationClosed` and `ActionInvoked`
    signals. `Notify` gets a record id, replaces the toast and returns the id;
    `CloseNotification` closes the toast when its id is the current one and
    emits `NotificationClosed` (reason 3); a new notification that replaces the
    old toast emits `NotificationClosed` (reason 2) for the old id. If the
    session bus is missing the daemon logs and exits.
  - New shared module `src/notify.rs`: history file
    `$XDG_RUNTIME_DIR/infinity-notifications.tsv` (max 50 records, atomic
    rename write, tabs/newlines cleaned), `record`, `recent`, `clear`,
    `truncate`, `toast_text`. Exposed as `infinity_desktop::notify`.
  - `infinity-panel`: quick settings popup shows the last 3 notifications with
    a Clear button (window height 448 -> 570 in the panel and the session
    placeholder); incoming notifications use the existing `--toast` popup via
    `apps::open_popup("toast", ...)`, so internal panel toasts keep working as
    before. `apps::runtime_dir()` is now `pub`.
  - `rust-os/desktop/infinity-session.sh`: starts `infinity-notify` as the
    desktop user after the session D-Bus socket exists.
  - `build-live-iso.sh`: installs `infinity-notify` to `/usr/bin`.
  - Also applied the patch from the attached `infinity-os-security-v2.txt`
    (entry below): Brave runs with its setuid `chrome-sandbox` instead of
    `--no-sandbox`, `infinity-power` is `root:sudo` mode 4750, and the session
    sets `fs.protected_*`, `fs.suid_dumpable=0`, `kernel.kptr_restrict=1`.
  - No new Rust, system or service dependencies: `zbus` and `futures-lite`
    were already in `rust-os/Cargo.lock`.
- **Files:** `rust-os/crates/infinity-desktop/src/notify.rs` (new),
  `rust-os/crates/infinity-desktop/src/bin/infinity-notify.rs` (new),
  `rust-os/crates/infinity-desktop/src/lib.rs`,
  `rust-os/crates/infinity-desktop/src/apps.rs`,
  `rust-os/crates/infinity-desktop/src/bin/infinity-panel.rs`,
  `rust-os/crates/infinity-desktop/Cargo.toml`, `rust-os/Cargo.lock`,
  `rust-os/desktop/infinity-session.sh`, `build-live-iso.sh`, `WORKING.md`.
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`,
  `sh -n rust-os/desktop/infinity-session.sh`, `bash -n build-live-iso.sh`.
- **Not checked:** No display, session bus, or ISO build here: the daemon was
  not started, `org.freedesktop.Notifications` was not called from a real
  client (for example `notify-send`), the toast/quick settings list were not
  viewed, Brave with the sandbox, the 4750 power helper and the kernel
  sysctls were not tested at runtime. The CI QEMU boot test only checks that
  the session and desktop start.
- **Next:** Review this diff; after review, run CI and test with
  `notify-send "Test" "Hello from D-Bus"`, then Start menu > Quick settings
  for the history list. Task B (lock screen, power daemon, polkit) waits for
  review.

### 2026-12-23 — Brave sandbox, power helper group, kernel hardening
- **Agent:** Claude
- **Commit:** pending
- **Changed:** Brave runs with its setuid sandbox instead of `--no-sandbox`;
  `infinity-power` is `root:sudo 4750`; the session sets `fs.protected_*`,
  `fs.suid_dumpable=0` and `kernel.kptr_restrict=1`.
- **Files:** `build-live-iso.sh`, `rust-os/desktop/infinity-session.sh`, `WORKING.md`
- **Checked:** shell syntax.
- **Not checked:** ISO build, QEMU boot, Brave start, power off.
- **Next:** Run the CI build, then test Brave and power off.

### 2026-12-22 — Security/bug fixes, contributor checks, release cleanup
- **Agent:** OSBuilder (Muse)
- **Commit:** `pending` (this commit; CI run recorded in a follow-up entry)
- **Changed:** Audit fixes, smallest correct set, no refactor:
  - Rust UB: `setenv`/`unsetenv` were called with non-NUL-terminated `b"TZ"`
    in the panel clock and Settings timezone apply; now `b"TZ\0"`, and a
    failed `localtime_r` no longer renders a bogus date.
  - Settings Restart/Power-off called `reboot(2)` as the desktop user and
    silently failed; they now use the setuid `/usr/bin/infinity-power`
    helper (like the panel) and report failure in the status line.
  - Setuid `infinity-power` resolves `sudo`/`env` by absolute path with a
    cleared environment and rejects extra arguments.
  - Popup pid files: a stale PID is only signalled after `/proc/<pid>/cmdline`
    proves it is that `infinity-panel` popup, so a recycled PID (browser,
    editor) is never SIGTERMed by clicking Start/quick settings.
  - Settings no longer interpolates config-file theme names into `sh -c`
    (gsettings runs with argv); timezone and language values from
    `settings.conf` are allowlist-validated before reaching root-owned
    files; cursor size is clamped; the account name for password changes is
    resolved from the real uid, not the spoofable `USER` environment;
    password minimum is 8 characters.
  - `apt_command` ran apt-get as the desktop user and always failed; it now
    uses passwordless sudo when not root, with an honest fallback message.
  - Installer: reserved/existing user names (root, live, system accounts)
    are rejected instead of corrupting `/etc/passwd`; password minimum 8;
    manual root/EFI/swap partitions must be distinct partitions on the
    selected disk and UEFI requires an ESP; the installed user no longer
    gets blanket `NOPASSWD: ALL` — terminal sudo asks for the chosen
    password and only the exact Settings commands are passwordless
    (validated with `visudo -cf` at install time); each installed system
    gets a fresh machine-id instead of the build-time one baked into the ISO.
  - Session: the configured hostname is applied at boot instead of being
    overwritten with `Infinitylinux`; the desktop log file is recreated
    without following a pre-planted symlink as root.
  - Supply chain: Brave, Infinity Task Manager and Infinity Notepad
    downloads are SHA-256-verified against the Brave index / GitHub asset
    digest when published; the Brave index filename is validated; kernel
    .debs are verified against the mainline `CHECKSUMS` file when present.
  - Workflow: least-privilege permissions, actions pinned to commit SHAs,
    checkout credentials are not persisted into the build job that runs
    upstream fetch/build scripts (failure-log pushes get the token in that
    step only), `ci-boot-log.txt` is path-ignored like the build log, and
    the release job validates assets before deleting anything and removes
    older releases/orphan tags only after the replacement exists.
  - Second audit round: release job validates tag/notes/prerelease, targets
    the built commit (`GITHUB_SHA`), only publishes on push to main, and
    main runs are never cancelled mid-release; cargo builds use `--locked`
    with lockfile-keyed caches; CI fails if an upstream app is missing
    instead of publishing an incomplete ISO; a pinned-kernel failure now
    fails the build instead of silently shipping the host kernel; bind
    mounts are always cleaned up and checked before `rm -rf`/squashfs;
    build environment paths are validated; apt mirrors default to HTTPS;
    downloads are HTTPS-only including redirects and GitHub asset URLs are
    host/path validated. Installer removes live-only polkit/NetworkManager
    relaxations from the target, uses a private log/mountpoint with a
    single-instance lock, shows human disk sizes, requires typing the disk
    name to erase, rejects mounted/too-small/non-ext4 manual root
    partitions, and discloses autologin/no-encryption up front. Session
    validates the desktop account and fails closed instead of running the
    desktop as root, keeps root `HOME=/root`, and refuses symlinked labwc
    config paths. Time sync needs two agreeing HTTPS sources within bounds;
    screenshot/Wi-Fi-report outputs are private; the initramfs rescue shell
    is serial-console-only with `infinity.debug=1`; `infinity-power`
    rejects system accounts.
  - Contributors: new `SECURITY.md` (private reporting, live-vs-installed
    scope), new **Checks** workflow for pull requests (cargo check, shell
    syntax, labwc XML; read-only permissions), CONTRIBUTING now describes
    the real CI triggers and dev setup, README layout/release wording fixed,
    PR template asks for the `WORKING.md` entry.
- **Files:** `rust-os/crates/infinity-desktop/src/{system.rs,apps.rs}`,
  `rust-os/crates/infinity-control/src/{lib.rs,settings.rs,bin/infinity-power.rs}`,
  `rust-os/desktop/{infinity-install.sh,infinity-session.sh,time-sync.sh,infinity-screenshot.sh,infinity-wifi-report.sh}`,
  `rust-os/boot/initramfs-init.sh`,
  `rust-os/scripts/fetch-upstream-apps.sh`, `build-live-iso.sh`,
  `.github/workflows/{build-live-iso.yml,checks.yml}`,
  `.github/PULL_REQUEST_TEMPLATE.md`, `SECURITY.md`, `CONTRIBUTING.md`,
  `README.md`, `WORKING.md`.
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`
  passes locally; `sh -n`/`bash -n` on every shell script; labwc `rc.xml`
  XML parse; both workflow YAML files parse; the generated sudoers sample
  passes `visudo -cf`; GitHub shows exactly one release (`v1.0.0-beta`) and
  one tag before this push, so there were no older releases left to delete.
- **Not checked:** No display or real hardware: Settings power buttons,
  installer partitioning/sudoers on a real disk, Wi-Fi, and the new
  passwordless-sudo allowlist were not run on a laptop. The ISO build and
  QEMU boot test are CI's job for this push. Wi-Fi passwords still pass
  through `nmcli` argv, upstream git clones (File Manager, Zorin themes,
  Limine) are still unpinned, and Brave still runs with `--no-sandbox`;
  those need design decisions, not drive-by fixes.
- **CI run 50:** failed in the ISO build step: the new kernel CHECKSUMS
  parser picked the SHA-1 entry (listed first) and compared it as SHA-256,
  so the pinned-kernel fail-closed check correctly refused the download.
  Fixed by only accepting 64-hex-digit digests; rerun pending.
- **Next:** Watch the CI run for this push (ISO build + QEMU boot + release
  job replacing `v1.0.0-beta`); record the run number here; then test the
  installer and Settings on the Dell laptop, especially terminal `sudo`
  prompting for the password and Settings timezone/firewall/updates still
  working through the narrow sudoers allowlist.

### 2026-12-21 — GPL-3.0-or-later licensing, NOTICE.md and SPDX headers
- **Agent:** Buffy (Freebuff)
- **Commit:** `d8d3d91`
- **Changed:** Added the full unmodified GNU GPL v3.0 text as `LICENSE`
  (copied from `/usr/share/common-licenses/GPL-3`). Added `NOTICE.md` with
  the beta/as-is disclaimer, component license breakdown (Infinity Desktop +
  build scripts GPL-3.0-or-later, Linux kernel Ubuntu Mainline GPL-2.0, Ubuntu
  26.04 LTS packages under their own licenses, vendored `egui_term` MIT) and
  the Canonical/Ubuntu trademark disclaimer. Set the license of the Infinity
  Rust crates to `GPL-3.0-or-later` (workspace `rust-os/Cargo.toml` and
  `infinity-desktop`, `infinity-control`, `infinity-init`, `udev-rs` explicit
  `license = "GPL-3.0-or-later"`). Added SPDX + copyright headers
  (`Copyright (C) 2026 Infinity OS Contributors`) to 16 original `.rs` files
  and 10 `.sh` scripts after the shebang. Updated `README.md` with a `## License`
  section and `CONTRIBUTING.md` licence paragraph. No code logic changed.
  `rust-os/crates/egui_term/` (vendored, MIT) was left untouched.
- **Files:** `LICENSE`, `NOTICE.md`, `README.md`, `CONTRIBUTING.md`,
  `rust-os/Cargo.toml`, `rust-os/crates/{infinity-desktop,infinity-control,infinity-init,udev-rs}/Cargo.toml`,
  16 `.rs` files in `rust-os/crates/{infinity-desktop,infinity-control,infinity-init,udev-rs}/src`,
  10 `.sh` files (`build-live-iso.sh`, `rust-os/boot/initramfs-init.sh`,
  `rust-os/desktop/*.sh`, `rust-os/scripts/*.sh`, `scripts/inspect-live-boot.sh`).
- **Checked:** `cargo check --workspace` still passes; `sh -n`/`bash -n` on the
  edited scripts; header scan of all `.rs`/`.sh` files.
- **Not checked:** No runtime or ISO build here (comment-only source changes).
- **Next:** Watch the CI run for this push (ISO build + QEMU boot + release job).

### 2026-12-21 — Beta laptop fixes: labwc 0.9, panel split, touchpad, icons, disks, docs for contributors
- **Agent:** Buffy (Freebuff)
- **Commit:** `ed5a570`
- **Changed:** Fixed the Beta 3 failures reported from a Dell laptop. Root
  causes: (1) the session copied the CI host's labwc 0.7.1 instead of Ubuntu
  26.04's 0.9.3, so labwc died when lazy Xwayland closed after 30 s idle and
  the restart loop followed; (2) the desktop shell was a raised maximized
  window and hid apps / made shortcuts look dead; (3) `SnapToRegion` app rules
  and missing server decorations gave start-menu-sized windows with no
  window buttons; (4) rc.xml used libinput category `touch` (touchscreen)
  instead of `touchpad`; (5) bundled fallback PNGs were installed over the
  real system icons (fake Brave icon); (6) power buttons called `reboot(2)` as
  a normal user. New architecture: `infinity-desktop` is a fullscreen
  always-on-bottom background; new `infinity-panel` binary is an always-on-top
  taskbar plus popup windows (`--start`, `--quick`, `--network`,
  `--windowmenu`, `--toast`, `--drives` = This PC disks via lsblk +
  udisksctl); `rc.xml` became a template with `@...@` tokens filled by
  `infinity-session.sh` from DRM sysfs (taskbar strip, popup positions,
  `<margin bottom=56>`); window rules request server decorations for
  `infinity-*`, `*notepad*`, `*file-manager*`, `*task-manager*`; desktop icons
  use a multi-column grid with drag reorder; new setuid `infinity-power` bin;
  rootfs loop now installs `labwc cage seatd udisks2 ntfs-3g exfatprogs`;
  session exports `NO_AT_BRIDGE=1`, `GTK_A11Y=none`, WebKitGTK env vars and
  starts a session D-Bus; bundled icon install loop removed; release is one
  rolling `v1.0.0-beta` (no numbered beta tags); added `CONTRIBUTING.md`, PR
  and issue templates, updated README, AGENTS.md, DESKTOP-CUSTOMIZATION.md,
  rust-os/README.md and release notes.
- **Files:** `rust-os/crates/infinity-desktop/src/{apps.rs,main.rs,lib.rs,system.rs,bin/infinity-panel.rs}`,
  `rust-os/crates/infinity-desktop/Cargo.toml`,
  `rust-os/crates/infinity-control/src/{settings.rs,bin/infinity-power.rs}`,
  `rust-os/crates/infinity-control/Cargo.toml`,
  `rust-os/crates/infinity-init/src/main.rs`, `rust-os/desktop/labwc/rc.xml`,
  `rust-os/desktop/infinity-session.sh`, `build-live-iso.sh`, `RELEASE`,
  `.github/workflows/build-live-iso.yml`, `rust-os/Cargo.toml`,
  `docs/RELEASE-NOTES-1.0-BETA.md`, `CONTRIBUTING.md`,
  `.github/PULL_REQUEST_TEMPLATE.md`, `.github/ISSUE_TEMPLATE/*`, `README.md`,
  `AGENTS.md`, `docs/DESKTOP-CUSTOMIZATION.md`, `rust-os/README.md`.
- **Checked:** `cargo check --workspace` (exit 0, two warnings fixed),
  `sh -n`/`bash -n` on the session and build scripts, `rc.xml` XML parse,
  YAML parse of the workflow, shell calculation of the rc.xml tokens.
- **Not checked:** No display or real hardware here: the ISO was not built
  locally and the new taskbar, Start menu, popups, window titlebars, touchpad
  tap, icons, disks and power helper were not viewed running. Only the CI
  QEMU boot test and a real laptop test can confirm the Beta fixes.
- **Next:** Watch the CI run for this push (ISO build + QEMU boot + release
  job replacing `v1.0.0-beta.3` with `v1.0.0-beta`); then test on the Dell
  laptop and report anything that still fails.

### 2026-12-21 — Beta 3 CI run 47 passed; release v1.0.0-beta.3 published
- **Agent:** Codebuff / Buffy
- **Commit:** `f814947`
- **Changed:** No code change. CI run 47 (`f814947`) built the ISO, passed the
  QEMU UEFI boot test and the release job deleted `v1.0.0-beta.2` and published
  **Infinity-OS 1.0 Beta 3** (`v1.0.0-beta.3`, prerelease) with
  `infinity-os-1.0.0-beta.3-x86_64-live.iso` and its `.sha256`.
- **Files:** `WORKING.md`
- **Checked:** GitHub release page shows only `v1.0.0-beta.3`; the Beta 2 tag
  URL returns 404; the release lists both assets. QEMU boot test passed, so the
  new session started labwc and the desktop shell within the test window.
- **Not checked:** Real laptop boot, wallpaper/icon look, app launch above the
  desktop, audio, Bluetooth and the installer were not viewed or run.
- **Next:** Boot `v1.0.0-beta.3` from Ventoy on the Dell laptop and report what
  the screen shows (desktop start count, icons, app launch, wallpapers).

### 2026-12-21 — Beta 3: desktop/icon/launch fixes, wallpapers, no Snap, faster boot
- **Agent:** Codebuff / Buffy
- **Commit:** `9be6663`
- **Changed:**
  - **Desktop crashes / black screen:** `infinity-session.sh` waits for DRM card
    and input event nodes before labwc starts, starts NetworkManager, the Wi-Fi
    rescan, Flatpak setup and time sync in the background so the compositor
    starts sooner, stops a stale `infinity-desktop` before a compositor restart
    or cage fallback, and starts the session D-Bus bus.
  - **Apps open above the desktop:** `infinity-desktop` is now a borderless
    maximized window with app id `infinity-desktop` (not a fullscreen
    toplevel, which stays above app windows in labwc). New labwc window rule
    `infinity-desktop`: no server decoration, skipTaskbar, skipWindowSwitcher,
    action Lower. Autostart starts one shell instance only. Desktop, Start menu
    and taskbar launches show an "Opening ..." toast at once.
  - **Icons:** new `src/icons.rs` + `image` dependency. Loads the original PNG
    icon from the system icon themes / `.desktop` entries when present (Brave,
    Infinity File Manager, Infinity Task Manager, other apps), falls back to
    bundled assets, and resizes with Lanczos3 to the exact drawn pixel size
    (cached textures). Taskbar window buttons show the real app icon;
    unknown apps get a vector window glyph. New 512 px notepad-and-pencil
    `assets/notepad.png` replaces the "IN|" initials icon (upstream icon
    install removed).
  - **Windows 11 look:** glass translucent taskbar, pinned app grid Start menu
    with 44 px icons, larger desktop shortcuts (54 px icons, 96 px cells) with
    shadowed labels, wider Start menu.
  - **Wallpapers:** six new 1392x752 wallpaper pictures in
    `assets/wallpapers/` installed to `/usr/share/backgrounds/infinity/`.
    Shell paints them cover-cropped at screen pixel size; Settings shows
    thumbnail previews; `infinity-settings --personalization` opens that page
    from the desktop "Change wallpaper" menu. Custom `image:` paths still work.
  - **No Snap:** removed `snapd` and `gnome-software-plugin-snap` from the
    rootfs packages and Snap from the session, desktop text, Settings, README,
    AGENTS and docs. Only Ubuntu APT packages and Flatpak remain.
  - **Boot speed and services:** `udev-rs --coldplug` runs in parallel on 8
    threads and no longer blocks `infinity-init`; the session starts PipeWire,
    WirePlumber, pipewire-pulse (as the desktop user on the session bus) and
    bluetoothd; rootfs packages add `pipewire pipewire-pulse pipewire-alsa
    wireplumber alsa-utils bluez` (optional loop).
  - **Version/release:** `1.0.0-beta.3`, tag `v1.0.0-beta.3`, name
    "Infinity-OS 1.0 Beta 3", new `docs/RELEASE-NOTES-1.0-BETA-3.md`; the CI
    release job replaces `v1.0.0-beta.2`.
- **Files:** `rust-os/crates/infinity-desktop/src/icons.rs` (new),
  `src/main.rs`, `src/lib.rs`, `Cargo.toml`, `assets/notepad.png`,
  `assets/wallpapers/*.png` (new), `rust-os/crates/infinity-control/src/settings.rs`,
  `rust-os/desktop/infinity-session.sh`, `rust-os/desktop/labwc/rc.xml`,
  `rust-os/crates/infinity-init/src/main.rs`, `rust-os/crates/udev-rs/src/main.rs`,
  `rust-os/Cargo.toml`, `rust-os/Cargo.lock`, `build-live-iso.sh`, `RELEASE`,
  `.github/workflows/build-live-iso.yml`, `README.md`, `rust-os/README.md`,
  `AGENTS.md`, `docs/DESKTOP-CUSTOMIZATION.md`, `docs/RELEASE-NOTES-1.0-BETA-3.md`
  (new), `WORKING.md`
- **Checked:** `cargo check --workspace` passed, `bash -n build-live-iso.sh`,
  `sh -n rust-os/desktop/infinity-session.sh` and the `rc.xml` XML parse passed.
- **Not checked:** UI look on a display, launch behavior on real hardware,
  labwc stability on the Dell laptop, audio/Bluetooth hardware, installer.
  CI build and QEMU boot result were pending at commit time.
- **Next:** Check CI run result, verify the Beta 3 release, then boot on the
  laptop: check desktop appears without restarts, icons are sharp, apps open
  above the desktop, wallpaper changes live, and Sound/Bluetooth settings.

### 2026-12-20 — Beta 2 CI run 46 passed; release v1.0.0-beta.2 published
- **Agent:** Codebuff / Buffy
- **Commit:** `bd7ac67`
- **Changed:** No code change. CI run 46 (`bd7ac67`) built the ISO, passed the
  QEMU UEFI boot test and the release job deleted `v1.0.0-beta` and published
  **Infinity-OS 1.0 Beta 2** (`v1.0.0-beta.2`, prerelease) with
  `infinity-os-1.0.0-beta.2-x86_64-live.iso` and its `.sha256`.
- **Files:** `WORKING.md`
- **Checked:** GitHub release page shows only `v1.0.0-beta.2`; the old tag URL
  returns 404; the release lists both assets. QEMU boot test passed, so labwc
  ran as the `live` user via setpriv/seatd and the desktop log reached ttyS0.
- **Not checked:** Real laptop boot, Intel Wi-Fi firmware, Xwayland apps and the
  disk installer were not run on real hardware.
- **Next:** Boot `v1.0.0-beta.2` from Ventoy on the Dell laptop and test the
  installer on a spare disk.

### 2026-12-20 — Beta 2: fix laptop crash, Intel firmware, installer, green terminal
- **Agent:** Codebuff / Buffy
- **Commit:** `ecc4f25`
- **Changed:**
  - **Session/labwc crash fixes:** `rc.xml` `Alt+Print` -> `A-Print` (fixes the
    rcxml "expect <keybind key=>" errors and "Invalid keybind"). Session
    launches labwc with `setsid -w` in its own session, logs full output,
    restarts it, and after two quick exits falls back to cage. Xwayland runs
    with `XWAYLAND_NO_GLAMOR=1` and `WLR_NO_HARDWARE_CURSORS=1` in software
    mode; `infinity.softgpu=1` and `infinity.gl=1` are handled. The "safe GPU"
    Limine entry no longer uses `nomodeset`. The session script also moved
    polkitd/packagekitd/Flatpak/snap out of the NetworkManager `if` block.
  - **Desktop user:** session detects the desktop user (`/etc/infinity/desktop-user`,
    then `live`, then the first uid 1000+ user), chowns `XDG_RUNTIME_DIR`, and
    starts labwc/cage with `setpriv --reuid --regid --init-groups`. seatd is
    started on `/run/seatd.sock` (group video). A root tail pump copies
    `/tmp/infinity-desktop.log` to ttyS0 so CI still sees desktop logs.
  - **Wi-Fi firmware:** `install_firmware` now decompresses `.zst`/`.xz`/`.gz`
    firmware to plain names and matches compressed variants (fixes
    iwlwifi-8265 "no suitable firmware found").
  - **Green terminal:** terminal palette has a green foreground/background tint;
    `/etc/profile.d/infinity-shell.sh` sets a green `\u@Infinitylinux` prompt,
    green LS_COLORS and aliases; hostname is `Infinitylinux`.
  - **Home paths:** Rust desktop/settings use `$HOME` instead of `/home/live`;
    screenshot and Wi-Fi report scripts use `$HOME`.
  - **Installer:** new `rust-os/desktop/infinity-install.sh` (whiptail TUI:
    language, keyboard, timezone, hostname, user, password, sudo, automatic or
    cfdisk partitioning, copy from `/mnt/live-ro`, fstab, GRUB UEFI/BIOS,
    initramfs). New desktop/start-menu app "Install Infinity OS" with a drawn
    green icon. Initramfs binds the squashfs lower layer to `/mnt/live-ro`.
    Rootfs packages added: whiptail, rsync, locales, gdisk, parted, dosfstools,
    fdisk, efibootmgr, initramfs-tools, grub packages, shim-signed.
  - **Release:** version `1.0.0-beta.2`, tag `v1.0.0-beta.2`, name
    "Infinity-OS 1.0 Beta 2"; workflow release job now deletes older
    releases/tags and recreates the release. New
    `docs/RELEASE-NOTES-1.0-BETA-2.md`. Corrected stale Current state lines
    (Store references, run 42/43 artifact, old README ISO name).
- **Files:** `rust-os/desktop/infinity-session.sh`,
  `rust-os/desktop/infinity-install.sh` (new),
  `rust-os/desktop/infinity-screenshot.sh`,
  `rust-os/desktop/infinity-wifi-report.sh`,
  `rust-os/desktop/labwc/rc.xml`, `rust-os/boot/initramfs-init.sh`,
  `rust-os/boot/limine.conf`, `build-live-iso.sh`,
  `.github/workflows/build-live-iso.yml`, `RELEASE`,
  `rust-os/Cargo.toml`, `rust-os/Cargo.lock`,
  `rust-os/crates/infinity-init/src/main.rs`,
  `rust-os/crates/infinity-desktop/src/main.rs`,
  `rust-os/crates/infinity-desktop/src/system.rs`,
  `rust-os/crates/infinity-desktop/src/terminal.rs`,
  `rust-os/crates/infinity-control/src/lib.rs`,
  `rust-os/crates/infinity-control/src/settings.rs`, `README.md`, `AGENTS.md`,
  `docs/RELEASE-NOTES-1.0-BETA-2.md` (new), `WORKING.md`
- **Checked:** `sh -n`/`bash -n` on the changed scripts, `rc.xml` XML parse,
  `cargo check --workspace` passed locally.
- **Not checked:** No real-hardware boot; installer, GRUB, partitioning,
  auto-login desktop user, Xwayland without GLAMOR, Wi-Fi firmware and the
  green terminal were not viewed at runtime. CI build/QEMU result pending.
- **Next:** Read the new CI run logs (`ci-boot-log.txt` if it fails), fix any
  build/boot error, then test the Beta 2 ISO on the laptop and run the
  installer on a spare disk.

### 2026-12-20 — Infinity-OS 1.0 Beta GitHub release
- **Agent:** Codebuff / Buffy
- **Commit:** `5430541`
- **Changed:**
  - Version is now `1.0.0-beta` in the workspace, the init banner and the
    default `ISO_NAME`, so the ISO is
    `infinity-os-1.0.0-beta-x86_64-live.iso`.
  - New root `RELEASE` file (`tag=v1.0.0-beta`, name, notes file,
    `prerelease=true`) tells CI what to publish.
  - `.github/workflows/build-live-iso.yml`: dropped the `v*` tag trigger (the
    job creates the tag itself, so a tag push can no longer start a second
    1.2 GB build) and replaced the tag-only `softprops/action-gh-release` step
    with a new `release` job. After a passing build on `main` it reads
    `RELEASE`, downloads the tested `infinity-os-live-iso` artifact from the
    same run and creates the release once with `gh release create`
    (`contents: write`, prerelease, `--target main`). If the release already
    exists it logs a notice and leaves it unchanged.
  - New `docs/RELEASE-NOTES-1.0-BETA.md`: download, checksum, USB write,
    features and known limits. README now points at the release first.
- **Files:** `RELEASE` (new), `docs/RELEASE-NOTES-1.0-BETA.md` (new),
  `.github/workflows/build-live-iso.yml`, `rust-os/Cargo.toml`,
  `rust-os/Cargo.lock`, `rust-os/crates/infinity-init/src/main.rs`,
  `build-live-iso.sh`, `README.md`, `AGENTS.md`, `WORKING.md`
- **Checked:** YAML parse of the workflow, version strings, `cargo check` and
  shell/XML syntax of the touched files.
- **Result:** workflow run 45 (`7b2c770`) passed the QEMU boot test, then the
  `release` job created **Infinity-OS 1.0 Beta** (`v1.0.0-beta`, prerelease)
  with `infinity-os-1.0.0-beta-x86_64-live.iso` (1364 MB) and its `.sha256`.
  URL: https://github.com/zawarbaigofficial/Infinity-OS/releases/tag/v1.0.0-beta
- **Not checked:** The release page and the downloaded ISO were not viewed on
  a display. GUI still not viewed.
- **Next:** Download the release ISO and boot it on hardware. For a later
  version, change `tag`/`name` in `RELEASE`; the job creates each release once.

### 2026-12-18 — Remove Store, add GNOME Software + Zorin themes + Notepad + taskbar windows
- **Agent:** Codebuff / Buffy
- **Commit:** pending
- **Changed:**
  - **Infinity Store removed:** deleted `src/store.rs`, the `infinity-store`
    binary and asset, its desktop entry, icon install and all desktop/menu
    references. Replaced by Ubuntu's **GNOME Software** (`gnome-software`) in
    the desktop app list, taskbar, Start menu and Settings → Apps.
  - **Software backends:** rootfs installs `gnome-software`, `packagekit`,
    `polkitd`, `flatpak`, `gnome-software-plugin-flatpak`, `snapd`,
    `gnome-software-plugin-snap` (each optional, so a missing package does not
    fail the build). Flathub remote is added at build time. A polkit rule lets
    the `live` user install/remove packages without a prompt. The session
    starts `polkitd` and `packagekitd`, adds Flathub and logs flatpak/snap.
    Snapd still needs systemd; this is documented as a live-session limit.
  - **Zorin themes:** fetch script clones `ZorinOS/zorin-desktop-themes` and
    `ZorinOS/zorin-icon-themes`; build copies the `Zorin*` themes/icons into
    the rootfs `/usr/share/themes` and `/usr/share/icons`. Defaults are
    `ZorinBlue-Dark` GTK theme, `Zorin` icons, Adwaita cursor 24 px, dark mode.
  - **Settings:** new GTK theme / icon pack / cursor / dark-light mode / taskbar
    layout controls, accent, "Apply theme system-wide" and "Reset Infinity
    defaults". Apply writes GTK 3/4 `settings.ini`, labwc environment, user
    `themerc-override` and `Infinity` theme, gsettings keys and settings.conf,
    then runs `labwc --reconfigure`. Sidebar is collapsible (compact/expanded,
    saved as `settings_sidebar_compact`). Apps card opens GNOME Software.
  - **Desktop shell:** taskbar layout pref (`center` / `left`); real open-window
    list from `wlr-foreign-toplevel-management` (`src/windows.rs`, new
    `wayland-client` + `wayland-protocols-wlr` deps): click focuses, middle-click
    closes, right-click menu has Switch/Restore, Minimize, Maximize, Close.
    Pinned apps show running indicators. Desktop icons can be dragged to
    reorder (saved in `desktop_order.conf`). Infinity Notepad icon/app added.
  - **Infinity Notepad:** fetch script gets the latest x64 `.tar.gz` release;
    build installs `/opt/infinity-notepad`, wrapper, icon, desktop entry, MIME
    associations (default for text/plain, Markdown, source and config files;
    HTML stays with Brave) and a GitHub auto-update helper. Directories are
    owned by `live` so both Notepad and Task Manager updaters can write.
  - **labwc:** added `Super+N` Notepad, `Super+S` Software, `Alt+Space` window
    client menu, `Super+Shift+S` screenshot, and window rules for Notepad and
    Software; removed the Store rule.
  - **Docs:** new `docs/DESKTOP-CUSTOMIZATION.md` (theme sources, removed
    packages, shortcuts, customization files); README/rust-os README/AGENTS
    updated.
- **Files:** `build-live-iso.sh`, `.github/workflows/build-live-iso.yml`
  (unchanged in this round), `rust-os/scripts/fetch-upstream-apps.sh`,
  `rust-os/desktop/infinity-session.sh`, `rust-os/desktop/labwc/rc.xml`,
  `rust-os/crates/infinity-desktop/Cargo.toml`, `src/lib.rs`, `src/main.rs`,
  `src/system.rs`, `src/windows.rs` (new), `assets/notepad.png` (new),
  `assets/software.png` (renamed from `store.png`),
  `rust-os/crates/infinity-control/Cargo.toml`, `src/lib.rs`, `src/settings.rs`,
  deleted `src/store.rs` and `assets/store.png`, `README.md`, `rust-os/README.md`,
  `AGENTS.md`, `docs/DESKTOP-CUSTOMIZATION.md` (new)
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`
  passed; `bash -n build-live-iso.sh`, `bash -n
  rust-os/scripts/fetch-upstream-apps.sh`, `sh -n
  rust-os/desktop/infinity-session.sh` passed; `rc.xml` XML parse passed.
- **Not checked:** No ISO was built locally (needs root/Ubuntu host). GUI not
  viewed; Zorin theme sync, window list, drag reorder, GNOME Software installs
  (APT/Flatpak/Snap), Notepad auto-update and `Alt+Space` menu are untested at
  run time. CI run result not yet known.
- **Next:** Let the live ISO workflow build; boot the ISO and test Software
  installs, theme switching, window list buttons, Notepad default open and
  auto-update. Snap packages remain limited by the non-systemd init.

### 2026-12-18 — Wi-Fi reliability, real terminal window, quick settings, workspaces
- **Agent:** Codebuff / Buffy
- **Commit:** `e19dc6e`
- **Changed:**
  - **Wi-Fi build/rootfs:** rootfs installs `iw`, `pciutils` and `usbutils` for
    diagnostics. `install_firmware` now copies a broader wireless firmware list
    and adds every firmware file referenced by wireless, USB-network and
    Bluetooth modules via `modinfo -F firmware` (covers rt2870, mt7925, rsi,
    mwifiex, Intel and others). It logs the firmware file count and warns when
    no firmware was copied.
  - **Session:** loads Wi-Fi/USB drivers by PCI/USB modalias after udev, logs
    wireless PHY, loaded drivers and recent Wi-Fi dmesg when no PHY exists,
    waits longer for NetworkManager, and bounds `nmcli device wifi rescan` with a
    timeout.
  - **Wi-Fi UI:** periodic scans read NetworkManager's cached list
    (`--rescan no`) instead of forcing a radio scan every 10 s; explicit Refresh
    forces a scan with a 25 s timeout. Connected SSID uses the active scan
    result. Enable-Wi-Fi waits for the radio and reports success even if the
    first scan is still running.
  - **Diagnostics:** new `infinity-wifi-report` command writes
    `/home/live/wifi-report.txt` with `lspci -nnk`, `lsusb`, `ip -d link`,
    `rfkill`, `iw dev`, `nmcli`, logs, modules and dmesg. Settings → Network has
    a **Save Wi-Fi report** button.
  - **Real window management:** new `infinity-terminal` binary is a normal
    labwc-managed Wayland window (move, resize, snap, maximize, minimize,
    Alt+Tab) instead of an in-app floating window. Desktop, taskbar, Start menu
    and right-click menu launch it externally. Crate is now a lib with two bins.
  - **labwc:** added four workspaces (`Super+1..4`, `Super+Shift+1..4`),
    `Alt+Shift+Tab` previous window, `Super+H` minimize, `Super+Return` terminal,
    window switcher, focus settings and a custom `Infinity` theme.
  - **Shell UI:** new taskbar Quick settings panel (click clock/battery/volume)
    with Wi-Fi/Ethernet state, Turn Wi-Fi on, battery detail, display size,
    date/time, recent notifications, Settings/Task Manager/Screenshot/power
    actions. UI scale 75-200% (`ui_scale`) is saved in settings and applied to
    desktop, terminal, Settings and Store.
- **Files:** `build-live-iso.sh`, `rust-os/desktop/infinity-session.sh`,
  `rust-os/desktop/infinity-wifi-report.sh` (new),
  `rust-os/desktop/labwc/rc.xml`,
  `rust-os/desktop/labwc/themes/Infinity/labwc/themerc` (new),
  `rust-os/crates/infinity-desktop/Cargo.toml`, `src/lib.rs` (new),
  `src/main.rs`, `src/network.rs`, `src/system.rs`, `src/terminal.rs`,
  `src/bin/infinity-terminal.rs` (new), `rust-os/crates/infinity-control/src/lib.rs`,
  `rust-os/crates/infinity-control/src/settings.rs`, `README.md`
- **Checked:** `cargo check --workspace --manifest-path rust-os/Cargo.toml`
  passed; `sh -n` on session and Wi-Fi report scripts passed; `bash -n
  build-live-iso.sh` passed; `rc.xml` XML parse passed. Workflow run 43 built
  the ISO (including new firmware copy and terminal binary) and passed the
  QEMU boot test. Artifacts `infinity-os-live-iso` and
  `infinity-os-live-iso-main-43` (about 1.22 GB each).
- **Not checked:** GUI not viewed; no real Wi-Fi hardware test; quick settings,
  workspaces, terminal snapping/Alt+Tab and Wi-Fi report not run on hardware.
- **Next:** Boot run 43 on a laptop, run `infinity-wifi-report` if Wi-Fi fails,
  and verify terminal snapping, Alt+Tab, workspaces and quick settings visually.

### 2026-12-18 — Add AGENTS.md and WORKING.md for multi-agent work
- **Agent:** Codebuff / Buffy
- **Commit:** pending
- **Changed:** Added root instructions for AI agents and a shared work log so
  multiple agents can see what is done, what was checked and what is next.
- **Files:** `AGENTS.md`, `WORKING.md`
- **Checked:** Read repo layout, `README.md` and
  `.github/workflows/build-live-iso.yml`. Markdown-only change; no build needed.
  `**.md` files are ignored by the ISO workflow trigger.
- **Not checked:** No runtime or GUI behavior changed.
- **Next:** Boot the latest ISO and work through the unverified items above.

### 2026-12-17 — Fix labwc startup; run 42 passes QEMU boot test
- **Agent:** Codebuff / Buffy
- **Commit:** `faf37b1`
- **Changed:** Removed `export WAYLAND_DISPLAY=wayland-0` from
  `infinity-session.sh`. labwc must create its own DRM backend; the exported
  variable made it try a missing nested Wayland display. Removed the unsupported
  `ToggleShowDesktop` keybind (`W-d`) from `labwc/rc.xml`. Deleted the captured
  `ci-boot-log.txt` from the previous failed run.
- **Files:** `rust-os/desktop/infinity-session.sh`,
  `rust-os/desktop/labwc/rc.xml`, removed `ci-boot-log.txt`
- **Checked:** `sh -n rust-os/desktop/infinity-session.sh`, XML parse of
  `rc.xml`. Workflow run 42 built the ISO and passed the QEMU smoke test;
  artifacts uploaded. Boot log from run 41 showed NetworkManager connected on
  `ens3`, XWayland found, udev and resolute data working.
- **Not checked:** UI appearance and hardware Wi-Fi/battery.
- **Next:** Manual boot test on hardware.

### 2026-12-17 — Capture live boot log from run 41 failure
- **Agent:** GitHub Actions CI (`infinity-ci`)
- **Commit:** `67e226b`
- **Changed:** CI committed `ci-boot-log.txt` because run 41 timed out in QEMU.
  The log showed labwc `unable to create backend` repeated every second.
- **Files:** `ci-boot-log.txt` (removed later in `faf37b1`)
- **Checked:** Read log lines for session, NetworkManager, udev, XWayland.
- **Not checked:** Not applicable.
- **Next:** Fixed in `faf37b1`.

### 2026-12-17 — Preserve Ubuntu 26.04 loader and udev/XKB data
- **Agent:** Codebuff / Buffy
- **Commit:** `833ef77`
- **Changed:** Fixed run 40 build failure where the build-host dynamic loader
  overwrote the Ubuntu 26.04 loader and chroot commands segfaulted. The loader is
  now copied only if missing; rootfs udev/XKB/font data is kept.
- **Files:** `build-live-iso.sh`
- **Checked:** Workflow run 41 build step succeeded.
- **Not checked:** QEMU failed in run 41 due to the separate session issue.
- **Next:** Fixed in `faf37b1`.

### 2026-12-17 — Major feature update: Ubuntu 26.04, Settings, Store, network, desktop
- **Agent:** Codebuff / Buffy
- **Commit:** `4ad9c12`
- **Changed:** Switched rootfs to Ubuntu 26.04 LTS (`resolute`) and linked APT to
  its repositories. Installed rootfs runtime packages (NetworkManager,
  wpa_supplicant, D-Bus, sudo, ufw, grim, XWayland, curl, tzdata, fonts, etc.).
  Added native Rust `infinity-control` crate with Settings and Store binaries.
  Added real network parsing and Wi-Fi control, battery and timezone clock,
  time-sync helper, screenshot helper, right-click desktop menu, wallpaper and
  accent personalization, PNG app icons, labwc window rules, XWayland and Wine
  prefix setup, and Time & Language settings. Updated session, `rc.xml`,
  workflow QEMU timeout (600 s), READMEs and workspace version `1.5.0`.
- **Files:** `build-live-iso.sh`, `.github/workflows/build-live-iso.yml`,
  `rust-os/crates/infinity-desktop/src/main.rs`,
  `rust-os/crates/infinity-desktop/src/network.rs`,
  `rust-os/crates/infinity-desktop/src/system.rs`,
  `rust-os/crates/infinity-control/*`, `rust-os/desktop/*`,
  `rust-os/crates/infinity-desktop/assets/*.png`, `README.md`,
  `rust-os/README.md`, `rust-os/Cargo.toml`
- **Checked:** `cargo check --workspace` passed. QEMU run 41 reached the live
  session but labwc failed to start (fixed in `faf37b1`).
- **Not checked:** UI on a display, real Wi-Fi, battery, Store installs.
- **Next:** Run 42 verification.

### Before 2026-12-17 — Earlier milestone
- **Agent:** Earlier agent sessions
- **Changed:** Replaced Mission Center with Infinity Task Manager v0.6.0 (with
  auto-update and `Ctrl+Shift+Esc` window shortcut), fixed
  `libwayland-egl.so.1`, added Limine hybrid BIOS/UEFI boot, labwc Wayland
  desktop, Rust init, `udev-rs`, tabbed terminal, and ran workflow run 39 with
  ISO artifacts.
- **Checked:** Run 39 succeeded.
- **Not checked:** Full details are in the git history before `4ad9c12`.
