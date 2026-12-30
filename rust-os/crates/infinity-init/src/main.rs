// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Infinity OS Contributors
use nix::mount::{mount, MsFlags};
use nix::sys::stat::{makedev, mknod, Mode, SFlag};
use nix::sys::wait::{waitpid, WaitPidFlag};
use nix::unistd::Pid;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Child, Command};
use std::thread;
use std::time::{Duration, Instant};

fn is_splash_enabled() -> bool {
    if let Ok(cmdline) = fs::read_to_string("/proc/cmdline") {
        let args: Vec<&str> = cmdline.split_whitespace().collect();
        let has_splash = args.contains(&"splash");
        let disabled = args.contains(&"infinity.splash=0")
            || args.contains(&"nosplash")
            || args.contains(&"infinity.debug=1");
        has_splash && !disabled
    } else {
        false
    }
}

/// Log to the boot log and serial port (ttyS0) so QEMU/CI can see it; only
/// print to the console (tty0) when the splash is disabled, so init/udev
/// text never leaks over the boot splash.
fn log_line(msg: &str, splash_enabled: bool) {
    if !splash_enabled {
        println!("{}", msg);
        let _ = std::io::stdout().flush();
    }
    if let Ok(mut log_file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("/run/infinity-boot.log")
    {
        let _ = writeln!(log_file, "{}", msg);
    }
    if let Ok(mut serial) = fs::OpenOptions::new().append(true).open("/dev/ttyS0") {
        let _ = writeln!(serial, "{}", msg);
    }
}

fn is_mounted(target: &str) -> bool {
    if let Ok(mounts) = fs::read_to_string("/proc/mounts") {
        for line in mounts.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2 && parts[1] == target {
                return true;
            }
        }
    }
    false
}

fn ensure_dir(path: &str) {
    if !Path::new(path).exists() {
        let _ = fs::create_dir_all(path);
    }
}

fn mount_pseudo_filesystems(splash_enabled: bool) {
    let mounts: &[(&str, &str, &str, MsFlags, Option<&str>)] = &[
        ("proc", "/proc", "proc", MsFlags::MS_NOSUID | MsFlags::MS_NODEV | MsFlags::MS_NOEXEC, None),
        ("sysfs", "/sys", "sysfs", MsFlags::MS_NOSUID | MsFlags::MS_NODEV | MsFlags::MS_NOEXEC, None),
        ("devtmpfs", "/dev", "devtmpfs", MsFlags::MS_NOSUID, None),
        ("devpts", "/dev/pts", "devpts", MsFlags::MS_NOSUID | MsFlags::MS_NOEXEC, None),
        ("tmpfs", "/dev/shm", "tmpfs", MsFlags::MS_NOSUID | MsFlags::MS_NODEV, Some("size=256m")),
        ("tmpfs", "/run", "tmpfs", MsFlags::MS_NOSUID | MsFlags::MS_NODEV, Some("size=128m")),
        ("tmpfs", "/tmp", "tmpfs", MsFlags::MS_NOSUID | MsFlags::MS_NODEV, Some("size=512m")),
    ];

    for (src, target, fstype, flags, data) in mounts {
        ensure_dir(target);
        // Never mount over an existing mount: remounting tmpfs on /run would
        // hide the initramfs boot log/splash pidfile across the handoff.
        if is_mounted(target) {
            continue;
        }
        if let Err(err) = mount(Some(*src), *target, Some(*fstype), *flags, *data) {
            log_line(
                &format!("infinity-init: mount {} -> {} skipped/err: {}", src, target, err),
                splash_enabled,
            );
        }
    }
}

