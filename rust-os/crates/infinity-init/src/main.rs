// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Infinity OS Contributors
use nix::mount::{mount, MsFlags};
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
    let mounts: &[(&str, &str, &str, MsFlags)] = &[
        ("proc", "/proc", "proc", MsFlags::MS_NOSUID | MsFlags::MS_NODEV | MsFlags::MS_NOEXEC),
        ("sysfs", "/sys", "sysfs", MsFlags::MS_NOSUID | MsFlags::MS_NODEV | MsFlags::MS_NOEXEC),
        ("devtmpfs", "/dev", "devtmpfs", MsFlags::MS_NOSUID),
        ("devpts", "/dev/pts", "devpts", MsFlags::MS_NOSUID | MsFlags::MS_NOEXEC),
        ("tmpfs", "/dev/shm", "tmpfs", MsFlags::MS_NOSUID | MsFlags::MS_NODEV),
        ("tmpfs", "/run", "tmpfs", MsFlags::MS_NOSUID | MsFlags::MS_NODEV),
        ("tmpfs", "/tmp", "tmpfs", MsFlags::MS_NOSUID | MsFlags::MS_NODEV),
    ];

    for (src, target, fstype, flags) in mounts {
        ensure_dir(target);
        // Never mount over an existing mount: remounting tmpfs on /run would
        // hide the initramfs boot log/splash pidfile across the handoff.
        if is_mounted(target) {
            continue;
        }
        if let Err(err) = mount(Some(*src), *target, Some(*fstype), *flags, None::<&str>) {
            log_line(
                &format!("infinity-init: mount {} -> {} skipped/err: {}", src, target, err),
                splash_enabled,
            );
        }
    }
}

fn configure_zram_overlay() {
    // Configure 1.8 GB LZ4 compressed RAM block for live USB copy-on-write storage
    let _ = fs::write("/sys/block/zram0/comp_algorithm", "lz4\n");
    let _ = fs::write("/sys/block/zram0/disksize", "1932735283\n");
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

fn reap_zombies() {
    loop {
        match waitpid(Pid::from_raw(-1), Some(WaitPidFlag::WNOHANG)) {
            Ok(nix::sys::wait::WaitStatus::StillAlive) | Err(_) => break,
            Ok(_) => continue,
        }
    }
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
    configure_zram_overlay();

    // Coldplug driver probe (modprobe by modalias for every PCI/USB/I2C/ACPI
    // device) runs in the background, in parallel inside udev-rs. The session
    // and udevd load the devices they need (DRM, input, Wi-Fi), so the desktop
    // does not wait for the full probe.
    // Launch the desktop session FIRST so its splash starts animating
    // before udev-rs coldplug prints anything.
    let _compositor = spawn_service("/usr/bin/infinity-session", &[], splash_enabled);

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

    // PID 1 zombie-reaping loop
    loop {
        reap_zombies();
        thread::sleep(Duration::from_millis(250));
    }
}
