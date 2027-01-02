// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Infinity OS Contributors
//! Shared app list, launchers and small drawing helpers for the Infinity
//! desktop background (`infinity-desktop`) and the taskbar/panel windows
//! (`infinity-panel`).
#![allow(float_literal_f32_fallback)]

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use eframe::egui::{
    self, Align2, Color32, FontId, Painter, Pos2, Rect, Rounding, Stroke, TextureHandle, Ui, Vec2,
};

use crate::icons::IconKind;
use crate::system;
use crate::theme;
use crate::windows::WindowInfo;

/// Height of the taskbar strip in pixels. The labwc rc.xml reserves this strip
/// with `<margin bottom="..."/>`, and the taskbar window is pinned there.
pub const TASKBAR_H: f32 = 56.0;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum AppId {
    ThisPc,
    Files,
    Notepad,
    Terminal,
    Brave,
    Network,
    Monitor,
    Software,
    Settings,
    Installer,
    Screenshot,
    Trash,
}

pub struct AppEntry {
    pub id: AppId,
    pub name: &'static str,
    pub subtitle: &'static str,
    pub icon: IconKind,
}

pub const APPS: &[AppEntry] = &[
    AppEntry {
        id: AppId::ThisPc,
        name: "This PC",
        subtitle: "Disks, partitions and home folder",
        icon: IconKind::ThisPc,
    },
    AppEntry {
        id: AppId::Files,
        name: "Infinity Files",
        subtitle: "File manager",
        icon: IconKind::Files,
    },
    AppEntry {
        id: AppId::Notepad,
        name: "Infinity Notepad",
        subtitle: "Fast text editor for notes and code",
        icon: IconKind::Notepad,
    },
    AppEntry {
        id: AppId::Terminal,
        name: "Infinity Terminal",
        subtitle: "Integrated Rust terminal",
        icon: IconKind::Terminal,
    },
    AppEntry {
        id: AppId::Brave,
        name: "Brave Browser",
        subtitle: "Default web browser",
        icon: IconKind::Brave,
    },
    AppEntry {
        id: AppId::Network,
        name: "Network & Wi-Fi",
        subtitle: "Connect to wireless networks",
        icon: IconKind::Network,
    },
    AppEntry {
        id: AppId::Monitor,
        name: "Infinity Task Manager",
        subtitle: "Task manager and performance",
        icon: IconKind::Monitor,
    },
    AppEntry {
        id: AppId::Software,
        name: "Software",
        subtitle: "Install apps and updates: Ubuntu APT and Flatpak",
        icon: IconKind::Software,
    },
    AppEntry {
        id: AppId::Settings,
        name: "Settings",
        subtitle: "System, display, network, privacy",
        icon: IconKind::Settings,
    },
    AppEntry {
        id: AppId::Installer,
        name: "Install Infinity Linux",
        subtitle: "Install to a disk: partitions, user, password, sudo",
        icon: IconKind::Installer,
    },
    AppEntry {
        id: AppId::Screenshot,
        name: "Screenshot",
        subtitle: "Capture the screen to Pictures",
        icon: IconKind::Screenshot,
    },
    AppEntry {
        id: AppId::Trash,
        name: "Recycle Bin",
        subtitle: "Deleted files",
        icon: IconKind::Trash,
    },
];

pub const DESKTOP_APPS: &[AppId] = &[
    AppId::ThisPc,
    AppId::Files,
    AppId::Notepad,
    AppId::Terminal,
    AppId::Brave,
    AppId::Software,
    AppId::Settings,
    AppId::Installer,
    AppId::Trash,
];

pub const TASKBAR_APPS: &[AppId] = &[
    AppId::Files,
    AppId::Notepad,
    AppId::Brave,
    AppId::Terminal,
    AppId::Software,
    AppId::Settings,
    AppId::Monitor,
    AppId::Network,
];

pub fn app_slug(id: AppId) -> &'static str {
    match id {
        AppId::ThisPc => "thispc",
        AppId::Files => "files",
        AppId::Notepad => "notepad",
        AppId::Terminal => "terminal",
        AppId::Brave => "brave",
        AppId::Network => "network",
        AppId::Monitor => "monitor",
        AppId::Software => "software",
        AppId::Settings => "settings",
        AppId::Installer => "installer",
        AppId::Screenshot => "screenshot",
        AppId::Trash => "trash",
    }
}

pub fn app_from_slug(slug: &str) -> Option<AppId> {
    DESKTOP_APPS.iter().copied().find(|id| app_slug(*id) == slug)
}

/// Like `app_from_slug`, but also finds apps that are not desktop shortcuts
/// (Network & Wi-Fi). Taskbar pins use this lookup.
pub fn app_from_slug_any(slug: &str) -> Option<AppId> {
    APPS.iter().map(|a| a.id).find(|id| app_slug(*id) == slug)
}

pub fn app_entry(id: AppId) -> &'static AppEntry {
    APPS.iter().find(|app| app.id == id).unwrap_or(&APPS[0])
}

fn apply_launch_env(cmd: &mut Command) {
    let home = system::home_dir();
    let runtime = runtime_dir();
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        if let Ok(rd) = fs::read_dir(&runtime) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.starts_with("wayland-") && !n.ends_with(".lock") {
                    cmd.env("WAYLAND_DISPLAY", n);
                    break;
                }
            }
        }
    }
    if std::env::var_os("DISPLAY").is_none() && Path::new("/tmp/.X11-unix/X0").exists() {
        cmd.env("DISPLAY", ":0");
    }
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        cmd.env(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={runtime}/bus"),
        );
    }
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into());
    cmd.env(
        "PATH",
        format!(
            "{home}/.local/bin:/var/lib/flatpak/exports/bin:{home}/.local/share/flatpak/exports/bin:{path}"
        ),
    );
    let data = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    cmd.env(
        "XDG_DATA_DIRS",
        format!("{data}:/var/lib/flatpak/exports/share:{home}/.local/share/flatpak/exports/share"),
    );
    cmd.env("GDK_BACKEND", "wayland,x11");
    cmd.env("QT_QPA_PLATFORM", "wayland;xcb");
    cmd.env("XDG_CURRENT_DESKTOP", "Infinity:labwc");
    cmd.env("ELECTRON_OZONE_PLATFORM_HINT", "auto");
    cmd.env("SDL_VIDEODRIVER", "wayland,x11");
    cmd.env("CLUTTER_BACKEND", "wayland,x11");
}

fn spawn_detached(cmd: &mut Command, label: &str) -> bool {
    spawn_detached_in(cmd, label, None)
}

fn spawn_detached_in(cmd: &mut Command, label: &str, workdir: Option<&str>) -> bool {
    apply_launch_env(cmd);
    let home = system::home_dir();
    let cwd = workdir.filter(|d| Path::new(d).is_dir()).unwrap_or(&home);
    let log_dir = format!("{home}/.cache/infinity");
    let _ = fs::create_dir_all(&log_dir);
    let log_path = format!("{log_dir}/launch.log");
    let stderr = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map(Stdio::from)
        .unwrap_or_else(|_| Stdio::null());
    match cmd
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .spawn()
    {
        Ok(mut child) => {
            crate::log(&format!("launched {label}"));
            let label = label.to_string();
            std::thread::spawn(move || {
                for _ in 0..16 {
                    // ~800 ms early-exit watch: an app that dies instantly
                    // must not look like a successful launch.
                    match child.try_wait() {
                        Ok(Some(status)) if !status.success() => {
                            crate::log(&format!("launch failed for {label}: exited {status}"));
                            let _ = Command::new("infinity-panel")
                                .args([
                                    "--toast",
                                    &format!(
                                        "Could not open {label} — see ~/.cache/infinity/launch.log"
                                    ),
                                ])
                                .stdin(Stdio::null())
                                .stdout(Stdio::null())
                                .stderr(Stdio::null())
                                .spawn();
                            return;
                        }
                        Ok(Some(_)) => return, // clean quick exit (single-instance handoff)
                        Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
                        Err(_) => return,
                    }
                }
            });
            true
        }
        Err(err) => {
            crate::log(&format!("launch failed for {label}: {err}"));
            false
        }
    }
}