fn configure_zram_swap(splash_enabled: bool) {
    if let Ok(swaps) = fs::read_to_string("/proc/swaps") {
        if swaps.contains("/dev/zram0") {
            return;
        }
    }

    if !Path::new("/sys/block/zram0").exists() {
        let mut loaded = false;
        for modprobe_bin in &["/sbin/modprobe", "/usr/sbin/modprobe", "/usr/bin/modprobe"] {
            if Path::new(modprobe_bin).exists() {
                if let Ok(status) = Command::new(modprobe_bin).arg("zram").status() {
                    if status.success() {
                        loaded = true;
                        break;
                    }
                }
            }
        }
        if !loaded {
            log_line("infinity-init: failed to modprobe zram", splash_enabled);
        }

        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            if Path::new("/sys/block/zram0").exists() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }

        if !Path::new("/sys/block/zram0").exists() {
            if Path::new("/sys/class/zram-control/hot_add").exists() {
                let _ = fs::read_to_string("/sys/class/zram-control/hot_add")
                    .map(|_| ())
                    .or_else(|_| fs::write("/sys/class/zram-control/hot_add", ""));
                let start = Instant::now();
                while start.elapsed() < Duration::from_secs(2) {
                    if Path::new("/sys/block/zram0").exists() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(50));
                }
            }
        }

        if !Path::new("/sys/block/zram0").exists() {
            log_line("infinity-init: zram0 device did not appear after modprobe/hot_add; swap disabled", splash_enabled);
            return;
        }
    }

    if !Path::new("/dev/zram0").exists() {
        if let Ok(dev_str) = fs::read_to_string("/sys/block/zram0/dev") {
            if let Some((major, minor)) = parse_major_minor(&dev_str) {
                let dev = makedev(major, minor);
                if let Err(e) = mknod("/dev/zram0", SFlag::S_IFBLK, Mode::from_bits_truncate(0o600), dev) { log_line(&format!("infinity-init: failed to mknod /dev/zram0: {}", e), splash_enabled); }
            }
        }
    }

    let disksize_str = fs::read_to_string("/sys/block/zram0/disksize").unwrap_or_default();
    let disksize_set = disksize_str.trim() != "0" && !disksize_str.trim().is_empty();

    if !disksize_set {
        if let Ok(algo) = fs::read_to_string("/sys/block/zram0/comp_algorithm") {
            if has_lz4_token(&algo) {
                let _ = fs::write("/sys/block/zram0/comp_algorithm", "lz4");
            }
        }
        let size = calculate_zram_size(parse_mem_total(&fs::read_to_string("/proc/meminfo").unwrap_or_default()));
        if let Err(e) = fs::write("/sys/block/zram0/disksize", format!("{}\n", size)) {
            log_line(&format!("infinity-init: failed to set zram0 disksize: {}", e), splash_enabled);
            return;
        }
    }

    let bin_dir = if Path::new("/usr/sbin/mkswap").exists() {
        "/usr/sbin"
    } else if Path::new("/sbin/mkswap").exists() {
        "/sbin"
    } else {
        log_line("infinity-init: mkswap not found for zram0", splash_enabled);
        return;
    };

    let mkswap_path = format!("{}/mkswap", bin_dir);
    let swapon_path = format!("{}/swapon", bin_dir);

    let mkswap_res = Command::new(&mkswap_path).arg("/dev/zram0").status();
    match mkswap_res {
        Ok(status) if status.success() => {
            let swapon_res = Command::new(&swapon_path).args(&["-p", "100", "/dev/zram0"]).status();
            match swapon_res {
                Ok(s) if s.success() => {
                    log_line("infinity-init: zram0 swap configured and activated successfully", splash_enabled);
                }
                Ok(s) => {
                    log_line(&format!("infinity-init: swapon /dev/zram0 failed with status {}", s), splash_enabled);
                }
                Err(e) => {
                    log_line(&format!("infinity-init: failed to execute swapon: {}", e), splash_enabled);
                }
            }
        }
        Ok(s) => {
            log_line(&format!("infinity-init: mkswap /dev/zram0 failed with status {}", s), splash_enabled);
        }
        Err(e) => {
            log_line(&format!("infinity-init: failed to execute mkswap: {}", e), splash_enabled);
        }
    }
}

fn parse_mem_total(meminfo: &str) -> u64 {
    for line in meminfo.lines() {
        if line.starts_with("MemTotal:") {
            if let Some(kb) = line.split_whitespace().nth(1).and_then(|s| s.parse::<u64>().ok()) {
                return kb * 1024;
            }
        }
    }
    512 * 1024 * 1024
}

fn calculate_zram_size(mem_total: u64) -> u64 {
    (mem_total / 2).min(1536 * 1024 * 1024)
}

fn has_lz4_token(content: &str) -> bool {
    content.split_whitespace().any(|t| t == "lz4" || t == "[lz4]")
}