/// Open the Infinity File Manager in a folder.
pub fn launch_files(path: &str) -> bool {
    let mut c = Command::new("infinity-file-manager");
    c.arg(path);
    spawn_detached(&mut c, "Infinity File Manager")
}

/// Open the Infinity Terminal in a given folder.
pub fn launch_terminal_in(dir: &str) -> bool {
    let target: String = if std::path::Path::new(dir).is_dir() {
        dir.to_string()
    } else {
        crate::system::home_dir()
    };
    let mut c = Command::new("infinity-terminal");
    c.env("INFINITY_TERMINAL_CWD", &target);
    spawn_detached_in(&mut c, "Infinity Terminal", Some(&target))
}

/// Open a path with the appropriate application (file manager, desktop file, or xdg-open).
pub fn launch_path(path: &str) -> bool {
    if std::path::Path::new(path).is_dir() {
        return launch_files(path);
    }
    let mut c = if path.ends_with(".desktop") {
        let mut cmd = Command::new("gio");
        cmd.args(["launch", path]);
        cmd
    } else {
        let mut cmd = Command::new("xdg-open");
        cmd.arg(path);
        cmd
    };
    spawn_detached(&mut c, path)
}

/// Open Infinity Settings on a given page (for example "--personalization").
pub fn launch_settings_page(page: &str) -> bool {
    let mut c = Command::new("infinity-settings");
    c.arg(page);
    spawn_detached(&mut c, &format!("Settings ({page})"))
}

/// Directory used for popup pid files.
pub fn runtime_dir() -> String {
    std::env::var("XDG_RUNTIME_DIR")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/tmp".to_string())
}

/// Pid file of a panel popup window ("start", "quick", "network", ...).
pub fn popup_pid_file(mode: &str) -> String {
    format!("{}/infinity-panel-{mode}.pid", runtime_dir())
}

fn pid_alive(pid: i32) -> bool {
    pid > 0 && unsafe { libc::kill(pid, 0) } == 0
}

pub fn popup_pid(mode: &str) -> Option<i32> {
    let text = fs::read_to_string(popup_pid_file(mode)).ok()?;
    let pid = text.trim().parse::<i32>().ok()?;
    if !pid_alive(pid) {
        return None;
    }
    // A stale pid file must never make us signal an unrelated process that
    // recycled the PID after a panel crash: verify the process really is
    // this popup before reporting (or closing) it.
    let cmdline = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let argv: Vec<String> = cmdline
        .split(|b| *b == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect();
    let is_panel = argv
        .first()
        .map(|exe| exe.rsplit('/').next() == Some("infinity-panel"))
        .unwrap_or(false);
    let want = format!("--{mode}");
    // The taskbar options menu shares the windowmenu window rule/pid file.
    let alias = mode == "windowmenu" && argv.iter().any(|arg| arg == "--taskbarmenu");
    if is_panel && (alias || argv.iter().any(|arg| arg == &want)) {
        Some(pid)
    } else {
        None
    }
}

/// Close a popup window if it is open.
pub fn close_popup(mode: &str) {
    if let Some(pid) = popup_pid(mode) {
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
    }
    let _ = fs::remove_file(popup_pid_file(mode));
}

/// Open a popup window (replacing any old one with the same mode).
pub fn open_popup(mode: &str, args: &[&str]) -> bool {
    close_popup(mode);
    let mut c = Command::new("infinity-panel");
    c.args(args);
    if spawn_detached(&mut c, &format!("panel --{mode}")) {
        true
    } else {
        false
    }
}

/// Toggle a popup window from the taskbar.
pub fn toggle_popup(mode: &str, args: &[&str]) -> bool {
    if popup_pid(mode).is_some() {
        close_popup(mode);
        true
    } else {
        open_popup(mode, args)
    }
}

/// Launch a shell app as its own normal window.
pub fn launch_external(id: AppId) -> bool {
    match id {
        AppId::ThisPc => open_popup(
            "drives",
            &["--drives"],
        ),
        AppId::Files => launch_files(&system::home_dir()),
        AppId::Trash => {
            let trash = format!("{}/.local/share/Trash", system::home_dir());
            if std::path::Path::new(&trash).is_dir() {
                launch_files(&trash)
            } else {
                launch_files(&system::home_dir())
            }
        }
        AppId::Brave => {
            let mut c = Command::new("brave-browser");
            spawn_detached(&mut c, "Brave Browser")
        }
        AppId::Monitor => {
            let mut c = Command::new("infinity-task-manager");
            spawn_detached(&mut c, "Infinity Task Manager")
        }
        AppId::Software => {
            let mut c = Command::new("gnome-software");
            spawn_detached(&mut c, "Software")
        }
        AppId::Notepad => {
            let mut c = Command::new("infinity-notepad");
            spawn_detached(&mut c, "Infinity Notepad")
        }
        AppId::Settings => {
            let mut c = Command::new("infinity-settings");
            spawn_detached(&mut c, "Settings")
        }
        AppId::Installer => {
            let mut c = Command::new("/usr/bin/infinity-install-gui");
            spawn_detached(&mut c, "Install Infinity Linux")
        }
        AppId::Screenshot => {
            let mut c = Command::new("infinity-screenshot");
            spawn_detached(&mut c, "Screenshot")
        }
        AppId::Terminal => {
            let mut c = Command::new("infinity-terminal");
            spawn_detached(&mut c, "Infinity Terminal")
        }
        AppId::Network => false,
    }
}

// ---------------------------------------------------------------------------
// Dynamic application menu: installed `.desktop` entries
// ---------------------------------------------------------------------------

/// One installed application parsed from a `.desktop` file.
#[derive(Clone, Debug)]
pub struct DesktopApp {
    /// Desktop file stem, for example `org.gnome.Calculator`.
    pub id: String,
    pub name: String,
    pub comment: String,
    pub icon: String,
    /// Parsed argv with desktop field codes (`%u`, `%U`, `%f`, ...) removed.
    pub exec: Vec<String>,
    pub terminal: bool,
    pub startup_wm_class: String,
    /// Full path of the `.desktop` file (for `gio launch` / `%k`).
    pub source_path: String,
    /// `Path=` working directory, or empty.
    pub workdir: String,
    pub dbus_activatable: bool,
}

/// Application directories scanned for `.desktop` files, highest priority
/// first; the scan inserts the first-seen id only (user override wins, and a
/// user NoDisplay/Hidden entry still hides the system entry).
fn desktop_dirs() -> Vec<String> {
    let home = system::home_dir();
    let data_home = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|d| d.starts_with('/'))
        .unwrap_or_else(|| format!("{home}/.local/share"));
    let mut dirs = vec![
        format!("{data_home}/applications"),
        format!("{home}/.local/share/flatpak/exports/share/applications"),
    ];
    let data_dirs = std::env::var("XDG_DATA_DIRS")
        .unwrap_or_else(|_| "/usr/local/share:/usr/share".to_string());
    for base in data_dirs.split(':').filter(|d| d.starts_with('/')) {
        dirs.push(format!("{base}/applications"));
    }
    for d in [
        "/usr/local/share/applications",
        "/usr/share/applications",
        "/var/lib/flatpak/exports/share/applications",
    ] {
        if !dirs.iter().any(|x| x == d) {
            dirs.push(d.to_string());
        }
    }
    dirs
}

fn collect_desktop_files(dir: &std::path::Path, depth: usize, out: &mut Vec<std::path::PathBuf>) {
    if depth > 3 { return; }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_desktop_files(&path, depth + 1, out);
        } else if path.extension().map(|e| e == "desktop").unwrap_or(false) {
            out.push(path);
        }
    }
}

/// Split an `Exec=` line into argv the way the desktop entry spec does:
/// only double quotes group words (`'` is literal, so `sh -c '...'` works);
/// backslash escapes `"`, `` ` ``, `$`, `\` inside quotes and reserved
/// characters outside them.
fn split_exec(exec: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut in_dq = false;
    let mut it = exec.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' => {
                in_dq = !in_dq;
                started = true;
            }
            '\\' if in_dq => match it.peek().copied() {
                Some('"') | Some('`') | Some('$') | Some('\\') => cur.push(it.next().unwrap()),
                _ => cur.push('\\'),
            },
            '\\' => match it.peek().copied() {
                Some(n) if n.is_whitespace() || "\"'\\><~|&;$*?#()".contains(n) => {
                    cur.push(it.next().unwrap())
                }
                _ => cur.push('\\'),
            },
            c if c.is_whitespace() && !in_dq => {
                if started {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            _ => {
                cur.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(cur);
    }
    out
}

/// Expand desktop field codes in one argv token: `%i`/`%c`/`%k` expand,
/// file/url codes are dropped (no file is being opened), `%%` is literal.
fn expand_field_code(tok: String, name: &str, icon: &str, source: &str) -> Vec<String> {
    match tok.as_str() {
        "%i" => {
            if icon.is_empty() {
                vec![]
            } else {
                vec!["--icon".into(), icon.into()]
            }
        }
        "%c" => vec![name.to_string()],
        "%k" => vec![source.to_string()],
        "%f" | "%F" | "%u" | "%U" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => vec![],
        _ => {
            let mut s = tok
                .replace("%%", "\u{1}")
                .replace("%c", name)
                .replace("%k", source);
            for c in ["%f", "%F", "%u", "%U", "%d", "%D", "%n", "%N", "%v", "%m", "%i"] {
                s = s.replace(c, "");
            }
            let s = s.replace('\u{1}', "%");
            if s.is_empty() {
                vec![]
            } else {
                vec![s]
            }
        }
    }
}

/// Parse a `.desktop` file. Returns None for non-app entries, hidden entries
/// and entries with `NoDisplay=true` or `Hidden=true`.
fn parse_desktop_file(id: &str, source_path: &str, text: &str) -> Option<DesktopApp> {
    let mut in_entry = false;
    let mut name = String::new();
    let mut comment = String::new();
    let mut icon = String::new();
    let mut exec = String::new();
    let mut terminal = false;
    let mut startup_wm_class = String::new();
    let mut type_app = false;
    let mut hidden = false;
    let mut only_show_in: Vec<String> = Vec::new();
    let mut not_show_in: Vec<String> = Vec::new();
    let mut try_exec = String::new();
    let mut workdir = String::new();
    let mut dbus_activatable = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') && line.ends_with(']') {
            if in_entry {
                break;
            }
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if key.contains('[') {
            // Localized values such as Name[de]=... are not used.
            continue;
        }
        match key {
            "Type" => type_app = value == "Application",
            "Name" => name = value.to_string(),
            "Comment" => comment = value.to_string(),
            "Icon" => icon = value.to_string(),
            "Exec" => exec = value.to_string(),
            "Terminal" => terminal = value.eq_ignore_ascii_case("true"),
            "StartupWMClass" => startup_wm_class = value.to_string(),
            "OnlyShowIn" => only_show_in = value.split(';').filter(|s| !s.is_empty()).map(|s| s.to_string()).collect(),
            "NotShowIn" => not_show_in = value.split(';').filter(|s| !s.is_empty()).map(|s| s.to_string()).collect(),
            "TryExec" => try_exec = value.to_string(),
            "Path" => workdir = value.to_string(),
            "DBusActivatable" => dbus_activatable = value.eq_ignore_ascii_case("true"),
            "NoDisplay" | "Hidden" => {
                if value.eq_ignore_ascii_case("true") {
                    hidden = true;
                }
            }
            _ => {}
        }
    }
    if !type_app || hidden || name.is_empty() {
        return None;
    }
    // Respect OnlyShowIn/NotShowIn (case-insensitive; current desktop is
    // Infinity/labwc regardless of env casing). Apps with OnlyShowIn=GNOME;
    // or KDE; stay hidden: they are settings panels for other desktops.
    let current = ["infinity", "labwc"];
    let norm = |v: &Vec<String>| {
        v.iter()
            .map(|s| s.trim().to_lowercase())
            .collect::<Vec<_>>()
    };
    let (only, not) = (norm(&only_show_in), norm(&not_show_in));
    if !only.is_empty() && !only.iter().any(|d| current.contains(&d.as_str())) {
        return None;
    }
    if not.iter().any(|d| current.contains(&d.as_str())) {
        return None;
    }
    if !try_exec.is_empty() && command_in_path(&try_exec).is_none() {
        return None;
    }
    // DBusActivatable with no Exec is valid: argv stays empty and launch
    // activates via `gio launch <source_path>`.
    let argv: Vec<String> = split_exec(&exec)
        .into_iter()
        .flat_map(|t| expand_field_code(t, &name, &icon, source_path))
        .collect();
    if argv.is_empty() && !dbus_activatable {
        return None;
    }
    Some(DesktopApp {
        id: id.to_string(),
        name,
        comment,
        icon,
        exec: argv,
        terminal,
        startup_wm_class,
        source_path: source_path.to_string(),
        workdir,
        dbus_activatable,
    })
}

/// Desktop ids / executable base names / display names that belong to the
/// built-in Infinity OS apps. Scanned entries matching any of these are not
/// listed twice in Start (Install Infinity OS, Screenshot, ...).
const BUILTIN_IDS: &[&str] = &[
    "brave-browser",
    "infinity-file-manager",
    "infinity-notepad",
    "infinity-terminal",
    "infinity-settings",
    "infinity-task-manager",
    "org.gnome.Software",
    "gnome-software",
    "infinity-installer",
    "infinity-screenshot",
    "calamares",
    "calamares-launcher",
    // Clipboard/Passwords stay listed once from Installed (they have glyph
    // icons now); do not add them here unless they become builtin tiles.
];
const BUILTIN_BINARIES: &[&str] = &[
    "brave-browser",
    "brave",
    "infinity-file-manager",
    "infinity-notepad",
    "infinity-terminal",
    "infinity-settings",
    "infinity-task-manager",
    "gnome-software",
    "infinity-install-gui",
    "infinity-install",
    "infinity-screenshot",
    "calamares",
];
const BUILTIN_NAMES: &[&str] = &[
    "install infinity os",
    "install system",
    "install infinity os",
    "install infinity linux",
    "screenshot",
    "settings",
    "brave browser",
    "infinity notepad",
    "infinity terminal",
    "infinity files",
    "infinity file manager",
    "infinity task manager",
    "software",
    "recycle bin",
    "this pc",
];