fn parse_major_minor(dev_str: &str) -> Option<(u64, u64)> {
    let parts: Vec<&str> = dev_str.trim().split(':').collect();
    if parts.len() == 2 {
        if let (Ok(maj), Ok(min)) = (parts[0].parse::<u64>(), parts[1].parse::<u64>()) {
            return Some((maj, min));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_calculate_zram_size() {
        assert_eq!(calculate_zram_size(1024 * 1024 * 1024), 512 * 1024 * 1024);
        assert_eq!(calculate_zram_size(8 * 1024 * 1024 * 1024), 1536 * 1024 * 1024);
    }

    #[test]
    fn test_has_lz4_token() {
        assert!(has_lz4_token("lzo [lz4] zstd"));
        assert!(has_lz4_token("lzo lz4 zstd"));
        assert!(!has_lz4_token("lzo [zstd]"));
    }

    #[test]
    fn test_parse_major_minor() {
        assert_eq!(parse_major_minor("254:0\n"), Some((254, 0)));
        assert_eq!(parse_major_minor("invalid"), None);
    }
}

fn spawn_service(bin: &str, args: &[&str], splash_enabled: bool) -> Option<Child> {
    if !Path::new(bin).exists() {
        log_line(&format!("infinity-init: binary not found: {}", bin), splash_enabled);
        return None;
    }
    let mut cmd = Command::new(bin);
    cmd.args(args);
    if splash_enabled && bin.contains("udev-rs") {
        if let Ok(log_file) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("/run/infinity-boot.log")
        {
            if let Ok(err_file) = log_file.try_clone() {
                cmd.stdout(log_file);
                cmd.stderr(err_file);
            }
        }
    }
    match cmd.spawn() {
        Ok(child) => Some(child),
        Err(err) => {
            log_line(
                &format!("infinity-init: failed to spawn {}: {}", bin, err),
                splash_enabled,
            );
            None
        }
    }
}

fn reap_zombies(session_pid: Option<u32>) -> bool {
    let mut session_reaped = false;
    loop {
        match waitpid(Pid::from_raw(-1), Some(WaitPidFlag::WNOHANG)) {
            Ok(nix::sys::wait::WaitStatus::StillAlive) | Err(_) => break,
            Ok(status) => {
                let pid = status.pid().map(|p| p.as_raw() as u32);
                if let Some(sp) = session_pid {
                    if pid == Some(sp) {
                        session_reaped = true;
                    }
                }
                continue;
            }
        }
    }
    session_reaped
}

fn main() {
    let t0 = Instant::now();
    // /proc may not be mounted yet on some handoffs; mount it first so the
    // splash cmdline check below can read /proc/cmdline.
    ensure_dir("/proc");
    let _ = mount(
        Some("proc"),
        "/proc",
        Some("proc"),
        MsFlags::MS_NOSUID | MsFlags::MS_NODEV | MsFlags::MS_NOEXEC,
        None::<&str>,
    );
    let splash_enabled = is_splash_enabled();

    mount_pseudo_filesystems(splash_enabled);
    log_line(
        "infinity-init 1.0.0-beta: starting x86_64 live environment",
        splash_enabled,
    );
    configure_zram_swap(splash_enabled);

    // Coldplug driver probe (modprobe by modalias for every PCI/USB/I2C/ACPI
    // device) runs in the background, in parallel inside udev-rs. The session
    // and udevd load the devices they need (DRM, input, Wi-Fi), so the desktop
    // does not wait for the full probe.
    // Launch the desktop session FIRST so its splash starts animating
    // before udev-rs coldplug prints anything.
    let mut session_child = spawn_service("/usr/bin/infinity-session", &[], splash_enabled);
    let mut session_start = Instant::now();
    let mut session_delay = Duration::from_secs(2);
    let mut session_fails = 0u32;

    let _coldplug = spawn_service("/sbin/udev-rs", &["--coldplug"], splash_enabled);

    // Start hotplug monitor in background
    let _hotplug = spawn_service("/sbin/udev-rs", &["--daemon"], splash_enabled);

    log_line(
        &format!(
            "infinity-init: userspace ready in {} ms",
            t0.elapsed().as_millis()
        ),
        splash_enabled,
    );

    // PID 1 session supervision + zombie-reaping loop: a dead session is
    // restarted (backoff 2..60s) so a crash recovers to the login/desktop
    // instead of a black screen; 5 quick exits stop the loop (console).
    loop {
        let session_pid = session_child.as_ref().map(|c| c.id());
        let reaped = reap_zombies(session_pid);
        let mut exited = false;
        if let Some(child) = session_child.as_mut() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    log_line(&format!("infinity-init: infinity-session exited ({})", status), splash_enabled);
                    exited = true;
                }
                Ok(None) => { exited = reaped; }
                Err(_) => { exited = true; }
            }
        }
        if exited {
            if session_start.elapsed().as_secs() >= 60 {
                session_fails = 0;
                session_delay = Duration::from_secs(2);
            } else {
                session_fails += 1;
            }
            if session_fails >= 5 {
                log_line("infinity-init: infinity-session exited quickly 5 times; not restarting (console shell stays)", splash_enabled);
                session_child = None;
            } else {
                log_line(&format!("infinity-init: restarting infinity-session in {:?} (quick exits {})", session_delay, session_fails), splash_enabled);
                thread::sleep(session_delay);
                session_delay = std::cmp::min(session_delay * 2, Duration::from_secs(60));
                session_child = spawn_service("/usr/bin/infinity-session", &[], splash_enabled);
                session_start = Instant::now();
            }
        }
        thread::sleep(Duration::from_millis(250));
    }
}