fn norm_name(n: &str) -> String {
    n.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn exec_basename(app: &DesktopApp) -> String {
    // Unwrap `env VAR=... prog` for dedup purposes.
    let mut prog = String::new();
    for t in &app.exec {
        let base = t.rsplit('/').next().unwrap_or(t);
        if base == "env" {
            continue;
        }
        if prog.is_empty() && t.contains('=') && !t.starts_with('/') {
            continue;
        }
        prog = base.to_string();
        break;
    }
    prog
}

/// Scan the user, system and Flatpak application directories for installed
/// apps. New APT and Flatpak installs show up on the next scan.
pub fn scan_desktop_apps() -> Vec<DesktopApp> {
    use std::collections::HashSet;
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut seen_keys: HashSet<String> = HashSet::new(); // norm-name + exec basename
    let mut apps: Vec<DesktopApp> = Vec::new();
    for dir in desktop_dirs() {
        // Highest priority first.
        let mut files: Vec<std::path::PathBuf> = Vec::new();
        collect_desktop_files(std::path::Path::new(&dir), 0, &mut files);
        files.sort();
        for path in files {
            // Desktop-file id: path relative to the applications dir with
            // '/' replaced by '-' (spec), e.g. kde/org.kde.foo.desktop.
            let rel = path.strip_prefix(&dir).unwrap_or(&path);
            let id = rel.with_extension("").to_string_lossy().replace('/', "-");
            if id.is_empty() || !seen_ids.insert(id.clone()) {
                continue; // first (highest priority) wins; a user
                          // NoDisplay/Hidden entry claims the id here and
                          // thereby hides the system entry.
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
            let text = String::from_utf8_lossy(bytes);
            let Some(app) = parse_desktop_file(&id, &path.to_string_lossy(), &text) else {
                continue;
            };
            let exe = exec_basename(&app);
            if BUILTIN_IDS.contains(&id.as_str())
                || BUILTIN_BINARIES.contains(&exe.as_str())
                || BUILTIN_NAMES.contains(&norm_name(&app.name).as_str())
            {
                continue;
            }
            // Same app via apt + flatpak (same name, same program): keep the
            // higher-priority one. A genuinely separate editor with its own
            // binary stays listed once, which is correct.
            if !seen_keys.insert(format!("{}|{}", norm_name(&app.name), exe)) {
                continue;
            }
            // Hide entries whose program cannot run (stale TryExec-less
            // leftovers); DBusActivatable and env/sh/flatpak wrappers pass
            // via exec_basename unwrapping, absolute Exec paths are checked
            // directly.
            if !app.dbus_activatable
                && !exe.is_empty()
                && command_in_path(&exe).is_none()
                && app
                    .exec
                    .first()
                    .map(|p| command_in_path(p).is_none())
                    .unwrap_or(true)
            {
                continue;
            }
            apps.push(app);
        }
    }
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    apps
}

fn command_in_path(name: &str) -> Option<String> {
    use std::os::unix::fs::PermissionsExt;
    let is_exec = |p: &Path| {
        fs::metadata(p)
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    };
    if name.contains('/') {
        return is_exec(Path::new(name)).then(|| name.to_string());
    }
    // Search launch-env dirs, not just the panel process PATH: user and
    // Flatpak bins plus paths.txt entries (Settings > PATH).
    let home = system::home_dir();
    let mut dirs: Vec<String> = vec![
        format!("{home}/.local/bin"),
        "/var/lib/flatpak/exports/bin".into(),
        format!("{home}/.local/share/flatpak/exports/bin"),
    ];
    if let Ok(text) =
        fs::read_to_string(format!("{home}/.config/infinity-desktop/paths.txt"))
    {
        for line in text.lines().take(32) {
            let l = line.trim();
            if l.starts_with('/')
                && !l.contains(':')
                && !l.split('/').any(|c| c == "..")
                && !l.chars().any(|c| c.is_whitespace())
            {
                dirs.push(l.to_string());
            }
        }
    }
    let path = std::env::var("PATH").unwrap_or_default();
    dirs.extend(path.split(':').filter(|d| !d.is_empty()).map(str::to_string));
    for dir in &dirs {
        let full = format!("{dir}/{name}");
        if is_exec(Path::new(&full)) {
            return Some(full);
        }
    }
    None
}

/// Launch an installed application from its parsed `Exec=` argv. Never uses a
/// shell: the argv array is passed straight to the process.
pub fn launch_desktop_app(app: &DesktopApp) -> bool {
    let workdir = if app.workdir.is_empty() {
        None
    } else {
        Some(app.workdir.as_str())
    };
    if app.dbus_activatable {
        // Spec: D-Bus activation; Exec is only a fallback for launchers
        // without D-Bus. `gio launch` needs the file path, not the id.
        let mut c = Command::new("gio");
        c.args(["launch", &app.source_path]);
        if spawn_detached_in(&mut c, &app.name, workdir) {
            return true;
        }
        if app.exec.is_empty() {
            return false; // fall through to Exec on gio failure
        }
    }
    let Some(program) = app.exec.first() else {
        return false;
    };
    if app.terminal {
        // Infinity Terminal runs the argv as its first tab; foot/xterm are
        // fallbacks. Never run bare without a tty (instant silent exit).
        if command_in_path("infinity-terminal").is_some() {
            let mut c = Command::new("infinity-terminal");
            c.env("INFINITY_TERMINAL_ARGV", app.exec.join("\u{1f}"));
            return spawn_detached_in(&mut c, &app.name, workdir);
        }
        for term in ["foot", "xterm", "kgx", "gnome-terminal"] {
            if let Some(path) = command_in_path(term) {
                let mut c = Command::new(path);
                c.arg(if term == "xterm" { "-e" } else { "--" });
                c.args(&app.exec);
                return spawn_detached_in(&mut c, &app.name, workdir);
            }
        }
        crate::log(&format!(
            "launch failed for {}: Terminal=true but no terminal emulator",
            app.name
        ));
        return false; // caller toasts
    }
    let mut c = Command::new(program);
    c.args(&app.exec[1..]);
    spawn_detached_in(&mut c, &app.name, workdir)
}

// ---------------------------------------------------------------------------
// Taskbar pins: `~/.config/infinity-desktop/pinned.conf`
// ---------------------------------------------------------------------------

/// One line per taskbar icon: a built-in slug (`files`, `brave`, ...) or
/// `desktop:<desktop-id>` for an installed application.
pub fn pinned_file() -> String {
    format!("{}/.config/infinity-desktop/pinned.conf", system::home_dir())
}

fn default_pin_keys() -> Vec<String> {
    TASKBAR_APPS.iter().map(|id| app_slug(*id).to_string()).collect()
}

fn valid_pin_key(key: &str) -> bool {
    app_from_slug_any(key).is_some()
        || key
            .strip_prefix("desktop:")
            .map(|id| !id.is_empty())
            .unwrap_or(false)
}

/// Pinned taskbar keys. A missing file gives the default pins; an existing
/// file (even an empty one) is used as is, so the user can unpin everything.
pub fn load_pin_keys() -> Vec<String> {
    let Ok(text) = fs::read_to_string(pinned_file()) else {
        return default_pin_keys();
    };
    let mut keys: Vec<String> = Vec::new();
    for line in text.lines() {
        let key = line.trim();
        if key.is_empty() || key.starts_with('#') || !valid_pin_key(key) {
            continue;
        }
        if !keys.iter().any(|k| k == key) {
            keys.push(key.to_string());
        }
    }
    keys
}

pub fn save_pin_keys(keys: &[String]) {
    let file = pinned_file();
    if let Some(parent) = Path::new(&file).parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut text = String::new();
    for key in keys {
        text.push_str(key);
        text.push('\n');
    }
    let _ = fs::write(file, text);
}

/// Pin or unpin a taskbar key and save. Returns true when it is now pinned.
pub fn toggle_pin_key(key: &str) -> bool {
    if !valid_pin_key(key) {
        return false;
    }
    let mut keys = load_pin_keys();
    if let Some(pos) = keys.iter().position(|k| k == key) {
        keys.remove(pos);
        save_pin_keys(&keys);
        false
    } else {
        keys.push(key.to_string());
        save_pin_keys(&keys);
        true
    }
}

fn norm_app_id(app_id: &str) -> String {
    let id = app_id.trim().to_lowercase();
    id.strip_suffix(".desktop").unwrap_or(&id).to_string()
}

/// Does an open window belong to this installed application?
pub fn desktop_app_matches(app: &DesktopApp, w: &WindowInfo) -> bool {
    let app_id = norm_app_id(&w.app_id);
    if app_id.is_empty() {
        return false;
    }
    if app_id == norm_app_id(&app.id) {
        return true;
    }
    let wm = norm_app_id(&app.startup_wm_class);
    if !wm.is_empty() && app_id == wm {
        return true;
    }
    if let Some(exe) = app.exec.first() {
        let exe = exe.rsplit('/').next().unwrap_or(exe).to_lowercase();
        if !exe.is_empty() && app_id == exe {
            return true;
        }
    }
    false
}

/// Taskbar key of an open window: a built-in slug, `desktop:<id>` for an
/// installed application, or `win:<app_id>` for anything else.
pub fn window_pin_key(w: &WindowInfo, desktops: &[DesktopApp]) -> String {
    if let Some(id) = app_id_for_window(w) {
        return app_slug(id).to_string();
    }
    if let Some(app) = desktops.iter().find(|d| desktop_app_matches(d, w)) {
        return format!("desktop:{}", app.id);
    }
    let id = norm_app_id(&w.app_id);
    if id.is_empty() {
        format!("win:title:{}", w.title.to_lowercase())
    } else {
        format!("win:{id}")
    }
}

/// Does an open window belong to this taskbar key?
pub fn key_matches_window(key: &str, w: &WindowInfo, desktops: &[DesktopApp]) -> bool {
    if let Some(id) = key.strip_prefix("desktop:") {
        return desktops
            .iter()
            .find(|d| d.id == id)
            .map(|d| desktop_app_matches(d, w))
            .unwrap_or(false);
    }
    if let Some(rest) = key.strip_prefix("win:") {
        if let Some(title) = rest.strip_prefix("title:") {
            return norm_app_id(&w.app_id).is_empty() && w.title.to_lowercase() == title;
        }
        return norm_app_id(&w.app_id) == rest;
    }
    match app_from_slug_any(key) {
        Some(id) => app_window_matches(id, w),
        None => false,
    }
}

/// Power off / restart through the setuid helper (root or passwordless sudo).
pub fn power_off() {
    crate::log("power off requested");
    run_power("poweroff");
}

pub fn restart() {
    crate::log("restart requested");
    run_power("reboot");
}

/// Lock the session with the Wayland lock screen (`infinity-lock`).
pub fn lock_screen() -> bool {
    let mut c = Command::new("infinity-lock");
    spawn_detached(&mut c, "Lock screen")
}

fn run_power(mode: &str) {
    let direct = Command::new("/usr/bin/infinity-power")
        .arg(mode)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if direct.map(|s| s.success()).unwrap_or(false) {
        return;
    }
    let sudo = Command::new("/usr/bin/sudo")
        .args(["-n", "/usr/bin/infinity-power", mode])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if sudo.map(|s| s.success()).unwrap_or(false) {
        return;
    }
    crate::log(&format!("power {} failed (direct and sudo -n both failed)", mode));
}

/// Pixel size that gives a sharp texture for a logical icon rectangle.
pub fn icon_px(ctx: &egui::Context, rect: Rect) -> u32 {
    let ppp = ctx.pixels_per_point();
    let px = rect.width().max(rect.height()) * ppp;
    (px.round() as u32).clamp(16, 512)
}

/// Snap a logical rectangle to the physical pixel grid for crisp icon rendering.
pub fn snap_rect_to_pixels(ctx: &egui::Context, rect: Rect) -> Rect {
    let ppp = ctx.pixels_per_point();
    if ppp <= 0.0 {
        return rect;
    }
    Rect::from_min_max(Pos2::new((rect.min.x * ppp).round() / ppp, (rect.min.y * ppp).round() / ppp),
                       Pos2::new((rect.max.x * ppp).round() / ppp, (rect.max.y * ppp).round() / ppp))
}

/// Match an open window (from the Wayland protocol) to a pinned taskbar app.
pub fn app_window_matches(id: AppId, w: &WindowInfo) -> bool {
    let app_id = w.app_id.to_lowercase();
    let title = w.title.to_lowercase();
    match id {
        AppId::Files => {
            app_id.contains("file") || app_id.contains("slint") || title.contains("file manager")
        }
        AppId::Notepad => app_id.contains("notepad") || title.contains("notepad"),
        AppId::Brave => app_id.contains("brave") || app_id.contains("chrom") || title.contains("brave"),
        AppId::Terminal => {
            app_id.contains("terminal") || app_id.contains("foot") || title.contains("terminal")
        }
        AppId::Software => app_id.contains("gnome-software") || title.contains("software"),
        AppId::Settings => app_id.contains("settings") || title == "settings",
        AppId::Monitor => app_id.contains("task-manager") || title.contains("task manager"),
        AppId::ThisPc
        | AppId::Network
        | AppId::Screenshot
        | AppId::Trash
        | AppId::Installer => false,
    }
}

/// Pinned taskbar / shell app that belongs to an open window.
pub fn app_id_for_window(w: &WindowInfo) -> Option<AppId> {
    [
        AppId::Files,
        AppId::Notepad,
        AppId::Brave,
        AppId::Terminal,
        AppId::Software,
        AppId::Settings,
        AppId::Monitor,
    ]
    .into_iter()
    .find(|id| app_window_matches(*id, w))
}

/// Centered label with a soft dark shadow, readable on bright wallpapers.
pub fn paint_label_shadow(p: &Painter, pos: Pos2, text: &str, font: FontId, color: Color32) {
    p.text(
        pos + Vec2::new(0.0, 1.0),
        Align2::CENTER_CENTER,
        text,
        font.clone(),
        Color32::from_black_alpha(190),
    );
    p.text(pos, Align2::CENTER_CENTER, text, font, color);
}

/// Draw an app icon. Uses the pre-sized sharp texture when one exists,
/// otherwise a crisp vector glyph (installer, generic windows).
pub fn paint_icon(ui: &Ui, rect: Rect, tex: Option<&TextureHandle>, kind: IconKind) {
    let rect = snap_rect_to_pixels(ui.ctx(), rect);
    if let Some(tex) = tex {
        ui.painter().image(
            tex.id(),
            rect,
            Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        return;
    }
    let p = ui.painter().clone();
    let radius = rect.width() * 0.22;
    let s = rect.width() / 48.0;
    let c = rect.center();

    match kind {
        IconKind::Screenshot => {
            p.rect_filled(rect, Rounding::same(radius), Color32::from_rgb(0x1F, 0x24, 0x30));
            p.rect_stroke(rect, Rounding::same(radius), Stroke::new(1.2, Color32::from_rgb(0x3E, 0x48, 0x5D)));
            let body = Rect::from_center_size(c, Vec2::new(rect.width() * 0.58, rect.height() * 0.42));
            p.rect_filled(body, Rounding::same(rect.width() * 0.08), Color32::from_rgb(0x3A, 0x44, 0x58));
            p.circle_filled(body.center(), rect.width() * 0.12, Color32::from_rgb(0x15, 0x19, 0x22));
            p.circle_stroke(body.center(), rect.width() * 0.12, Stroke::new(1.5, theme::ACCENT_CYAN));
            let bump = Rect::from_center_size(
                Pos2::new(body.center().x - body.width() * 0.25, body.top()),
                Vec2::new(body.width() * 0.25, rect.height() * 0.08),
            );
            p.rect_filled(bump, Rounding::same(2.0), Color32::from_rgb(0x3A, 0x44, 0x58));
        }
        IconKind::Trash => {
            p.rect_filled(rect, Rounding::same(radius), Color32::from_rgb(0x24, 0x22, 0x2D));
            p.rect_stroke(rect, Rounding::same(radius), Stroke::new(1.2, Color32::from_rgb(0x4A, 0x44, 0x5E)));
            let lid = Rect::from_center_size(
                Pos2::new(c.x, c.y - rect.height() * 0.22),
                Vec2::new(rect.width() * 0.54, rect.height() * 0.07),
            );
            p.rect_filled(lid, Rounding::same(2.0), Color32::from_rgb(0x7A, 0x72, 0x8E));
            let bin = Rect::from_center_size(
                Pos2::new(c.x, c.y + rect.height() * 0.06),
                Vec2::new(rect.width() * 0.46, rect.height() * 0.48),
            );
            p.rect_stroke(bin, Rounding::same(4.0), Stroke::new(2.0, Color32::from_rgb(0x7A, 0x72, 0x8E)));
            for dx in [-0.1, 0.0, 0.1] {
                p.line_segment(
                    [
                        Pos2::new(c.x + dx * rect.width(), bin.top() + 4.0 * s),
                        Pos2::new(c.x + dx * rect.width(), bin.bottom() - 4.0 * s),
                    ],
                    Stroke::new(1.5, Color32::from_rgb(0x7A, 0x72, 0x8E)),
                );
            }
        }
        IconKind::Terminal => {
            p.rect_filled(rect, Rounding::same(radius), Color32::from_rgb(0x12, 0x15, 0x1A));
            p.rect_stroke(rect, Rounding::same(radius), Stroke::new(1.2, Color32::from_rgb(0x33, 0x41, 0x55)));
            let tc = c + Vec2::new(0.0, 2.0 * s);
            let term_green = Color32::from_rgb(0x4D, 0xFF, 0x7C);
            p.line_segment(
                [tc + Vec2::new(-10.0 * s, -6.0 * s), tc + Vec2::new(-4.0 * s, -2.0 * s)],
                Stroke::new(2.5, term_green),
            );
            p.line_segment(
                [tc + Vec2::new(-4.0 * s, -2.0 * s), tc + Vec2::new(-10.0 * s, 2.0 * s)],
                Stroke::new(2.5, term_green),
            );
            p.line_segment(
                [tc + Vec2::new(-2.0 * s, 3.0 * s), tc + Vec2::new(8.0 * s, 3.0 * s)],
                Stroke::new(2.5, term_green),
            );
        }
        IconKind::Network => {
            p.rect_filled(rect, Rounding::same(radius), Color32::from_rgb(0x0C, 0x22, 0x33));
            p.rect_stroke(rect, Rounding::same(radius), Stroke::new(1.2, Color32::from_rgb(0x1D, 0x4E, 0x75)));
            crate::theme::draw_globe(&p, c, rect.width() * 0.24, theme::ACCENT_CYAN);
        }
        IconKind::Settings => {
            p.rect_filled(rect, Rounding::same(radius), Color32::from_rgb(0x25, 0x28, 0x30));
            p.rect_stroke(rect, Rounding::same(radius), Stroke::new(1.2, Color32::from_rgb(0x4A, 0x52, 0x64)));
            p.circle_stroke(c, rect.width() * 0.14, Stroke::new(4.0 * s, Color32::from_rgb(0x94, 0xA3, 0xB8)));
            p.circle_filled(c, rect.width() * 0.05, Color32::from_rgb(0x25, 0x28, 0x30));
            for i in 0..6 {
                let angle = (i as f32 * 60.0).to_radians();
                let p1 = Pos2::new(c.x + rect.width() * 0.16 * angle.cos(), c.y + rect.width() * 0.16 * angle.sin());
                let p2 = Pos2::new(c.x + rect.width() * 0.24 * angle.cos(), c.y + rect.width() * 0.24 * angle.sin());
                p.line_segment([p1, p2], Stroke::new(3.0 * s, Color32::from_rgb(0x94, 0xA3, 0xB8)));
            }
        }
        IconKind::Monitor => {
            p.rect_filled(rect, Rounding::same(radius), Color32::from_rgb(0x1E, 0x1B, 0x2E));
            p.rect_stroke(rect, Rounding::same(radius), Stroke::new(1.2, Color32::from_rgb(0x44, 0x3C, 0x68)));
            let screen = Rect::from_center_size(
                Pos2::new(c.x, c.y - 2.0 * s),
                Vec2::new(rect.width() * 0.6, rect.height() * 0.42),
            );
            p.rect_filled(screen, Rounding::same(2.0), Color32::from_rgb(0x13, 0x11, 0x1E));
            p.rect_stroke(screen, Rounding::same(2.0), Stroke::new(1.2, Color32::from_rgb(0x8B, 0x5C, 0xF6)));
            let pts = [
                Pos2::new(screen.left() + 4.0 * s, screen.center().y + 4.0 * s),
                Pos2::new(screen.left() + screen.width() * 0.35, screen.center().y - 6.0 * s),
                Pos2::new(screen.left() + screen.width() * 0.65, screen.center().y + 2.0 * s),
                Pos2::new(screen.right() - 4.0 * s, screen.center().y - 8.0 * s),
            ];
            for w_idx in 0..pts.len() - 1 {
                p.line_segment([pts[w_idx], pts[w_idx + 1]], Stroke::new(1.5, Color32::from_rgb(0xF4, 0x72, 0xB6)));
            }
        }
        IconKind::Installer => {
            let green = Color32::from_rgb(0x4D, 0xFF, 0x7C);
            p.rect_filled(
                rect,
                Rounding::same(rect.width() * 0.22),
                Color32::from_rgb(0x08, 0x33, 0x1B),
            );
            p.rect_stroke(
                rect,
                Rounding::same(rect.width() * 0.22),
                Stroke::new(1.5, green),
            );
            p.line_segment(
                [c + Vec2::new(0.0, -15.0 * s), c + Vec2::new(0.0, 4.0 * s)],
                Stroke::new(3.0 * s, green),
            );
            for (x, y) in [(-7.0, -2.0), (7.0, -2.0)] {
                p.line_segment(
                    [c + Vec2::new(x * s, y * s), c + Vec2::new(0.0, 5.0 * s)],
                    Stroke::new(3.0 * s, green),
                );
            }
            for seg in [
                [Vec2::new(-12.0, 10.0), Vec2::new(12.0, 10.0)],
                [Vec2::new(-12.0, 10.0), Vec2::new(-12.0, 14.0)],
                [Vec2::new(12.0, 10.0), Vec2::new(12.0, 14.0)],
                [Vec2::new(-12.0, 14.0), Vec2::new(12.0, 14.0)],
            ] {
                p.line_segment(
                    [
                        c + Vec2::new(seg[0].x * s, seg[0].y * s),
                        c + Vec2::new(seg[1].x * s, seg[1].y * s),
                    ],
                    Stroke::new(3.0 * s, green),
                );
            }
        }
        IconKind::Clipboard => {
            p.rect_filled(rect, Rounding::same(radius), Color32::from_rgb(0x1E, 0x2A, 0x38));
            p.rect_stroke(rect, Rounding::same(radius), Stroke::new(1.2, Color32::from_rgb(0x2E, 0x4A, 0x62)));
            let board = Rect::from_center_size(
                c + Vec2::new(0.0, 2.0 * s),
                Vec2::new(rect.width() * 0.46, rect.height() * 0.58),
            );
            p.rect_filled(board, Rounding::same(3.0), Color32::from_rgb(0xE8, 0xEE, 0xF5));
            let clip = Rect::from_center_size(
                Pos2::new(c.x, board.top()),
                Vec2::new(rect.width() * 0.24, rect.height() * 0.12),
            );
            p.rect_filled(clip, Rounding::same(2.0), theme::ACCENT_CYAN);
            for i in 0..3 {
                let y = board.top() + (10.0 + i as f32 * 6.0) * s;
                p.line_segment(
                    [
                        Pos2::new(board.left() + 4.0 * s, y),
                        Pos2::new(board.right() - 4.0 * s, y),
                    ],
                    Stroke::new(1.6, Color32::from_rgb(0x5A, 0x6B, 0x80)),
                );
            }
        }
        IconKind::Passwords => {
            p.rect_filled(rect, Rounding::same(radius), Color32::from_rgb(0x2A, 0x22, 0x10));
            p.rect_stroke(rect, Rounding::same(radius), Stroke::new(1.2, Color32::from_rgb(0x5C, 0x4A, 0x1E)));
            let key_c = c + Vec2::new(-7.0 * s, -4.0 * s);
            p.circle_stroke(key_c, rect.width() * 0.15, Stroke::new(3.0 * s, Color32::from_rgb(0xFB, 0xBF, 0x24)));
            let stem_end = c + Vec2::new(11.0 * s, 10.0 * s);
            p.line_segment(
                [key_c + Vec2::new(4.0 * s, 4.0 * s), stem_end],
                Stroke::new(3.0 * s, Color32::from_rgb(0xFB, 0xBF, 0x24)),
            );
            for t in [0.62_f32, 0.85] {
                let base = key_c + (stem_end - key_c) * t;
                p.line_segment(
                    [base, base + Vec2::new(1.0 * s, 6.0 * s)],
                    Stroke::new(2.6 * s, Color32::from_rgb(0xFB, 0xBF, 0x24)),
                );
            }
        }
        _ => {
            p.rect_filled(
                rect,
                Rounding::same(radius),
                Color32::from_rgb(0x2A, 0x34, 0x48),
            );
            let inner = rect.shrink2(Vec2::new(rect.width() * 0.08, rect.height() * 0.08));
            p.rect_filled(
                inner,
                Rounding::same(radius * 0.8),
                Color32::from_rgb(0x35, 0x42, 0x5C),
            );
            p.hline(
                rect.x_range().shrink(radius * 0.5),
                rect.top() + rect.height() * 0.04,
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(0xFF, 0xFF, 0xFF, 28)),
            );
            p.rect_stroke(
                rect,
                Rounding::same(radius),
                Stroke::new(1.0, Color32::from_rgb(0x55, 0x65, 0x82)),
            );
            let win = Rect::from_center_size(
                c,
                Vec2::new(rect.width() * 0.52, rect.height() * 0.42),
            );
            p.rect_stroke(
                win,
                Rounding::same(rect.width() * 0.06),
                Stroke::new(1.4, theme::TEXT),
            );
            p.hline(
                win.x_range(),
                win.top() + win.height() * 0.32,
                Stroke::new(1.2, theme::TEXT),
            );
            p.circle_filled(
                Pos2::new(
                    win.left() + win.height() * 0.16,
                    win.top() + win.height() * 0.16,
                ),
                rect.width() * 0.028,
                theme::ACCENT_CYAN,
            );
        }
    }
}

pub fn paint_icon_named(ui: &Ui, rect: Rect, tex: Option<&TextureHandle>, kind: IconKind, name: &str) {
    if tex.is_some() || kind != IconKind::Generic {
        paint_icon(ui, rect, tex, kind);
        return;
    }

    let painter = ui.painter();
    
    // Simple FNV-1a hash for deterministic hue
    let mut hash: u64 = 2166136261;
    for b in name.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(16777619);
    }
    let hue = (hash % 3600) as f32 / 10.0;

    // HSV to RGB conversion (S = 0.65, V = 0.85 for pleasant, vibrant color)
    let s = 0.65f32;
    let v = 0.85f32;
    let c = v * s;
    let x = c * (1.0 - ((hue / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (hue / 60.0) as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let bg_color = Color32::from_rgb(
        ((r + m) * 255.0).clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).clamp(0.0, 255.0) as u8,
    );

    let rounding = Rounding::same(rect.width() * 0.2);
    painter.rect_filled(rect, rounding, bg_color);

    // Subtle lighter top gloss
    let mut gloss_rect = rect;
    gloss_rect.max.y = rect.min.y + rect.height() * 0.45;
    let gloss_color = Color32::from_white_alpha(35);
    painter.rect_filled(gloss_rect, Rounding { nw: rounding.nw, ne: rounding.ne, sw: 0.0, se: 0.0 }, gloss_color);

    // Find first alphanumeric character
    let first_char = name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_ascii_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string());

    let font_id = FontId::proportional(rect.width() * 0.5);
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        first_char,
        font_id,
        Color32::WHITE,
    );
}

pub fn draw_wifi_glyph(p: &Painter, base: Pos2, color: Color32) {
    p.circle_filled(base, 1.6, color);
    for (radius, width) in [(6.0, 1.5), (11.0, 1.5)] {
        p.add(egui::Shape::line(
            (0..13)
                .map(|i| {
                    let angle = (-135.0 + i as f32 * (90.0 / 12.0)).to_radians();
                    Pos2::new(base.x + radius * angle.cos(), base.y + radius * angle.sin())
                })
                .collect(),
            Stroke::new(width, color),
        ));
    }
}

pub fn draw_wifi_bars(p: &Painter, base: Pos2, signal: u8, accent: Color32) {
    let active = ((signal as f32 / 100.0) * 4.0).ceil().clamp(1.0, 4.0) as i32;
    for i in 0..4 {
        let height = 4.5 + i as f32 * 3.0;
        let bar = Rect::from_min_size(
            Pos2::new(base.x - 10.0 + i as f32 * 6.0, base.y - height),
            Vec2::new(4.0, height),
        );
        let color = if (i as i32) < active {
            accent
        } else {
            Color32::from_white_alpha(55)
        };
        p.rect_filled(bar, Rounding::same(1.0), color);
    }
}

pub fn bluetooth_enabled() -> Option<bool> {
    let output = Command::new("timeout")
        .args(["3", "bluetoothctl", "show"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let line = line.trim();
        if let Some(val) = line.strip_prefix("Powered:") {
            let val = val.trim();
            if val.eq_ignore_ascii_case("yes") {
                return Some(true);
            } else if val.eq_ignore_ascii_case("no") {
                return Some(false);
            }
        }
    }
    None
}

pub fn set_bluetooth(on: bool) -> bool {
    let arg = if on { "on" } else { "off" };
    let status = Command::new("timeout")
        .args(["3", "bluetoothctl", "power", arg])
        .status();
    status.map(|s| s.success()).unwrap_or(false)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VolumeState {
    pub percent: u32,
    pub muted: bool,
}

fn run_timeout(args: &[&str]) -> Option<String> {
    let mut full_args = vec!["3"];
    full_args.extend_from_slice(args);
    let output = Command::new("timeout")
        .args(&full_args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).to_string())
}

fn status_timeout(args: &[&str]) -> bool {
    let mut full_args = vec!["3"];
    full_args.extend_from_slice(args);
    Command::new("timeout")
        .args(&full_args)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub(crate) fn parse_wpctl_volume(text: &str) -> Option<VolumeState> {
    // Expected: "Volume: 0.45" or "Volume: 0.45 [MUTED]"
    let line = text.lines().find(|l| l.contains("Volume:"))?;
    let parts: Vec<&str> = line.split_whitespace().collect();
    let vol_str = parts.iter().position(|&p| p == "Volume:").and_then(|i| parts.get(i + 1))?;
    let vol_f: f32 = vol_str.parse().ok()?;
    let percent = (vol_f * 100.0).round().clamp(0.0, 100.0) as u32;
    let muted = line.contains("[MUTED]");
    Some(VolumeState { percent, muted })
}

pub(crate) fn parse_pactl_volume(vol: &str, mute: &str) -> Option<VolumeState> {
    // vol output sample: "... 65% ..."
    let pct_idx = vol.find('%')?;
    let start = vol[..pct_idx]
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect::<String>();
    let percent = start.parse::<u32>().ok()?.clamp(0, 100);
    let muted = mute.to_lowercase().contains("yes");
    Some(VolumeState { percent, muted })
}

pub(crate) fn parse_amixer_volume(text: &str) -> Option<VolumeState> {
    // Expected line contains "[45%]" and either "[on]" or "[off]"
    let line = text.lines().find(|l| l.contains('%'))?;
    let pct_idx = line.find('%')?;
    let start = line[..pct_idx]
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect::<String>();
    let percent = start.parse::<u32>().ok()?.clamp(0, 100);

    let muted = if line.contains("[off]") && !line.contains("[on]") {
        true
    } else if line.contains("[on]") {
        false
    } else {
        false
    };

    Some(VolumeState { percent, muted })
}

pub fn volume_state() -> Option<VolumeState> {
    if let Some(out) = run_timeout(&["wpctl", "get-volume", "@DEFAULT_AUDIO_SINK@"]) {
        if let Some(state) = parse_wpctl_volume(&out) {
            return Some(state);
        }
    }

    let pactl_vol = run_timeout(&["pactl", "get-sink-volume", "@DEFAULT_SINK@"]);
    let pactl_mute = run_timeout(&["pactl", "get-sink-mute", "@DEFAULT_SINK@"]);
    if let (Some(v), Some(m)) = (pactl_vol, pactl_mute) {
        if let Some(state) = parse_pactl_volume(&v, &m) {
            return Some(state);
        }
    }

    if let Some(out) = run_timeout(&["amixer", "sget", "Master"]) {
        if let Some(state) = parse_amixer_volume(&out) {
            return Some(state);
        }
    }

    None
}

pub fn set_volume(percent: u32) -> bool {
    let p = percent.clamp(0, 100);
    let wpctl_val = format!("{:.2}", p as f32 / 100.0);
    if status_timeout(&["wpctl", "set-volume", "@DEFAULT_AUDIO_SINK@", &wpctl_val]) {
        return true;
    }

    let pactl_val = format!("{}%", p);
    if status_timeout(&["pactl", "set-sink-volume", "@DEFAULT_SINK@", &pactl_val]) {
        return true;
    }

    let amixer_val = format!("{}%", p);
    if status_timeout(&["amixer", "sset", "Master", &amixer_val]) {
        return true;
    }

    false
}

pub fn volume_muted() -> Option<bool> {
    volume_state().map(|s| s.muted)
}

pub fn set_volume_muted(muted: bool) -> bool {
    let arg = if muted { "1" } else { "0" };
    if status_timeout(&["wpctl", "set-mute", "@DEFAULT_AUDIO_SINK@", arg]) {
        return true;
    }

    let pactl_arg = if muted { "yes" } else { "no" };
    if status_timeout(&["pactl", "set-sink-mute", "@DEFAULT_SINK@", pactl_arg]) {
        return true;
    }

    let amixer_arg = if muted { "mute" } else { "unmute" };
    if status_timeout(&["amixer", "sset", "Master", amixer_arg]) {
        return true;
    }

    false
}

#[cfg(test)]
mod volume_tests {
    use super::*;

    #[test]
    fn test_parse_wpctl_volume() {
        let s1 = "Volume: 0.45\n";
        assert_eq!(parse_wpctl_volume(s1), Some(VolumeState { percent: 45, muted: false }));

        let s2 = "Volume: 1.00 [MUTED]";
        assert_eq!(parse_wpctl_volume(s2), Some(VolumeState { percent: 100, muted: true }));

        let garbage = "Audio is broken";
        assert_eq!(parse_wpctl_volume(garbage), None);
    }

    #[test]
    fn test_parse_pactl_volume() {
        let v = "Volume: front-left: 65536 / 100% / -0.00 dB";
        let m_yes = "Mute: yes";
        let m_no = "Mute: no";

        assert_eq!(parse_pactl_volume(v, m_yes), Some(VolumeState { percent: 100, muted: true }));
        assert_eq!(parse_pactl_volume(v, m_no), Some(VolumeState { percent: 100, muted: false }));

        assert_eq!(parse_pactl_volume("no percent here", m_no), None);
    }

    #[test]
    fn test_parse_amixer_volume() {
        let a1 = "  Capabilities: pvolume pswitch\n  Playback channels: Front Left - Front Right\n  Limits: Playback 0 - 64\n  Mono::\n  PlayBack 32 [50%] [on]";
        assert_eq!(parse_amixer_volume(a1), Some(VolumeState { percent: 50, muted: false }));

        let a2 = "  PlayBack 32 [80%] [off]";
        assert_eq!(parse_amixer_volume(a2), Some(VolumeState { percent: 80, muted: true }));

        assert_eq!(parse_amixer_volume("completely invalid"), None);
    }
}
