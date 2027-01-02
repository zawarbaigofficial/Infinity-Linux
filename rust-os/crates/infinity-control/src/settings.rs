// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Infinity OS Contributors
//! Infinity Settings — native Rust settings app for Infinity OS.
//!
//! Real system integration: themes/icons/cursors, wallpaper and accent, Ubuntu APT sources and
//! updates, NetworkManager Wi-Fi, firewall (ufw), timezone and time sync,
//! keyboard layout, mouse/touchpad, hostname, account password, devices.
#![allow(float_literal_f32_fallback)]

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Margin, RichText, Rounding, Stroke};

use infinity_control::*;

extern "C" {
    fn tzset();
}

/// Name of the user that owns this desktop session (live or installed).
/// Resolved from the real uid via /etc/passwd, never from the USER/LOGNAME
/// environment so a spoofed environment cannot aim helper actions at another account.
fn current_user() -> String {
    let uid = unsafe { libc::getuid() };
    if let Ok(passwd) = fs::read_to_string("/etc/passwd") {
        for line in passwd.lines() {
            let mut fields = line.split(':');
            if let (Some(name), Some(_), Some(id)) = (fields.next(), fields.next(), fields.next()) {
                if id.parse::<u32>().ok() == Some(uid) && !name.is_empty() {
                    return name.to_string();
                }
            }
        }
    }
    "live".to_string()
}

fn password_is_set(user: &str) -> bool {
    let out = Command::new("/usr/bin/passwd")
        .args(["-S", user])
        .output()
        .or_else(|_| Command::new("passwd").args(["-S", user]).output());
    match out {
        Ok(o) if o.status.success() => {
            let stdout = String::from_utf8_lossy(&o.stdout);
            stdout.split_whitespace().nth(1) == Some("P")
        }
        _ => false,
    }
}

/// Run a power action through the setuid helper (the desktop user cannot
/// call reboot(2) directly). Returns true when the helper accepted it.
fn run_power(mode: &str) -> bool {
    let direct = Command::new("/usr/bin/infinity-power")
        .arg(mode)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if direct.map(|st| st.success()).unwrap_or(false) {
        return true;
    }
    Command::new("/usr/bin/sudo")
        .args(["-n", "/usr/bin/infinity-power", mode])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|st| st.success())
        .unwrap_or(false)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    System,
    Personalization,
    Network,
    Devices,
    Apps,
    PathEnvironment,
    Accounts,
    TimeLanguage,
    Keyboard,
    Mouse,
    Privacy,
    Firewall,
    About,
}

impl Section {
    const ALL: &'static [Section] = &[
        Section::System,
        Section::Personalization,
        Section::Network,
        Section::Devices,
        Section::Apps,
        Section::PathEnvironment,
        Section::Accounts,
        Section::TimeLanguage,
        Section::Keyboard,
        Section::Mouse,
        Section::Privacy,
        Section::Firewall,
        Section::About,
    ];
    fn label(self) -> &'static str {
        match self {
            Section::System => "System",
            Section::Personalization => "Personalization",
            Section::Network => "Network & internet",
            Section::Devices => "Bluetooth & devices",
            Section::Apps => "Apps",
            Section::PathEnvironment => "PATH / Environment",
            Section::Accounts => "Accounts",
            Section::TimeLanguage => "Time & language",
            Section::Keyboard => "Keyboard",
            Section::Mouse => "Mouse & touchpad",
            Section::Privacy => "Privacy & security",
            Section::Firewall => "Firewall & updates",
            Section::About => "About",
        }
    }
    fn badge(self) -> BadgeIcon {
        match self {
            Section::System => BadgeIcon::System,
            Section::Personalization => BadgeIcon::Personalization,
            Section::Network => BadgeIcon::Network,
            Section::Devices => BadgeIcon::Devices,
            Section::Apps => BadgeIcon::Apps,
            Section::PathEnvironment => BadgeIcon::Path,
            Section::Accounts => BadgeIcon::Accounts,
            Section::TimeLanguage => BadgeIcon::Time,
            Section::Keyboard => BadgeIcon::Keyboard,
            Section::Mouse => BadgeIcon::Mouse,
            Section::Privacy => BadgeIcon::Privacy,
            Section::Firewall => BadgeIcon::Firewall,
            Section::About => BadgeIcon::About,
        }
    }
}

/// System folders always come first; user entries are appended after them
/// (mirrors infinity-session.sh), so /usr/bin/ffmpeg cannot be shadowed.
const SYSTEM_PATH_DIRS: [&str; 5] = ["/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"];
const MAX_PATH_ENTRIES: usize = 32;

fn paths_file() -> std::path::PathBuf {
    config_dir().join("paths.txt")
}

fn normalize_path_entry(raw: &str, home: &Path) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a folder path".into());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("Path must not contain control characters".into());
    }
    if trimmed.contains(':') {
        return Err("Path must not contain ':'".into());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err("Path must not contain spaces or whitespace".into());
    }

    let expanded_buf: PathBuf = if trimmed == "@" || trimmed == "@/" {
        home.to_path_buf()
    } else if let Some(rest) = trimmed.strip_prefix("@/") {
        let rel = rest.trim_start_matches('/');
        if rel.is_empty() {
            home.to_path_buf()
        } else {
            home.join(rel)
        }
    } else if let Some(rest) = trimmed.strip_prefix('@') {
        if rest.starts_with('/') {
            home.join(rest.trim_start_matches('/'))
        } else {
            home.join(rest)
        }
    } else if trimmed == "~" || trimmed == "~/" {
        home.to_path_buf()
    } else if let Some(rest) = trimmed.strip_prefix("~/") {
        let rel = rest.trim_start_matches('/');
        if rel.is_empty() {
            home.to_path_buf()
        } else {
            home.join(rel)
        }
    } else if trimmed.starts_with('~') {
        return Err("Unsupported '~' user alias; use '~', '~/...', '@', '@/...', or an absolute path".into());
    } else if trimmed.starts_with('/') {
        PathBuf::from(trimmed)
    } else {
        home.join(trimmed)
    };

    let raw_str = expanded_buf.to_string_lossy();
    let mut parts: Vec<&str> = Vec::new();
    for part in raw_str.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return Err("Path must not contain '..'".into());
        }
        parts.push(part);
    }

    let normalized = if parts.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", parts.join("/"))
    };

    if normalized.len() > 255 {
        return Err("Normalized path is longer than 255 characters".into());
    }

    Ok(normalized)
}

/// Validation identical to apply_user_paths() in infinity-session.sh.
/// Returns Err(reason) for entries the session would silently skip, except
/// a missing folder, which is saveable (session skips it until it exists).
fn validate_path_entry(entry: &str, existing: &[String]) -> Result<(), String> {
    let normalized = normalize_path_entry(entry, &home_dir())?;
    if SYSTEM_PATH_DIRS.contains(&normalized.as_str()) {
        return Err("That folder is already in the system PATH".into());
    }
    if existing.iter().any(|e| e == &normalized) {
        return Err("That folder is already in the list".into());
    }
    if existing.len() >= MAX_PATH_ENTRIES {
        return Err("At most 32 user folders are applied".into());
    }
    Ok(())
}

fn path_entry_warning(entry: &str) -> Option<String> {
    let normalized = match normalize_path_entry(entry, &home_dir()) {
        Ok(n) => n,
        Err(reason) => return Some(reason),
    };
    if let Err(reason) = validate_path_entry(&normalized, &[]) {
        return Some(reason);
    }
    if !std::path::Path::new(&normalized).is_dir() {
        return Some(format!(
            "Folder \"{normalized}\" does not exist yet; skipped until it does"
        ));
    }
    None
}

fn resolve_in_path(program: &str) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|dir| {
        let candidate = dir.join(program);
        let meta = fs::metadata(&candidate).ok()?;
        (meta.is_file() && meta.permissions().mode() & 0o111 != 0).then_some(candidate)
    })
}

#[derive(Clone)]
struct AppRow {
    name: String,
    exec: String,
    source: String,
    path: String,
}

/// Launch a .desktop entry: gio handles Exec quoting, field codes,
/// DBusActivatable and Terminal=true correctly.
fn open_desktop_app(app: &AppRow) {
    let _ = Command::new("gio")
        .args(["launch", &app.path])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

const WP_IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "gif", "bmp", "avif", "heic", "tiff",
];
const WP_VIDEO_EXTS: &[&str] = &["mp4", "webm", "mkv", "mov", "m4v"];

/// Expand ~/ and relative-to-home paths; the old code stored the raw typed
/// string, so "~/Pictures/x.jpg" failed and "Pictures/x.png" resolved
/// against two different CWDs in Settings vs the desktop.
fn expand_user_path(raw: &str) -> PathBuf {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    if raw == "~" {
        return home_dir();
    }
    let p = PathBuf::from(raw);
    if p.is_absolute() {
        p
    } else {
        home_dir().join(p)
    }
}

fn wp_custom_dir() -> PathBuf {
    home_dir().join(".local/share/backgrounds/infinity/custom")
}

fn content_tag(path: &Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if let Ok(bytes) = fs::read(path) {
        bytes.hash(&mut h);
    }
    format!("{:016x}", h.finish())
}

/// Animated? ffprobe ships with ffmpeg. >1 frame or a real duration means
/// live; a static webp/gif stays a still.
fn is_animated(path: &Path) -> bool {
    let out = cmd_output(
        "/usr/bin/ffprobe",
        &[
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=nb_frames,duration",
            "-of",
            "csv=p=0",
            &path.to_string_lossy(),
        ],
    );
    let mut it = out.split(',');
    let frames: u64 = it.next().and_then(|s| s.trim().parse().ok()).unwrap_or(1);
    let dur: f64 = it.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0.0);
    frames > 1 || dur > 0.1
}

fn ffmpeg_poster(src: &Path, dst: &Path) -> Result<(), String> {
    for ss in ["1", "0"] {
        // -ss 1 fails on short clips/GIFs; retry at 0.
        let ok = Command::new("/usr/bin/ffmpeg")
            .args(["-nostdin", "-y", "-ss", ss, "-i"])
            .arg(src)
            .args(["-frames:v", "1", "-vf", "scale='min(1920,iw)':-2"])
            .arg(dst)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok && dst.is_file() {
            return Ok(());
        }
    }
    Err("Could not read a frame from that file (unsupported or corrupt?)".into())
}

/// Validate + copy/normalise `raw` into the custom dir and write config.
/// Returns the new `wallpaper=` value. Copying means the wallpaper survives
/// the USB stick being unplugged and same-path overwrites cannot go stale.
fn apply_wallpaper_file(raw: &str) -> Result<String, String> {
    let src = expand_user_path(raw);
    if !src.is_file() {
        return Err(format!("File not found: {}", src.display()));
    }
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let dir = wp_custom_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("wallpaper")
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect::<String>();
    let tag = content_tag(&src);
    let mut cfg = read_config();
    let value = if WP_VIDEO_EXTS.contains(&ext.as_str())
        || (["gif", "webp"].contains(&ext.as_str()) && is_animated(&src))
    {
        let dst = dir.join(format!("{stem}-{tag}.{ext}"));
        if !dst.is_file() {
            fs::copy(&src, &dst).map_err(|e| e.to_string())?;
        }
        let poster = dir.join(format!("{stem}-{tag}-poster.png"));
        ffmpeg_poster(&dst, &poster)?;
        cfg.insert(
            "wallpaper_poster".into(),
            poster.to_string_lossy().into_owned(),
        );
        format!("live:{}", dst.display())
    } else if WP_IMAGE_EXTS.contains(&ext.as_str()) {
        // Normalise any picture (webp/avif/heic/EXIF-rotated jpeg) to PNG,
        // capped at 2560 wide: desktop decode is then always png, upright.
        let dst = dir.join(format!("{stem}-{tag}.png"));
        let ok = Command::new("/usr/bin/ffmpeg")
            .args(["-nostdin", "-y", "-i"])
            .arg(&src)
            .args(["-frames:v", "1", "-vf", "scale='min(2560,iw)':-2"])
            .arg(&dst)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok || !dst.is_file() {
            return Err("That picture could not be decoded (unsupported or corrupt?)".into());
        }
        cfg.remove("wallpaper_poster");
        format!("image:{}", dst.display())
    } else {
        return Err(format!(
            "Unsupported file type .{ext} — use a picture (jpg/png/webp) or video (mp4/webm)"
        ));
    };
    cfg.insert("wallpaper".into(), value.clone());
    write_config(&cfg)?;
    Ok(value)
}

const WALLPAPERS: &[(&str, &str, Color32)] = &[
    ("bloom", "Bloom (default)", Color32::from_rgb(0x25, 0x63, 0xEB)),
    ("ocean", "Ocean", Color32::from_rgb(0x0B, 0x8F, 0xA6)),
    ("sunset", "Sunset", Color32::from_rgb(0xE0, 0x6A, 0x3B)),
    ("aurora", "Aurora", Color32::from_rgb(0x3A, 0xB8, 0x7A)),
    ("lilac", "Lilac", Color32::from_rgb(0x8B, 0x5C, 0xF6)),
    ("graphite", "Graphite", Color32::from_rgb(0x3A, 0x44, 0x55)),
    ("infinity-bloom", "Infinity Bloom", Color32::from_rgb(0x1C, 0x2F, 0x44)),
    ("infinity-glass", "Infinity Glass", Color32::from_rgb(0x49, 0x68, 0x7E)),
    ("infinity-universe", "Infinity Universe", Color32::from_rgb(0x13, 0x30, 0x49)),
    ("infinity-radiation", "Infinity Radiation", Color32::from_rgb(0x17, 0x30, 0x4D)),
    ("infinity-galaxy", "Infinity Galaxy", Color32::from_rgb(0x1C, 0x37, 0x56)),
];

const ACCENTS: &[(&str, &str, Color32)] = &[
    ("cyan", "Cyan", Color32::from_rgb(0x63, 0xE2, 0xFF)),
    ("blue", "Blue", Color32::from_rgb(0x3B, 0x82, 0xF6)),
    ("purple", "Purple", Color32::from_rgb(0xA7, 0x7B, 0xFF)),
    ("green", "Green", Color32::from_rgb(0x4A, 0xDE, 0x80)),
    ("orange", "Orange", Color32::from_rgb(0xFB, 0x92, 0x3C)),
    ("pink", "Pink", Color32::from_rgb(0xF4, 0x72, 0xB6)),
];

const GTK_THEMES: &[(&str, &str)] = &[
    ("ZorinBlue-Dark", "Zorin Blue Dark (default)"),
    ("ZorinBlue-Light", "Zorin Blue Light"),
    ("ZorinGrey-Dark", "Zorin Grey Dark"),
    ("ZorinGrey-Light", "Zorin Grey Light"),
    ("ZorinPurple-Dark", "Zorin Purple Dark"),
    ("ZorinPurple-Light", "Zorin Purple Light"),
    ("ZorinGreen-Dark", "Zorin Green Dark"),
    ("ZorinOrange-Dark", "Zorin Orange Dark"),
    ("ZorinRed-Dark", "Zorin Red Dark"),
    ("Adwaita", "Adwaita"),
];

const ICON_THEMES: &[&str] = &[
    "Zorin",
    "ZorinBlue-Dark",
    "ZorinBlue-Light",
    "ZorinGrey-Dark",
    "ZorinGrey-Light",
    "ZorinPurple-Dark",
    "ZorinGreen-Dark",
    "ZorinOrange-Dark",
    "ZorinRed-Dark",
    "Adwaita",
];

const CURSOR_THEMES: &[&str] = &["Adwaita", "Zorin", "ZorinBlue-Dark", "ZorinGrey-Dark"];

const CURSOR_COLORS: &[(&str, &str, Color32)] = &[
    ("default", "Default", Color32::from_rgb(0xE6, 0xEC, 0xF5)),
    ("white", "White", Color32::from_rgb(0xFF, 0xFF, 0xFF)),
    ("black", "Black", Color32::from_rgb(0x18, 0x1B, 0x24)),
    ("blue", "Blue", Color32::from_rgb(0x3B, 0x82, 0xF6)),
    ("cyan", "Cyan", Color32::from_rgb(0x63, 0xE2, 0xFF)),
    ("green", "Green", Color32::from_rgb(0x4A, 0xDE, 0x80)),
    ("orange", "Orange", Color32::from_rgb(0xFB, 0x92, 0x3C)),
    ("pink", "Pink", Color32::from_rgb(0xF4, 0x72, 0xB6)),
];

const TASKBAR_LAYOUTS: &[(&str, &str)] = &[("center", "Centered (Windows 11)"), ("left", "Left aligned")];

const COMPONENT_THEMES: &[(&str, &str, &str)] = &[
    ("theme_desktop", "Desktop", "Wallpaper area and desktop icons"),
    ("theme_taskbar", "Taskbar", "Taskbar strip and tray"),
    ("theme_menus", "Menus & popups", "Start menu, quick settings and context menus"),
    ("theme_filemanager", "File Manager", "Infinity File Manager window"),
    ("theme_taskmanager", "Task Manager", "Infinity Task Manager window"),
    ("theme_notepad", "Notepad", "Infinity Notepad window"),
    ("theme_terminal", "Terminal", "Infinity Terminal window"),
    ("theme_settings", "Settings", "This Settings app"),
    ("theme_login", "Login & lock screen", "Sign-in and lock screen"),
];

fn valid_component_theme(v: &str) -> String {
    match v {
        "dark" | "light" => v.to_string(),
        _ => "system".to_string(),
    }
}

fn valid_fm_appearance(v: &str) -> String {
    if v == "glass" {
        "glass".to_string()
    } else {
        "opaque".to_string()
    }
}

pub fn valid_taskbar_glass(s: &str) -> String {
    match s {
        "default" | "transparent" | "pink" | "blue" | "white" | "dark" | "purple" | "mint" => s.to_string(),
        _ => "default".to_string(),
    }
}

pub fn valid_start_icon(s: &str) -> String {
    match s {
        "infinity" | "mac" | "windows11" | "custom" => s.to_string(),
        _ => "infinity".to_string(),
    }
}

pub const TASKBAR_GLASSES: &[(&str, &str)] = &[
    ("default", "Default"),
    ("transparent", "Glass Transparent"),
    ("pink", "Pink Glass"),
    ("blue", "Blue Glass"),
    ("white", "White Glass"),
    ("dark", "Dark Glass"),
    ("purple", "Purple Glass"),
    ("mint", "Mint Glass"),
];

pub const START_ICONS: &[(&str, &str)] = &[
    ("infinity", "Infinity"),
    ("mac", "Mac-style"),
    ("windows11", "Windows 11-style"),
    ("custom", "Custom picture"),
];

fn parse_fm_glass_percent(v: &str) -> u32 {
    let s = v.trim().trim_end_matches('%');
    if let Ok(dec) = s.parse::<f32>() {
        if dec.is_finite() && dec > 0.0 {
            let val = if dec < 10.0 { dec * 100.0 } else { dec };
            return val.clamp(60.0, 95.0).round() as u32;
        }
    }
    82
}

fn format_fm_glass_alpha(val: u32) -> String {
    let clamped = val.clamp(60, 95);
    let dec = clamped as f32 / 100.0;
    let s = format!("{:.2}", dec);
    s
}

pub fn segmented_theme(ui: &mut egui::Ui, value: &mut String) -> bool {
    segmented_choice(
        ui,
        value,
        &[("system", "System"), ("dark", "Dark"), ("light", "Light")],
    )
}

pub fn segmented_choice(
    ui: &mut egui::Ui,
    value: &mut String,
    options: &[(&str, &str)],
) -> bool {
    let pal = palette();
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (id, label) in options {
            let selected = value.as_str() == *id;
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(92.0, 30.0), egui::Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, *label));
            let p = ui.painter();
            let fill = if selected {
                ACCENT_BLUE
            } else if resp.hovered() {
                pal.hover
            } else {
                pal.elevated
            };
            p.rect_filled(rect, Rounding::same(7.0), fill);
            if selected {
                let center = egui::pos2(rect.left() + 14.0, rect.center().y);
                p.add(egui::Shape::line(
                    vec![
                        center + egui::Vec2::new(-4.0, 0.0),
                        center + egui::Vec2::new(-1.0, 3.0),
                        center + egui::Vec2::new(4.0, -3.0),
                    ],
                    Stroke::new(1.8, Color32::WHITE),
                ));
            }
            p.text(
                egui::pos2(
                    rect.center().x + if selected { 7.0 } else { 0.0 },
                    rect.center().y,
                ),
                egui::Align2::CENTER_CENTER,
                *label,
                egui::FontId::proportional(12.5),
                if selected { Color32::WHITE } else { pal.text },
            );
            if resp.has_focus() {
                p.rect_stroke(rect.shrink(1.0), Rounding::same(7.0), Stroke::new(2.0, ACCENT_BLUE));
            }
            if resp.clicked() && !selected {
                *value = (*id).to_string();
                changed = true;
            }
        }
    });
    changed
}

fn accent_hex(id: &str) -> &'static str {
    match id {
        "blue" => "#3B82F6",
        "purple" => "#A77BFF",
        "green" => "#4ADE80",
        "orange" => "#FB923C",
        "pink" => "#F472B6",
        _ => "#63E2FF",
    }
}

const TIMEZONES: &[&str] = &[
    "Etc/UTC",
    "Asia/Dhaka",
    "Asia/Kolkata",
    "Asia/Karachi",
    "Asia/Dubai",
    "Asia/Singapore",
    "Asia/Tokyo",
    "Europe/London",
    "Europe/Berlin",
    "Europe/Paris",
    "America/New_York",
    "America/Chicago",
    "America/Los_Angeles",
    "Australia/Sydney",
];

const LAYOUTS: &[(&str, &str)] = &[
    ("us", "English (US)"),
    ("gb", "English (UK)"),
    ("bd", "Bangla"),
    ("in", "English (India)"),
    ("de", "German"),
    ("fr", "French"),
    ("es", "Spanish"),
    ("se", "Swedish"),
    ("ru", "Russian"),
    ("jp", "Japanese"),
    ("arabic", "Arabic"),
];

const LANGUAGES: &[(&str, &str)] = &[
    ("en_US.UTF-8", "English (United States)"),
    ("en_GB.UTF-8", "English (United Kingdom)"),
    ("bn_BD.UTF-8", "বাংলা (Bangladesh)"),
    ("hi_IN.UTF-8", "हिन्दी (India)"),
    ("de_DE.UTF-8", "Deutsch"),
    ("fr_FR.UTF-8", "Français"),
    ("es_ES.UTF-8", "Español"),
];

struct SettingsApp {
    section: Section,
    config: BTreeMap<String, String>,
    wallpaper: String,
    accent: String,
    settings_corner_radius: u32,
    settings_card_opacity: u32,
    gtk_theme: String,
    icon_theme: String,
    cursor_theme: String,
    cursor_color: String,
    theme_mode: String,
    taskbar_align: String,
    sidebar_compact: bool,
    timezone: String,
    language: String,
    layout: String,
    cursor_size: u32,
    ui_scale: u32,
    pending_scale: Option<f32>,
    natural_scroll: bool,
    tap_click: bool,
    hostname: String,
    image_path: String,
    pw_old: String,
    pw_new: String,
    pw_confirm: String,
    pw_show: bool,
    pw_is_set: bool,
    display_name_edit: String,
    avatar_path_edit: String,
    avatar_picker_dir: Option<PathBuf>,
    account_rx: Option<Receiver<String>>,
    account_busy: bool,
    avatar_tex: Option<(String, egui::TextureHandle)>,
    camera: bool,
    microphone: bool,
    location: bool,
    idle_enabled: bool,
    idle_dim_min: u32,
    idle_lock_min: u32,
    idle_suspend_min: u32,
    lid_action: String,
    net_text: String,
    devices_text: String,
    firewall_text: String,
    firewall_on: bool,
    apps: Vec<AppRow>,
    app_count: usize,
    job_log: String,
    job_rx: Option<Receiver<String>>,
    busy: bool,
    status: String,
    component_themes: BTreeMap<String, String>,
    taskbar_style: String,
    taskbar_glass: String,
    start_icon: String,
    start_icon_custom: String,
    tray_overflow: bool,
    tray_hidden: String,
    start_picker_dir: Option<PathBuf>,
    search_visible: bool,
    filemanager_appearance: String,
    filemanager_glass_alpha: u32,
    path_entries: Vec<String>,
    path_new: String,
    path_loaded: bool,
    path_dirty: bool,
    path_ffmpeg: String,
    wallpaper_fit: String,
    wallpaper_dim: u32,
    wallpaper_live_fps: u32,
    wallpaper_pause_battery: bool,
    wallpaper_pause_fullscreen: bool,
    wallpaper_slideshow_mins: u32,
    wm_tiling_gaps: bool,
    wm_gap_px: u32,
    wm_workspaces: bool,
    wm_workspace_count: u32,
    picker_dir: Option<PathBuf>,
    wallpaper_rx: Option<Receiver<String>>,
    apps_refreshed: Instant,
}

impl SettingsApp {
    fn new(cc: &eframe::CreationContext<'_>, section: Section) -> Self {
        apply_theme(&cc.egui_ctx);
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let config = read_config();
        let wallpaper = config_value(&config, "wallpaper", "bloom");
        let image_path = wallpaper
            .strip_prefix("image:")
            .unwrap_or("")
            .to_string();
        let hostname = read_trim("/etc/hostname");
        let mut component_themes = BTreeMap::new();
        for (key, _, _) in COMPONENT_THEMES {
            component_themes.insert(
                key.to_string(),
                valid_component_theme(&config_value(&config, key, "system")),
            );
        }
        // Smooth floating taskbar is the default; classic only when chosen.
        let taskbar_style = if config_value(&config, "taskbar_style", "smooth") == "classic" {
            "classic".to_string()
        } else {
            "smooth".to_string()
        };
        let filemanager_appearance = valid_fm_appearance(&config_value(&config, "filemanager_appearance", "opaque"));
        let filemanager_glass_alpha = parse_fm_glass_percent(&config_value(&config, "filemanager_glass_alpha", "0.82"));
        let search_visible = config_value(&config, "search_visible", "true") != "false";
        let taskbar_glass = valid_taskbar_glass(&config_value(&config, "taskbar_glass", "default"));
        let start_icon = valid_start_icon(&config_value(&config, "start_icon", "infinity"));
        let start_icon_custom = config_value(&config, "start_icon_custom", "");
        let tray_overflow = config_value(&config, "tray_overflow", "true") != "false";
        let tray_hidden = config_value(&config, "tray_hidden", "");
        let wallpaper_fit = {
            let v = config_value(&config, "wallpaper_fit", "fill");
            if ["fill", "fit", "stretch", "center", "tile"].contains(&v.as_str()) {
                v
            } else {
                "fill".to_string()
            }
        };
        let wallpaper_dim = config_value(&config, "wallpaper_dim", "0")
            .parse::<u32>()
            .unwrap_or(0)
            .min(80);
        let wallpaper_live_fps = config_value(&config, "wallpaper_live_fps", "15")
            .parse::<u32>()
            .unwrap_or(15)
            .clamp(5, 30);
        let wallpaper_pause_battery =
            config_value(&config, "wallpaper_pause_battery", "true") != "false";
        let wallpaper_pause_fullscreen =
            config_value(&config, "wallpaper_pause_fullscreen", "true") != "false";
        let wallpaper_slideshow_mins = config_value(&config, "wallpaper_slideshow_mins", "15")
            .parse::<u32>()
            .unwrap_or(15)
            .clamp(1, 1440);
        let wm_tiling_gaps = config_value(&config, "wm_tiling_gaps", "true") != "false";
        let wm_gap_px = config_value(&config, "wm_gap_px", "8")
            .parse::<u32>()
            .unwrap_or(8)
            .clamp(0, 24);
        let wm_workspaces = config_value(&config, "wm_workspaces", "true") != "false";
        let wm_workspace_count = config_value(&config, "wm_workspace_count", "4")
            .parse::<u32>()
            .unwrap_or(4)
            .clamp(2, 4);
        let mut app = Self {
            section,
            accent: config_value(&config, "accent", "cyan"),
            settings_corner_radius: config_value(&config, "settings_corner_radius", "16")
                .parse::<u32>()
                .unwrap_or(16)
                .clamp(0, 24),
            settings_card_opacity: config_value(&config, "settings_card_opacity", "92")
                .parse::<u32>()
                .unwrap_or(92)
                .clamp(55, 100),
            gtk_theme: config_value(&config, "gtk_theme", "ZorinBlue-Dark"),
            icon_theme: config_value(&config, "icon_theme", "Zorin"),
            cursor_theme: config_value(&config, "cursor_theme", "Adwaita"),
            cursor_color: {
                let c = config_value(&config, "cursor_color", "default");
                if c == "default" || cursor_rgb(&c).is_some() {
                    c
                } else {
                    "default".to_string()
                }
            },
            theme_mode: config_value(&config, "theme_mode", "dark"),
            taskbar_align: config_value(&config, "taskbar_align", "center"),
            sidebar_compact: config_value(&config, "settings_sidebar_compact", "false") == "true",
            timezone: config_value(&config, "timezone", "Etc/UTC"),
            language: config_value(&config, "language", "en_US.UTF-8"),
            layout: config_value(&config, "keyboard_layout", "us"),
            cursor_size: config_value(&config, "cursor_size", "24")
                .parse::<u32>()
                .unwrap_or(24)
                .clamp(16, 64),
            ui_scale: config_value(&config, "ui_scale", "100")
                .parse::<u32>()
                .unwrap_or(100)
                .clamp(75, 200),
            pending_scale: None,
            natural_scroll: config_value(&config, "natural_scroll", "false") == "true",
            tap_click: config_value(&config, "tap_click", "true") == "true",
            hostname: if hostname.is_empty() {
                "infinity-os".to_string()
            } else {
                hostname
            },
            image_path,
            pw_old: String::new(),
            pw_new: String::new(),
            pw_confirm: String::new(),
            pw_show: false,
            pw_is_set: password_is_set(&current_user()),
            display_name_edit: user_identity().display_name,
            avatar_path_edit: String::new(),
            avatar_picker_dir: None,
            account_rx: None,
            account_busy: false,
            avatar_tex: None,
            camera: config_value(&config, "camera", "true") == "true",
            microphone: config_value(&config, "microphone", "true") == "true",
            location: config_value(&config, "location", "false") == "true",
            idle_enabled: config_value(&config, "idle_enabled", "true") != "false",
            idle_dim_min: config_value(&config, "idle_dim_min", "5")
                .parse::<u32>()
                .unwrap_or(5)
                .clamp(0, 120),
            idle_lock_min: config_value(&config, "idle_lock_min", "10")
                .parse::<u32>()
                .unwrap_or(10)
                .clamp(0, 240),
            idle_suspend_min: config_value(&config, "idle_suspend_min", "0")
                .parse::<u32>()
                .unwrap_or(0)
                .clamp(0, 240),
            lid_action: match config_value(&config, "lid_close_action", "lock").as_str() {
                "ignore" => "ignore".to_string(),
                "suspend" => "suspend".to_string(),
                _ => "lock".to_string(),
            },
            net_text: String::new(),
            devices_text: String::new(),
            firewall_text: String::new(),
            firewall_on: false,
            apps: Vec::new(),
            app_count: 0,
            job_log: String::new(),
            job_rx: None,
            busy: false,
            status: String::new(),
            wallpaper,
            config,
            component_themes,
            taskbar_style,
            taskbar_glass,
            start_icon,
            start_icon_custom,
            tray_overflow,
            tray_hidden,
            start_picker_dir: None,
            search_visible,
            filemanager_appearance,
            filemanager_glass_alpha,
            path_entries: Vec::new(),
            path_new: String::new(),
            path_loaded: false,
            path_dirty: false,
            path_ffmpeg: String::new(),
            wallpaper_fit,
            wallpaper_dim,
            wallpaper_live_fps,
            wallpaper_pause_battery,
            wallpaper_pause_fullscreen,
            wallpaper_slideshow_mins,
            wm_tiling_gaps,
            wm_gap_px,
            wm_workspaces,
            wm_workspace_count,
            picker_dir: None,
            wallpaper_rx: None,
            apps_refreshed: Instant::now(),
        };
        app.sync_card_style();
        app.refresh_network();
        app.refresh_devices();
        app.refresh_firewall();
        app.refresh_apps();
        app
    }

    fn accent_color(&self) -> Color32 {
        ACCENTS
            .iter()
            .find(|(id, _, _)| *id == self.accent)
            .map(|(_, _, c)| *c)
            .unwrap_or(ACCENT)
    }

    fn sync_card_style(&self) {
        set_card_style(
            self.settings_corner_radius,
            self.settings_card_opacity,
            self.accent_color(),
        );
    }

    fn save_config(&mut self) -> bool {
        // Merge into the current file, not the snapshot from app start:
        // the panel/PATH page may have written keys since we opened.
        let mut cfg = read_config();
        cfg.insert("wallpaper".into(), self.wallpaper.clone());
        cfg.insert("wallpaper_fit".into(), self.wallpaper_fit.clone());
        cfg.insert("wallpaper_dim".into(), self.wallpaper_dim.to_string());
        cfg.insert(
            "wallpaper_live_fps".into(),
            self.wallpaper_live_fps.to_string(),
        );
        cfg.insert(
            "wallpaper_pause_battery".into(),
            self.wallpaper_pause_battery.to_string(),
        );
        cfg.insert(
            "wallpaper_pause_fullscreen".into(),
            self.wallpaper_pause_fullscreen.to_string(),
        );
        cfg.insert(
            "wallpaper_slideshow_mins".into(),
            self.wallpaper_slideshow_mins.to_string(),
        );
        cfg.insert(
            "wm_tiling_gaps".into(),
            self.wm_tiling_gaps.to_string(),
        );
        cfg.insert(
            "wm_gap_px".into(),
            self.wm_gap_px.to_string(),
        );
        cfg.insert(
            "wm_workspaces".into(),
            self.wm_workspaces.to_string(),
        );
        cfg.insert(
            "wm_workspace_count".into(),
            self.wm_workspace_count.to_string(),
        );
        cfg.insert("accent".into(), self.accent.clone());
        cfg.insert(
            "settings_corner_radius".into(),
            self.settings_corner_radius.to_string(),
        );
        cfg.insert(
            "settings_card_opacity".into(),
            self.settings_card_opacity.to_string(),
        );
        cfg.insert("gtk_theme".into(), self.gtk_theme.clone());
        cfg.insert("icon_theme".into(), self.icon_theme.clone());
        cfg.insert("cursor_theme".into(), self.cursor_theme.clone());
        cfg.insert("cursor_color".into(), self.cursor_color.clone());
        cfg.insert("theme_mode".into(), self.theme_mode.clone());
        cfg.insert("taskbar_align".into(), self.taskbar_align.clone());
        cfg.insert(
            "settings_sidebar_compact".into(),
            self.sidebar_compact.to_string(),
        );
        cfg.insert("timezone".into(), self.timezone.clone());
        cfg.insert("language".into(), self.language.clone());
        cfg.insert("keyboard_layout".into(), self.layout.clone());
        cfg.insert("cursor_size".into(), self.cursor_size.to_string());
        cfg.insert("ui_scale".into(), self.ui_scale.to_string());
        cfg.insert("natural_scroll".into(), self.natural_scroll.to_string());
        cfg.insert("tap_click".into(), self.tap_click.to_string());
        cfg.insert("camera".into(), self.camera.to_string());
        cfg.insert("microphone".into(), self.microphone.to_string());
        cfg.insert("location".into(), self.location.to_string());
        for (key, _, _) in COMPONENT_THEMES {
            cfg.insert(key.to_string(), valid_component_theme(self.component_themes.get(*key).map(|s| s.as_str()).unwrap_or("system")));
        }
        cfg.insert("taskbar_style".into(), if self.taskbar_style == "smooth" { "smooth" } else { "classic" }.to_string());
        cfg.insert("taskbar_style_migrated".into(), "1".to_string());
        cfg.insert("search_visible".into(), self.search_visible.to_string());
        cfg.insert("taskbar_glass".into(), valid_taskbar_glass(&self.taskbar_glass));
        cfg.insert("start_icon".into(), valid_start_icon(&self.start_icon));
        cfg.insert("start_icon_custom".into(), self.start_icon_custom.trim().to_string());
        cfg.insert("tray_overflow".into(), self.tray_overflow.to_string());
        cfg.insert("tray_hidden".into(), self.tray_hidden.clone());
        cfg.insert("filemanager_appearance".into(), valid_fm_appearance(&self.filemanager_appearance));
        cfg.insert("filemanager_glass_alpha".into(), format_fm_glass_alpha(self.filemanager_glass_alpha));
        match write_config(&cfg) {
            Ok(_) => {
                self.config = cfg;
                self.status = "Settings saved".to_string();
                let _ = write_system_file(
                    "/etc/infinity/privacy.conf",
                    &format!(
                        "camera={}\nmicrophone={}\nlocation={}\n",
                        self.camera, self.microphone, self.location
                    ),
                );
                true
            }
            Err(e) => {
                self.status = format!("Could not save settings: {e}");
                false
            }
        }
    }

    /// True when the idle/lid controls differ from the values saved in
    /// settings.conf, so a slider release without a value change does not
    /// rewrite the file or show the save message again.
    fn power_idle_dirty(&self) -> bool {
        let saved = |key: &str, default: &str| config_value(&self.config, key, default);
        saved("idle_enabled", "true") != self.idle_enabled.to_string()
            || saved("idle_dim_min", "5") != self.idle_dim_min.to_string()
            || saved("idle_lock_min", "10") != self.idle_lock_min.to_string()
            || saved("idle_suspend_min", "0") != self.idle_suspend_min.to_string()
            || saved("lid_close_action", "lock") != self.lid_action
    }

    /// Save the power/idle settings read by `infinity-powerd` from settings.conf.
    /// Called on a slider release or a discrete control change, never while a
    /// slider is being dragged.
    fn save_power_idle(&mut self) {
        self.idle_dim_min = self.idle_dim_min.clamp(0, 120);
        self.idle_lock_min = self.idle_lock_min.clamp(0, 240);
        self.idle_suspend_min = self.idle_suspend_min.clamp(0, 240);
        if !matches!(self.lid_action.as_str(), "ignore" | "lock" | "suspend") {
            self.lid_action = "lock".to_string();
        }
        if !self.power_idle_dirty() {
            return;
        }
        let pairs = [
            ("idle_enabled", self.idle_enabled.to_string()),
            ("idle_dim_min", self.idle_dim_min.to_string()),
            ("idle_lock_min", self.idle_lock_min.to_string()),
            ("idle_suspend_min", self.idle_suspend_min.to_string()),
            ("lid_close_action", self.lid_action.clone()),
        ];
        let mut cfg = read_config();
        for (key, value) in pairs {
            cfg.insert(key.to_string(), value.clone());
            self.config.insert(key.to_string(), value);
        }
        match write_config(&cfg) {
            Ok(()) => self.status = "Power and idle settings saved".to_string(),
            Err(e) => self.status = format!("Could not save power settings: {e}"),
        }
    }

    fn refresh_network(&mut self) {
        let status = cmd_output("nmcli", &["-t", "general", "status"]);
        let devices = cmd_output("nmcli", &["-t", "device", "status"]);
        let wifi = cmd_output("nmcli", &["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"]);
        let radio = cmd_output("nmcli", &["radio", "wifi"]);
        let dns = read_trim("/etc/resolv.conf");
        self.net_text = format!(
            "NetworkManager: {status}\n\nDevices:\n{devices}\n\nWi-Fi radio: {radio}\n\nConnection details:\n{wifi}\n\nDNS resolver:\n{dns}"
        );
    }

    fn refresh_devices(&mut self) {
        self.devices_text = shell(
            "printf 'USB devices:\\n'; for f in /sys/bus/usb/devices/*/product; do [ -r \"$f\" ] && printf '  - %s\\n' \"$(cat \"$f\")\"; done; \
             printf '\\nPCI network / display:\\n'; for d in /sys/bus/pci/devices/*; do c=$(cat \"$d/class\" 2>/dev/null); case \"$c\" in 0x02*|0x03*) printf '  - %s  %s\\n' \"$(cat \"$d/vendor\" 2>/dev/null)\" \"$(cat \"$d/device\" 2>/dev/null)\";; esac; done; \
             printf '\\nAudio:\\n'; cat /proc/asound/cards 2>/dev/null || true; \
             printf '\\nBluetooth controllers:\\n'; ls /sys/class/bluetooth 2>/dev/null || echo '  none detected'; \
             printf '\\nInput devices:\\n'; cat /sys/class/input/input*/name 2>/dev/null | sed 's/^/  - /' || true",
        );
    }

    fn refresh_firewall(&mut self) {
        let status = cmd_output("ufw", &["status", "verbose"]);
        self.firewall_on = status.contains("Status: active");
        self.firewall_text = status;
    }

    fn refresh_apps(&mut self) {
        self.apps_refreshed = Instant::now();
        let mut rows: Vec<AppRow> = Vec::new();
        let mut seen_ids: Vec<String> = Vec::new();
        let home = home_dir().display().to_string();
        // Priority order, same as the panel scanner: user entries shadow
        // system ones. Dedup by desktop-file id (file stem), not by name,
        // so an apt and a Flatpak build of one app both stay listed.
        let dirs = [
            format!("{home}/.local/share/applications"),
            format!("{home}/.local/share/flatpak/exports/share/applications"),
            "/usr/local/share/applications".to_string(),
            "/usr/share/applications".to_string(),
            "/var/lib/flatpak/exports/share/applications".to_string(),
        ];
        for dir in dirs {
            let Ok(entries) = fs::read_dir(&dir) else { continue };
            let mut paths: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("desktop"))
                .collect();
            paths.sort();
            for path in paths {
                let id = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if id.is_empty() || seen_ids.contains(&id) {
                    continue;
                }
                seen_ids.push(id);
                let Ok(bytes) = fs::read(&path) else { continue };
                let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
                let text = String::from_utf8_lossy(bytes);
                let mut name = String::new();
                let mut exec = String::new();
                let mut hidden = false;
                let mut in_entry = false;
                for line in text.lines() {
                    let line = line.trim();
                    if line.starts_with('[') {
                        in_entry = line.eq_ignore_ascii_case("[Desktop Entry]");
                        continue;
                    }
                    if !in_entry {
                        continue;
                    }
                    if let Some(v) = line.strip_prefix("Name=") {
                        if name.is_empty() {
                            name = v.trim().to_string();
                        }
                    } else if let Some(v) = line.strip_prefix("Exec=") {
                        if exec.is_empty() {
                            exec = v.trim().to_string();
                        }
                    } else if line.eq_ignore_ascii_case("Hidden=true")
                        || line.eq_ignore_ascii_case("NoDisplay=true")
                    {
                        hidden = true;
                    }
                }
                if hidden || name.is_empty() || exec.is_empty() {
                    continue;
                }
                let source = if dir.contains("flatpak") || exec.contains("flatpak") {
                    "Flatpak"
                } else {
                    "APT / desktop"
                };
                rows.push(AppRow {
                    name,
                    exec,
                    source: source.to_string(),
                    path: path.to_string_lossy().into_owned(),
                });
            }
        }
        rows.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        self.app_count = rows.len();
        self.apps = rows;
    }

    /// Effective XCursor theme name: the selected theme, or a generated
    /// recolored copy when a cursor colour other than "default" is selected.
    fn effective_cursor_theme(&self) -> String {
        ensure_cursor_theme(&self.cursor_theme, &self.cursor_color)
    }

    fn write_gtk_settings(&self, cursor_theme: &str) {
        let dark_flag = if self.theme_mode == "light" { "0" } else { "1" };
        let gtk_ini = format!(
            "[Settings]\ngtk-theme-name={}\ngtk-icon-theme-name={}\ngtk-cursor-theme-name={}\ngtk-cursor-theme-size={}\ngtk-application-prefer-dark-theme={}\ngtk-font-name=DejaVu Sans 10\n",
            self.gtk_theme, self.icon_theme, cursor_theme, self.cursor_size, dark_flag
        );
        for de in ["gtk-3.0", "gtk-4.0"] {
            let _ = write_file(
                &format!("{}/.config/{de}/settings.ini", home_dir().display()),
                &gtk_ini,
            );
        }
    }

    fn write_labwc_env(&self, cursor_theme: &str) {
        // Preserve unrelated variables already in the file; only replace the
        // keys Infinity manages (incl. GTK_THEME coupled to the GTK theme).
        let env_path = format!("{}/.config/labwc/environment", home_dir().display());
        let managed = ["XKB_DEFAULT_LAYOUT", "XCURSOR_SIZE", "XCURSOR_THEME", "GTK_THEME"];
        let mut lines: Vec<String> = fs::read_to_string(&env_path)
            .unwrap_or_default()
            .lines()
            .filter(|l| !managed.iter().any(|k| l.starts_with(&format!("{k}="))))
            .map(|l| l.to_string())
            .collect();
        lines.push(format!("XKB_DEFAULT_LAYOUT={}", self.layout));
        lines.push(format!("XCURSOR_SIZE={}", self.cursor_size));
        lines.push(format!("XCURSOR_THEME={cursor_theme}"));
        lines.push(format!("GTK_THEME={}", self.gtk_theme));
        let _ = write_file(&env_path, &format!("{}\n", lines.join("\n")));
    }

    /// Replace the <libinput> block in the generated labwc rc.xml (root
    /// element <labwc_config>), so natural scroll and tap-to-click apply live.
    fn apply_libinput_settings(&self) {
        let rc_path = format!("{}/.config/labwc/rc.xml", home_dir().display());
        if let Ok(rc_text) = fs::read_to_string(&rc_path) {
            if rc_text.contains("</labwc_config>") || rc_text.contains("</openbox_config>") {
                let _ = write_file(
                    &rc_path,
                    &update_libinput(&rc_text, self.natural_scroll, self.tap_click),
                );
            }
        }
    }

    /// Apply tiling gap and workspace count settings to labwc rc.xml and
    /// reconfigure labwc live.
    fn apply_window_management(&mut self) {
        self.wm_gap_px = self.wm_gap_px.clamp(0, 24);
        self.wm_workspace_count = self.wm_workspace_count.clamp(2, 4);
        let rc_path = format!("{}/.config/labwc/rc.xml", home_dir().display());
        if let Ok(rc_text) = fs::read_to_string(&rc_path) {
            if rc_text.contains("</labwc_config>") {
                let updated = update_window_management(
                    &rc_text,
                    self.wm_tiling_gaps,
                    self.wm_gap_px,
                    self.wm_workspaces,
                    self.wm_workspace_count,
                );
                let _ = write_file(&rc_path, &updated);
            }
        }
        let _ = Command::new("labwc").arg("--reconfigure").output();
        self.save_config();
        self.status = "Applied window management settings".to_string();
    }

    /// Apply cursor theme, size, colour, natural scrolling and tap-to-click to
    /// labwc/XCursor (environment + rc.xml), GTK 3/4 settings and gsettings.
    fn apply_pointer_settings(&mut self) {
        if !CURSOR_THEMES.contains(&self.cursor_theme.as_str()) {
            self.cursor_theme = "Adwaita".to_string();
        }
        if self.cursor_color != "default" && cursor_rgb(&self.cursor_color).is_none() {
            self.cursor_color = "default".to_string();
        }
        self.cursor_size = self.cursor_size.clamp(16, 64);
        let cursor_theme = self.effective_cursor_theme();
        self.write_gtk_settings(&cursor_theme);
        self.write_labwc_env(&cursor_theme);
        let _ = Command::new("gsettings")
            .args([
                "set",
                "org.gnome.desktop.interface",
                "cursor-theme",
                cursor_theme.as_str(),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let size = self.cursor_size.to_string();
        let _ = Command::new("gsettings")
            .args([
                "set",
                "org.gnome.desktop.interface",
                "cursor-size",
                &size,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        self.apply_libinput_settings();
        let _ = Command::new("labwc").arg("--reconfigure").status();
        self.save_config();
        self.status = format!(
            "Pointer theme '{}', {} px, {} colour applied",
            self.cursor_theme, self.cursor_size, self.cursor_color
        );
    }

    /// Push the selected GTK theme, icon pack, cursor, colour mode, accent and
    /// window theme to every layer at once: GTK 3/4 apps, GVfs settings,
    /// labwc window decorations/menus and the Infinity shell (through
    /// settings.conf). No restart or manual reload is needed.
    fn apply_theme_system(&mut self) {
        let accent = accent_hex(&self.accent);
        let light = self.theme_mode == "light";
        // A custom cursor colour uses a generated Xcursor theme name;
        // "default" returns the plain selected theme name.
        let cursor_theme = self.effective_cursor_theme();
        self.write_gtk_settings(&cursor_theme);
        self.write_labwc_env(&cursor_theme);
        // Window decorations, menus and window switcher follow the accent and
        // dark/light mode. labwc reads themerc-override before the system theme.
        let (title_bg, inactive_bg, text, dim, hover, border) = if light {
            ("#F7F8FC", "#E7EAF2", "#1B2230", "#5A6578", "#DCE3F0", "#C5CEDD")
        } else {
            ("#181B24", "#11141C", "#E6ECF5", "#8A94A8", "#2A3044", "#242A3A")
        };
        let menus_light = match self.component_themes.get("theme_menus").map(|s| s.as_str()) {
            Some("light") => true,
            Some("dark") => false,
            _ => light,
        };
        let (menu_bg, menu_text, menu_hover, menu_border) = if menus_light {
            ("#F7F8FC", "#1B2230", "#DCE3F0", "#C5CEDD")
        } else {
            ("#181B24", "#E6ECF5", "#2A3044", "#242A3A")
        };
        let themerc = format!(
            "border.width: 2\nwindow.active.border.color: {accent}\nwindow.inactive.border.color: {border}\nwindow.active.indicator.toggled-keybind.color: {accent}\nwindow.*.title.bg: Solid\nwindow.active.title.bg.color: {title_bg}\nwindow.inactive.title.bg.color: {inactive_bg}\nwindow.active.label.text.color: {text}\nwindow.inactive.label.text.color: {dim}\nwindow.label.text.justify: center\nwindow.button.width: 28\nwindow.button.height: 28\nwindow.button.spacing: 2\nwindow.button.hover.bg.color: {hover}\nwindow.button.hover.bg.corner-radius: 6\nwindow.active.button.unpressed.image.color: {text}\nwindow.inactive.button.unpressed.image.color: {dim}\nmenu.border.width: 1\nmenu.border.color: {menu_border}\nmenu.items.bg.color: {menu_bg}\nmenu.items.text.color: {menu_text}\nmenu.items.active.bg.color: {menu_hover}\nmenu.items.active.text.color: {menu_text}\nmenu.title.bg.color: {menu_bg}\nmenu.title.text.color: {menu_text}\nmenu.separator.color: {menu_border}\nosd.bg.color: {title_bg}E6\nosd.border.color: {accent}\nosd.border.width: 2\nosd.label.text.color: {text}\nosd.window-switcher.style-classic.width: 520\nosd.window-switcher.style-classic.item.active.bg.color: {hover}\nosd.window-switcher.style-classic.item.active.border.color: {accent}\nwindow.active.shadow.size: 48\nwindow.inactive.shadow.size: 32\nwindow.active.shadow.color: #0B1226AA\nwindow.inactive.shadow.color: #00000066\nosd.workspace-switcher.boxes.width: 18\nosd.workspace-switcher.boxes.height: 18\nosd.workspace-switcher.boxes.border.width: 2\nosd.workspace-switcher.boxes.bg.color: {hover}\nosd.workspace-switcher.boxes.active.bg.color: {accent}\nsnapping.overlay.region.border.width: 2\nsnapping.overlay.edge.border.width: 2\nsnapping.overlay.region.border.color: {accent}\nsnapping.overlay.edge.border.color: {accent}\nsnapping.overlay.region.bg.color: {accent}33\nsnapping.overlay.edge.bg.color: {accent}33\n"
        );
        let cfg_dir = format!("{}/.config/labwc", home_dir().display());
        let _ = write_file(&format!("{cfg_dir}/themerc-override"), &themerc);
        let theme_dir = format!(
            "{}/.local/share/themes/Infinity/labwc",
            home_dir().display()
        );
        let _ = write_file(&format!("{theme_dir}/themerc"), &themerc);
        // GTK-based apps (GNOME Software, File Manager, Notepad, Brave) read
        // these live through the XSettings/GVfs settings daemon when present.
        let gtk_theme = self.gtk_theme.clone();
        let icon_theme = self.icon_theme.clone();
        // libadwaita apps (GNOME Software) follow org.gnome.desktop.interface
        // color-scheme, not the GTK settings.ini dark flag.
        let scheme = if light { "default" } else { "prefer-dark" };
        let size = self.cursor_size.to_string();
        // Run gsettings with argv, never through a shell: theme names come
        // from settings.conf, so interpolating them into `sh -c` would let a
        // crafted config file execute commands when Apply is clicked.
        let mut gsettings_failures: Vec<String> = Vec::new();
        for (key, value) in [
            ("gtk-theme", gtk_theme.as_str()),
            ("icon-theme", icon_theme.as_str()),
            ("cursor-theme", cursor_theme.as_str()),
            ("color-scheme", scheme),
            ("cursor-size", size.as_str()),
        ] {
            match Command::new("gsettings")
                .args(["set", "org.gnome.desktop.interface", key, value])
                .output()
            {
                Ok(out) if out.status.success() => {}
                Ok(out) => {
                    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    eprintln!("infinity-settings: gsettings set {key} failed: {err}");
                    gsettings_failures.push(key.to_string());
                }
                Err(e) => {
                    eprintln!("infinity-settings: cannot run gsettings for {key}: {e}");
                    gsettings_failures.push(key.to_string());
                }
            }
        }
        let _ = Command::new("labwc").arg("--reconfigure").status();
        self.save_config();
        self.status = if gsettings_failures.is_empty() {
            format!(
                "Theme '{}', icons '{}', cursor '{}' and {} mode applied to the desktop and apps",
                self.gtk_theme, self.icon_theme, self.cursor_theme, self.theme_mode
            )
        } else {
            format!(
                "Theme applied locally, but gsettings failed for {} (GTK apps may not follow); see log",
                gsettings_failures.join(", ")
            )
        };
    }

    fn apply_timezone(&mut self) {
        // The combo box only offers TIMEZONES, but the value can also come
        // from settings.conf; never let it walk out of /usr/share/zoneinfo
        // into a privileged symlink onto /etc/localtime.
        if !TIMEZONES.contains(&self.timezone.as_str()) {
            self.status = format!("Unknown timezone: {}", self.timezone);
            return;
        }
        let zone = format!("/usr/share/zoneinfo/{}", self.timezone);
        if !std::path::Path::new(&zone).is_file() {
            self.status = format!("Timezone file not found: {zone}");
            return;
        }
        let _ = fs::remove_file("/etc/localtime");
        let mut linked = std::os::unix::fs::symlink(&zone, "/etc/localtime").is_ok();
        if !linked {
            linked = Command::new("/usr/bin/sudo")
                .args(["-n", "ln", "-sf", zone.as_str(), "/etc/localtime"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
        }
        if linked {
            let _ = write_system_file("/etc/timezone", &format!("{}\n", self.timezone));
            if let Ok(tz) = std::ffi::CString::new(self.timezone.as_str()) {
                unsafe {
                    libc::setenv(b"TZ\0".as_ptr() as *const i8, tz.as_ptr(), 1);
                    tzset();
                }
            }
            self.save_config();
            self.status = format!("Timezone set to {}", self.timezone);
        } else {
            self.status = "Could not set timezone (needs root or passwordless sudo)".to_string();
        }
    }

    fn apply_keyboard(&mut self) {
        let cursor_theme = self.effective_cursor_theme();
        self.write_labwc_env(&cursor_theme);
        let _ = write_system_file(
            "/etc/default/keyboard",
            &format!(
                "XKBMODEL=\"pc105\"\nXKBLAYOUT=\"{}\"\nXKBVARIANT=\"\"\nXKBOPTIONS=\"\"\n",
                self.layout
            ),
        );
        // rc.xml is generated from the labwc template, so its root element is
        // <labwc_config> (the old </openbox_config> check never matched).
        self.apply_libinput_settings();
        let _ = Command::new("labwc").arg("--reconfigure").status();
        self.save_config();
        self.status = format!(
            "Keyboard layout '{}' saved. New windows use it now; restart the session for all windows.",
            self.layout
        );
    }

    fn apply_hostname(&mut self) {
        let name: String = self
            .hostname
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        if name.is_empty() {
            self.status = "Hostname cannot be empty".to_string();
            return;
        }
        self.hostname = name.clone();
        let _ = write_system_file("/etc/hostname", &format!("{name}\n"));
        let _ = write_system_file("/proc/sys/kernel/hostname", &format!("{name}\n"));
        let _ = Command::new("/usr/bin/sudo").args(["-n", "hostname", name.as_str()]).status();
        let hosts = format!("127.0.0.1 localhost\n127.0.1.1 {name}\n::1 localhost ip6-localhost ip6-loopback\n");
        let _ = write_system_file("/etc/hosts", &hosts);
        self.status = format!("Computer name set to {name}");
    }

    fn run_account_helper(mode: &str, input: Vec<u8>) -> String {
        let child_res = Command::new("/usr/bin/pkexec")
            .args(["/usr/bin/infinity-account-helper", mode])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match child_res {
            Ok(c) => c,
            Err(_) => {
                return "ERR:System authorization (pkexec) is not available on this system"
                    .to_string();
            }
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&input);
        }
        let output = match child.wait_with_output() {
            Ok(o) => o,
            Err(_) => return "ERR:Could not complete the change".to_string(),
        };
        if output.status.success() {
            return "OK".to_string();
        }
        if matches!(output.status.code(), Some(126) | Some(127)) {
            return "ERR:Authorization was cancelled".to_string();
        }
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("ERR_OLD_PASSWORD") {
            "ERR:Current password is incorrect".to_string()
        } else if stderr.contains("ERR_LOCKED") {
            "ERR:This account is locked; an administrator must unlock it first".to_string()
        } else if stderr.contains("ERR_INVALID") {
            "ERR:The new value was rejected as invalid".to_string()
        } else if stderr.contains("ERR_NOT_AUTHORIZED") {
            "ERR:Not authorized for this account".to_string()
        } else {
            "ERR:Could not complete the change".to_string()
        }
    }

    fn submit_password_change(&mut self) {
        if self.account_busy {
            return;
        }
        if let Err(msg) = validate_new_password(&self.pw_new) {
            self.status = msg.to_string();
            return;
        }
        if self.pw_new != self.pw_confirm {
            self.status = "New passwords do not match".to_string();
            return;
        }
        if self.pw_is_set && self.pw_old.is_empty() {
            self.status = "Enter your current password".to_string();
            return;
        }
        if self.pw_is_set && self.pw_new == self.pw_old {
            self.status = "New password must differ from current password".to_string();
            return;
        }
        let old = std::mem::take(&mut self.pw_old);
        let new = std::mem::take(&mut self.pw_new);
        self.pw_confirm.clear();
        let mut input = Vec::with_capacity(old.len() + 1 + new.len());
        input.extend_from_slice(old.as_bytes());
        input.push(0);
        input.extend_from_slice(new.as_bytes());
        self.account_busy = true;
        self.status = "Waiting for system authorization…".to_string();
        self.account_rx = Some(run_background(move || {
            let res = Self::run_account_helper("change-password", input);
            format!("PW:{res}")
        }));
    }

    fn save_display_name(&mut self) {
        if self.account_busy {
            return;
        }
        let clean = match sanitize_display_name(&self.display_name_edit) {
            Some(name) => name,
            None => {
                self.status = "Enter a display name (1-64 characters, no : or ,)".to_string();
                return;
            }
        };
        self.display_name_edit = clean.clone();
        let mut cfg = read_config();
        cfg.insert("display_name".to_string(), clean.clone());
        if let Err(e) = write_config(&cfg) {
            self.status = format!("Could not save display name: {e}");
            return;
        }
        self.config = cfg;
        self.account_busy = true;
        self.status = "Waiting for system authorization…".to_string();
        let name_bytes = clean.into_bytes();
        self.account_rx = Some(run_background(move || {
            let res = Self::run_account_helper("set-display-name", name_bytes);
            format!("NAME:{res}")
        }));
    }

    fn poll_account(&mut self) {
        if let Some(rx) = &self.account_rx {
            if let Ok(msg) = rx.try_recv() {
                self.account_rx = None;
                self.account_busy = false;
                if msg == "PW:OK" {
                    self.pw_is_set = true;
                    self.status =
                        "Password changed. Use it for lock screen, login and sudo.".to_string();
                } else if let Some(err) = msg.strip_prefix("PW:ERR:") {
                    self.status = err.to_string();
                } else if msg == "NAME:OK" {
                    self.status = "Display name saved".to_string();
                } else if let Some(err) = msg.strip_prefix("NAME:ERR:") {
                    self.status =
                        format!("Display name saved in Infinity; system name not updated: {err}");
                }
            }
        }
    }

    fn expand_tilde(path: &Path) -> PathBuf {
        let s = path.to_string_lossy();
        if s == "~" {
            return home_dir();
        }
        if let Some(rest) = s.strip_prefix("~/") {
            return home_dir().join(rest);
        }
        path.to_path_buf()
    }

    fn install_avatar(&mut self, src: &Path) {
        let expanded = Self::expand_tilde(src);
        let ext = expanded
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if !matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
            self.status = "Choose a PNG or JPEG image".to_string();
            return;
        }
        let meta = match fs::metadata(&expanded) {
            Ok(m) => m,
            Err(e) => {
                self.status = format!("Could not read image file: {e}");
                return;
            }
        };
        if !meta.is_file() {
            self.status = "Selected path is not a file".to_string();
            return;
        }
        if meta.len() == 0 || meta.len() > 10 * 1024 * 1024 {
            self.status = "Image file must be between 1 byte and 10 MB".to_string();
            return;
        }
        let bytes = match fs::read(&expanded) {
            Ok(b) => b,
            Err(e) => {
                self.status = format!("Could not read image file: {e}");
                return;
            }
        };
        let kind = match avatar_image_kind(&bytes) {
            Some(k) => k,
            None => {
                self.status = "That file is not a PNG or JPEG image".to_string();
                return;
            }
        };
        let ext_matches = match kind {
            "png" => ext == "png",
            "jpg" => ext == "jpg" || ext == "jpeg",
            _ => false,
        };
        if !ext_matches {
            self.status = "That file is not a PNG or JPEG image".to_string();
            return;
        }

        let home = home_dir();
        let tmp_path = home.join(format!(".face.tmp-{}", std::process::id()));
        let face_path = home.join(".face");
        let icon_path = home.join(".face.icon");

        if let Err(e) = fs::write(&tmp_path, &bytes) {
            self.status = format!("Could not write profile picture: {e}");
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(e) = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o644)) {
                let _ = fs::remove_file(&tmp_path);
                self.status = format!("Could not set permissions on profile picture: {e}");
                return;
            }
        }
        if let Err(e) = fs::rename(&tmp_path, &face_path) {
            let _ = fs::remove_file(&tmp_path);
            self.status = format!("Could not install profile picture: {e}");
            return;
        }

        let cfg_dir = config_dir();
        if let Err(e) = fs::create_dir_all(&cfg_dir) {
            self.status = format!("Could not create config directory: {e}");
            return;
        }
        let _ = fs::remove_file(cfg_dir.join("avatar.png"));
        let _ = fs::remove_file(cfg_dir.join("avatar.jpg"));
        let cfg_avatar_path = cfg_dir.join(format!("avatar.{kind}"));
        if let Err(e) = fs::write(&cfg_avatar_path, &bytes) {
            self.status = format!("Could not save profile picture copy: {e}");
            return;
        }
        if let Err(e) = fs::write(&icon_path, &bytes) {
            self.status = format!("Could not write profile icon: {e}");
            return;
        }

        let mut cfg = read_config();
        let face_str = face_path.to_string_lossy().into_owned();
        cfg.insert("avatar".to_string(), face_str);
        if let Err(e) = write_config(&cfg) {
            self.status = format!("Could not save profile picture setting: {e}");
            return;
        }
        self.config = cfg;
        self.avatar_path_edit = face_path.to_string_lossy().into_owned();
        self.avatar_tex = None;
        self.status =
            "Profile picture updated — lock screen, login and Start will use it".to_string();
    }

    fn remove_avatar(&mut self) {
        let home = home_dir();
        let _ = fs::remove_file(home.join(".face"));
        let _ = fs::remove_file(home.join(".face.icon"));
        let cfg_dir = config_dir();
        let _ = fs::remove_file(cfg_dir.join("avatar.png"));
        let _ = fs::remove_file(cfg_dir.join("avatar.jpg"));

        let mut cfg = read_config();
        cfg.remove("avatar");
        let _ = write_config(&cfg);
        self.config = cfg;
        self.avatar_path_edit.clear();
        self.avatar_tex = None;
        self.status = "Profile picture removed".to_string();
    }

    fn avatar_texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        let identity = user_identity();
        let path = identity.avatar_path?;
        let meta = fs::metadata(&path).ok()?;
        if !meta.is_file() || meta.len() == 0 || meta.len() > 10 * 1024 * 1024 {
            return None;
        }
        let mtime_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let key = format!("{}:{}:{}", path.display(), meta.len(), mtime_secs);
        if let Some((cached_key, tex)) = &self.avatar_tex {
            if cached_key == &key {
                return Some(tex.clone());
            }
        }
        let bytes = fs::read(&path).ok()?;
        let img = image::load_from_memory(&bytes).ok()?;
        if img.width() > 8192 || img.height() > 8192 {
            return None;
        }
        let side = img.width().min(img.height());
        let x = (img.width() - side) / 2;
        let y = (img.height() - side) / 2;
        let cropped = img.crop_imm(x, y, side, side);
        let resized = cropped.resize_exact(144, 144, image::imageops::FilterType::Triangle);
        let mut rgba = resized.to_rgba8();

        let radius = 72.0_f32;
        let center = 71.5_f32;
        for py in 0..144_u32 {
            for px in 0..144_u32 {
                let dx = px as f32 - center;
                let dy = py as f32 - center;
                let dist = (dx * dx + dy * dy).sqrt();
                let pixel = rgba.get_pixel_mut(px, py);
                let orig_a = pixel[3] as f32;
                if dist > radius {
                    pixel[3] = 0;
                } else if dist > radius - 1.0 {
                    let factor = (radius - dist).clamp(0.0, 1.0);
                    pixel[3] = (orig_a * factor).round() as u8;
                }
            }
        }

        let color_image = egui::ColorImage::from_rgba_unmultiplied([144, 144], rgba.as_raw());
        let handle = ctx.load_texture("infinity-avatar", color_image, egui::TextureOptions::LINEAR);
        self.avatar_tex = Some((key, handle.clone()));
        Some(handle)
    }

    fn start_job<F>(&mut self, message: &str, job: F)
    where
        F: FnOnce() -> String + Send + 'static,
    {
        if self.busy {
            return;
        }
        self.busy = true;
        self.job_log = message.to_string();
        self.job_rx = Some(run_background(job));
    }

    fn start_wallpaper_apply(&mut self, raw: String) {
        self.status = "Applying wallpaper…".to_string();
        // run_background returns Receiver<String>: encode Ok/Err in-band.
        self.wallpaper_rx = Some(run_background(move || {
            match apply_wallpaper_file(&raw) {
                Ok(v) => format!("OK:{v}"),
                Err(e) => format!("ERR:{e}"),
            }
        }));
    }

    fn poll_wallpaper(&mut self) {
        if let Some(rx) = &self.wallpaper_rx {
            if let Ok(result) = rx.try_recv() {
                self.wallpaper_rx = None;
                if let Some(v) = result.strip_prefix("OK:") {
                    self.wallpaper = v.to_string();
                    self.config = read_config();
                    self.status =
                        "Wallpaper applied — desktop updates within a second".to_string();
                } else if let Some(e) = result.strip_prefix("ERR:") {
                    self.status = e.to_string();
                }
            }
        }
    }

    fn poll_job(&mut self) {
        if let Some(rx) = &self.job_rx {
            if let Ok(result) = rx.try_recv() {
                self.job_log = result;
                self.job_rx = None;
                self.busy = false;
                self.refresh_network();
                self.refresh_firewall();
                self.refresh_devices();
            }
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(10.0);
        let compact = self.sidebar_compact;
        ui.horizontal(|ui| {
            let (logo_rect, _) =
                ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::hover());
            paint_badge(ui.painter(), logo_rect, BadgeIcon::System);
            if !compact {
                ui.label(RichText::new("Settings").size(20.0).strong().color(palette().text));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (btn, resp) =
                    ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::click());
                let p = ui.painter();
                if resp.hovered() {
                    p.rect_filled(btn, Rounding::same(6.0), palette().hover);
                }
                let c = btn.center();
                let color = if resp.hovered() { palette().text } else { palette().text_dim };
                let dir = if compact { 1.0 } else { -1.0 };
                let st = Stroke::new(1.6, color);
                p.line_segment(
                    [
                        c + egui::vec2(-2.5 * dir, -4.5),
                        c + egui::vec2(2.5 * dir, 0.0),
                    ],
                    st,
                );
                p.line_segment(
                    [
                        c + egui::vec2(2.5 * dir, 0.0),
                        c + egui::vec2(-2.5 * dir, 4.5),
                    ],
                    st,
                );
                let tip = if compact {
                    "Expand sidebar"
                } else {
                    "Collapse sidebar"
                };
                if resp.on_hover_text(tip).clicked() {
                    self.sidebar_compact = !self.sidebar_compact;
                    let _ = set_config(
                        "settings_sidebar_compact",
                        if self.sidebar_compact { "true" } else { "false" },
                    );
                }
            });
        });
        ui.add_space(14.0);
        let list_h = (ui.available_height() - 30.0).max(80.0);
        egui::ScrollArea::vertical()
            .id_salt("settings-sidebar-scroll")
            .max_height(list_h)
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
            .show(ui, |ui| {
                for section in Section::ALL {
                    let selected = self.section == *section;
                    let width = ui.available_width();
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(width, 40.0), egui::Sense::click());
                    let p = ui.painter();
                    if selected {
                        p.rect_filled(
                            rect,
                            Rounding::same(8.0),
                            if palette().light {
                                Color32::from_rgb(0xDC, 0xE3, 0xF0)
                            } else {
                                Color32::from_rgb(0x2A, 0x36, 0x52)
                            },
                        );
                        p.rect_filled(
                            egui::Rect::from_min_size(
                                egui::pos2(rect.left(), rect.top() + 8.0),
                                egui::vec2(3.0, rect.height() - 16.0),
                            ),
                            Rounding::same(1.5),
                            ACCENT,
                        );
                    } else if resp.hovered() {
                        p.rect_filled(
                            rect,
                            Rounding::same(8.0),
                            if palette().light {
                                Color32::from_black_alpha(10)
                            } else {
                                Color32::from_white_alpha(10)
                            },
                        );
                    }
                    let badge_rect = if compact {
                        egui::Rect::from_center_size(rect.center(), egui::vec2(26.0, 26.0))
                    } else {
                        egui::Rect::from_center_size(
                            egui::pos2(rect.left() + 25.0, rect.center().y),
                            egui::vec2(26.0, 26.0),
                        )
                    };
                    paint_badge(p, badge_rect, section.badge());
                    if !compact {
                        p.text(
                            egui::pos2(rect.left() + 46.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            section.label(),
                            egui::FontId::proportional(13.5),
                            palette().text,
                        );
                    }
                    if resp.on_hover_text(section.label()).clicked() {
                        self.section = *section;
                        self.status.clear();
                    }
                }
            });
        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            ui.add_space(8.0);
            if !compact {
                ui.label(
                    RichText::new("Infinity Linux · Ubuntu 26.04 LTS base")
                        .size(10.5)
                        .color(palette().text_dim),
                );
            }
        });
    }

    /// Create ~/.config/infinity-desktop/paths.txt if needed and open it
    /// in Infinity Notepad so the user can add/remove PATH folders.
    fn open_paths_editor(&mut self) {
        let home = std::env::var("HOME").unwrap_or_default();
        if home.is_empty() {
            self.status = "HOME is not set; cannot open the PATH file".to_string();
            return;
        }
        let dir = std::path::PathBuf::from(&home).join(".config/infinity-desktop");
        if let Err(e) = fs::create_dir_all(&dir) {
            self.status = format!("Could not create {}: {e}", dir.display());
            return;
        }
        let file = dir.join("paths.txt");
        if !file.exists() {
            let template = format!(
                "# Infinity Linux user PATH\n\
                 # One absolute folder per line, for example:\n\
                 # {home}/.local/bin\n\
                 # Blank lines and lines starting with # are ignored.\n\
                 # Entries are added after the system folders at sign-in.\n\n\
                 {home}/.local/bin\n"
            );
            if let Err(e) = fs::write(&file, template) {
                self.status = format!("Could not create {}: {e}", file.display());
                return;
            }
        }
        match Command::new("infinity-notepad").arg(&file).spawn() {
            Ok(_) => {
                self.status = format!(
                    "Opened {} in Infinity Notepad; changes apply at next sign-in",
                    file.display()
                );
            }
            Err(e) => {
                self.status = format!("Could not start Infinity Notepad: {e}");
            }
        }
    }

    fn load_path_entries(&mut self) {
        self.path_entries.clear();
        let home = home_dir();
        if let Ok(text) = fs::read_to_string(paths_file()) {
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                match normalize_path_entry(line, &home) {
                    Ok(norm) => {
                        if !self.path_entries.iter().any(|existing| existing == &norm) {
                            self.path_entries.push(norm);
                        }
                    }
                    Err(_) => {
                        if !self.path_entries.iter().any(|existing| existing == line) {
                            self.path_entries.push(line.to_string());
                        }
                    }
                }
            }
        }
        self.path_dirty = false;
        self.path_loaded = true;
        // Resolve once, not per frame (repaint timer is 750 ms).
        self.path_ffmpeg = match resolve_in_path("ffmpeg") {
            Some(found) => {
                let version = cmd_output("ffmpeg", &["-version"]);
                let first = version.lines().next().unwrap_or("").trim().to_string();
                format!("{}  ({first})", found.display())
            }
            None => "not found in PATH".to_string(),
        };
    }

    fn save_path_entries(&mut self) {
        let file = paths_file();
        if file
            .symlink_metadata()
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            self.status = "paths.txt is a symbolic link; refusing to write through it".into();
            return;
        }
        // Normalize and validate all, dedupe keeping first occurrence (list order = priority).
        let home = home_dir();
        let mut clean: Vec<String> = Vec::new();
        for entry in &self.path_entries {
            let norm = match normalize_path_entry(entry, &home) {
                Ok(n) => n,
                Err(reason) => {
                    self.status = format!("Not saved: {entry}: {reason}");
                    return;
                }
            };
            if clean.iter().any(|existing| existing == &norm) {
                continue;
            }
            if let Err(reason) = validate_path_entry(&norm, &clean) {
                self.status = format!("Not saved: {entry}: {reason}");
                return;
            }
            clean.push(norm);
        }
        if let Err(e) = fs::create_dir_all(config_dir()) {
            self.status = format!("Could not create {}: {e}", config_dir().display());
            return;
        }
        let mut text = String::from(
            "# Infinity Linux user PATH\n\
             # Settings accepts ~/bin, @bin, relative-to-home, and absolute paths,\n\
             # and stores normalized absolute folders (one per line). Blank lines and\n\
             # # comments are ignored. Entries are appended after the system folders\n\
             # at sign-in, so system tools such as ffmpeg keep priority.\n",
        );
        for entry in &clean {
            text.push_str(entry);
            text.push('\n');
        }
        let tmp = config_dir().join(format!(".paths.txt.{}.tmp", std::process::id()));
        let result = fs::write(&tmp, &text).and_then(|()| fs::rename(&tmp, &file));
        if let Err(e) = result {
            let _ = fs::remove_file(&tmp);
            self.status = format!("Could not save {}: {e}", file.display());
            return;
        }
        self.path_entries = clean;
        self.path_dirty = false;
        // Children launched from Settings inherit the new folders immediately;
        // the running session itself cannot be changed from here.
        let current = std::env::var("PATH").unwrap_or_default();
        let mut parts: Vec<String> = current
            .split(':')
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect();
        for entry in &self.path_entries {
            if let Ok(norm) = normalize_path_entry(entry, &home) {
                if std::path::Path::new(&norm).is_dir() && !parts.contains(&norm) {
                    parts.push(norm);
                }
            }
        }
        std::env::set_var("PATH", parts.join(":"));
        self.status = "PATH saved. Applies at next sign-in and in new login shells; \
                       already-running apps keep their current PATH."
            .into();
    }

    fn draw_path_environment(&mut self, ui: &mut egui::Ui) {
        if !self.path_loaded {
            self.load_path_entries();
        }
        section_title(ui, "PATH / Environment", "Folders searched for programs");
        card(ui, "How it works", |ui| {
            ui.label(
                "System folders are searched first (/usr/local/bin, /usr/bin, /bin, \
                 /usr/sbin, /sbin), then your folders below in list order. Your \
                 folders can add programs but cannot shadow system tools, so \
                 ffmpeg always resolves to the system copy. ~/bin, @bin, \
                 relative-to-home, and absolute forms are accepted and saved as \
                 absolute paths in ~/.config/infinity-desktop/paths.txt; a \
                 not-yet-existing folder is warned about, not rejected. \
                 Applies at next sign-in and in new login shells.",
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("ffmpeg:").strong());
                ui.label(RichText::new(&self.path_ffmpeg).monospace());
            });
        });

        enum PathAction {
            Up(usize),
            Down(usize),
            Remove(usize),
        }
        let mut action: Option<PathAction> = None;
        let entries = self.path_entries.clone();
        card(ui, "Your folders", |ui| {
            if entries.is_empty() {
                ui.weak("No user folders yet. Add one below, for example ~/.local/bin.");
            }
            for (i, entry) in entries.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{}.", i + 1)).color(palette().text_dim));
                    ui.label(RichText::new(entry).monospace());
                    if let Some(warning) = path_entry_warning(entry) {
                        ui.label(RichText::new(warning).color(ACCENT_AMBER).size(11.5));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Remove").clicked() {
                            action = Some(PathAction::Remove(i));
                        }
                        if ui
                            .add_enabled(i + 1 < entries.len(), egui::Button::new("Down"))
                            .clicked()
                        {
                            action = Some(PathAction::Down(i));
                        }
                        if ui.add_enabled(i > 0, egui::Button::new("Up")).clicked() {
                            action = Some(PathAction::Up(i));
                        }
                    });
                });
            }
        });
        match action {
            Some(PathAction::Up(i)) => {
                self.path_entries.swap(i, i - 1);
                self.path_dirty = true;
            }
            Some(PathAction::Down(i)) => {
                self.path_entries.swap(i, i + 1);
                self.path_dirty = true;
            }
            Some(PathAction::Remove(i)) => {
                self.path_entries.remove(i);
                self.path_dirty = true;
            }
            None => {}
        }

        let mut add_clicked = false;
        card(ui, "Add a folder", |ui| {
            ui.horizontal(|ui| {
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.path_new)
                        .desired_width(380.0)
                        .hint_text("~/bin, @bin, bin or /opt/bin"),
                );
                if primary_button(ui, "Add", true)
                    || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                {
                    add_clicked = true;
                }
            });
        });
        if add_clicked {
            let home = home_dir();
            match normalize_path_entry(&self.path_new, &home) {
                Ok(normalized) => {
                    let existing: Vec<String> = self
                        .path_entries
                        .iter()
                        .map(|e| normalize_path_entry(e, &home).unwrap_or_else(|_| e.clone()))
                        .collect();
                    match validate_path_entry(&normalized, &existing) {
                        Ok(()) => {
                            self.path_entries.push(normalized.clone());
                            self.path_new.clear();
                            self.path_dirty = true;
                            if !Path::new(&normalized).is_dir() {
                                self.status = format!(
                                    "Warning: {normalized} does not exist yet and will be skipped until it does"
                                );
                            } else {
                                self.status.clear();
                            }
                        }
                        Err(reason) => self.status = reason,
                    }
                }
                Err(reason) => self.status = reason,
            }
        }

        ui.horizontal(|ui| {
            if primary_button(ui, "Save & Apply", self.path_dirty) {
                self.save_path_entries();
            }
            if ui.button("Reload").clicked() {
                self.load_path_entries();
                self.status = "Reloaded from paths.txt".into();
            }
            if ui.button("Restore defaults").clicked() {
                self.path_entries = vec![home_dir().join(".local/bin").display().to_string()];
                self.path_dirty = true;
            }
            if ui.button("Open in Infinity Notepad").clicked() {
                if self.path_dirty {
                    self.status =
                        "Save first, or Reload to discard changes, before editing in Notepad"
                            .into();
                } else {
                    self.open_paths_editor();
                    // Notepad edits land on disk; force a reload next visit.
                    self.path_loaded = false;
                }
            }
        });
        ui.add_space(10.0);

        let home = home_dir();
        let mut seen_effective = std::collections::HashSet::new();
        let valid: Vec<String> = self
            .path_entries
            .iter()
            .filter_map(|e| {
                let norm = normalize_path_entry(e, &home).ok()?;
                validate_path_entry(&norm, &[]).ok()?;
                if !Path::new(&norm).is_dir() {
                    return None;
                }
                if seen_effective.insert(norm.clone()) {
                    Some(norm)
                } else {
                    None
                }
            })
            .collect();
        let effective = SYSTEM_PATH_DIRS
            .iter()
            .copied()
            .chain(valid.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(":");
        card(ui, "Effective PATH at next sign-in", |ui| {
            ui.label(RichText::new(effective).monospace().size(11.5));
            ui.add_space(4.0);
            ui.weak(format!(
                "Current session PATH: {}",
                std::env::var("PATH").unwrap_or_default()
            ));
        });
    }

    fn draw_system(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "System", "Computer name, hardware and power");
        card(ui, "Computer name", |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.hostname)
                        .desired_width(260.0)
                        .hint_text("infinity-os"),
                );
                if primary_button(ui, "Rename", true) {
                    self.apply_hostname();
                }
            });
        });
        // Real memory usage from /proc/meminfo (kB).
        let meminfo = fs::read_to_string("/proc/meminfo").unwrap_or_default();
        let mem_kb = |key: &str| -> f64 {
            meminfo
                .lines()
                .find_map(|l| l.strip_prefix(key))
                .and_then(|v| v.split_whitespace().next())
                .and_then(|n| n.parse::<f64>().ok())
                .unwrap_or(0.0)
        };
        let total_kb = mem_kb("MemTotal:");
        let avail_kb = mem_kb("MemAvailable:");
        let used_kb = (total_kb - avail_kb).max(0.0);
        let mem_ratio = if total_kb > 0.0 {
            (used_kb / total_kb) as f32
        } else {
            0.0
        };
        let mem_text = format!(
            "{:.1} GB used of {:.1} GB",
            used_kb / 1048576.0,
            total_kb / 1048576.0
        );
        // Real CPU name from /proc/cpuinfo.
        let cpu = fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|text| {
                text.lines().find_map(|line| {
                    line.strip_prefix("model name")
                        .map(|v| v.trim_start_matches([':', ' ', '\t']).to_string())
                })
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Unknown processor".to_string());
        // Real root filesystem usage from `df -kP /` (parsed, no shell).
        let df = cmd_output("df", &["-kP", "/"]);
        let df_cols: Vec<&str> = df
            .lines()
            .nth(1)
            .map(|l| l.split_whitespace().collect())
            .unwrap_or_default();
        let (disk_text, disk_ratio) = if df_cols.len() >= 5 {
            let total: f64 = df_cols[1].parse().unwrap_or(0.0);
            let used: f64 = df_cols[2].parse().unwrap_or(0.0);
            let avail: f64 = df_cols[3].parse().unwrap_or(0.0);
            let ratio = if used + avail > 0.0 {
                (used / (used + avail)) as f32
            } else {
                0.0
            };
            (
                format!(
                    "{:.1} GB used of {:.1} GB",
                    used / 1048576.0,
                    total / 1048576.0
                ),
                ratio,
            )
        } else {
            ("Usage unavailable".to_string(), 0.0)
        };
        card(ui, "Device information", |ui| {
            ui.columns(2, |cols| {
                stat_tile(
                    &mut cols[0],
                    BadgeIcon::System,
                    "Operating system",
                    &format!("{OS_VERSION_NAME} ({OS_VERSION_NUMBER})"),
                    None,
                );
                cols[0].add_space(8.0);
                stat_tile(
                    &mut cols[0],
                    BadgeIcon::System,
                    "Kernel",
                    &read_trim("/proc/sys/kernel/osrelease"),
                    None,
                );
                cols[0].add_space(8.0);
                stat_tile(
                    &mut cols[0],
                    BadgeIcon::System,
                    "Memory (RAM)",
                    &mem_text,
                    Some((
                        mem_ratio,
                        if mem_ratio > 0.9 {
                            ACCENT_RED
                        } else {
                            ACCENT_BLUE
                        },
                    )),
                );
                cols[0].add_space(8.0);
                stat_tile(
                    &mut cols[0],
                    BadgeIcon::About,
                    "Session type",
                    "Wayland / labwc + XWayland",
                    None,
                );

                stat_tile(
                    &mut cols[1],
                    BadgeIcon::System,
                    "Base system",
                    &os_pretty_name(),
                    None,
                );
                cols[1].add_space(8.0);
                stat_tile(
                    &mut cols[1],
                    BadgeIcon::System,
                    "Processor (CPU)",
                    &cpu,
                    None,
                );
                cols[1].add_space(8.0);
                stat_tile(
                    &mut cols[1],
                    BadgeIcon::Package,
                    "Disk (/)",
                    &disk_text,
                    Some((
                        disk_ratio,
                        if disk_ratio > 0.9 {
                            ACCENT_RED
                        } else {
                            ACCENT_GREEN
                        },
                    )),
                );
            });
        });
        card(ui, "Power", |ui| {
            ui.horizontal(|ui| {
                if button(ui, "Restart") {
                    if !run_power("reboot") {
                        self.status =
                            "Could not restart (infinity-power helper unavailable)".to_string();
                    }
                }
                if button(ui, "Power off") {
                    if !run_power("poweroff") {
                        self.status =
                            "Could not power off (infinity-power helper unavailable)".to_string();
                    }
                }
                ui.add_space(4.0);
                let (divider, _) =
                    ui.allocate_exact_size(egui::vec2(1.0, 22.0), egui::Sense::hover());
                ui.painter().rect_filled(divider, Rounding::same(0.0), palette().border);
                ui.add_space(4.0);
                if button(ui, "Task Manager") {
                    let _ = Command::new("infinity-task-manager").spawn();
                }
            });
            ui.add_space(2.0);
        });
        ui.add_space(10.0);
        card(ui, "Battery & idle", |ui| {
            let mut changed = false;
            ui.horizontal(|ui| {
                changed = toggle_switch(ui, &mut self.idle_enabled);
                ui.label("Enable idle actions (dim, lock, suspend)");
            });
            ui.horizontal(|ui| {
                ui.label("Dim / blank screen after");
                changed |= slider_save_on_release(ui, &mut self.idle_dim_min, 0..=120, " min");
            });
            ui.horizontal(|ui| {
                ui.label("Lock screen after");
                changed |= slider_save_on_release(ui, &mut self.idle_lock_min, 0..=240, " min");
            });
            ui.horizontal(|ui| {
                ui.label("Suspend after (0 = off)");
                changed |=
                    slider_save_on_release(ui, &mut self.idle_suspend_min, 0..=240, " min");
            });
            ui.horizontal(|ui| {
                ui.label("On lid close");
                let mut lid = self.lid_action.clone();
                egui::ComboBox::from_id_salt("lid-action")
                    .selected_text(match lid.as_str() {
                        "ignore" => "Do nothing",
                        "suspend" => "Suspend (installed system)",
                        _ => "Lock the screen",
                    })
                    .width(200.0)
                    .show_ui(ui, |ui| {
                        if menu_check_item(ui, lid == "lock", "Lock the screen") {
                            lid = "lock".into();
                        }
                        if menu_check_item(ui, lid == "ignore", "Do nothing") {
                            lid = "ignore".into();
                        }
                        if menu_check_item(ui, lid == "suspend", "Suspend (installed system)") {
                            lid = "suspend".into();
                        }
                    });
                if lid != self.lid_action {
                    self.lid_action = lid;
                    changed = true;
                }
            });
            if changed {
                self.save_power_idle();
            }
            ui.label(
                RichText::new("0 minutes turns an idle action off. Applied by infinity-powerd; on the live USB session suspend falls back to locking.")
                    .size(11.5)
                    .color(palette().text_dim),
            );
        });
    }

    fn draw_wallpaper_picker(&mut self, ui: &mut egui::Ui) {
        let Some(dir) = self.picker_dir.clone() else {
            return;
        };
        let mut open = true;
        let mut chosen: Option<PathBuf> = None;
        let mut nav: Option<PathBuf> = None;
        let mut fill: Option<String> = None;
        egui::Window::new("Choose wallpaper")
            .open(&mut open)
            .collapsible(false)
            .default_size([620.0, 440.0])
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Up").clicked() {
                        nav = dir.parent().map(|p| p.to_path_buf());
                    }
                    ui.label(dir.display().to_string());
                    if ui.button("Use this folder as slideshow").clicked() {
                        chosen = Some(dir.clone());
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(340.0)
                    .show(ui, |ui| {
                        let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
                            .map(|rd| rd.flatten().map(|e| e.path()).collect())
                            .unwrap_or_default();
                        entries.sort_by_key(|p| {
                            (
                                !p.is_dir(),
                                p.file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .to_lowercase(),
                            )
                        });
                        for p in entries {
                            let name = p
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            if name.starts_with('.') {
                                continue;
                            }
                            if p.is_dir() {
                                if ui
                                    .selectable_label(false, format!("[folder] {name}"))
                                    .clicked()
                                {
                                    nav = Some(p);
                                }
                            } else {
                                let ext = p
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .unwrap_or("")
                                    .to_ascii_lowercase();
                                if WP_IMAGE_EXTS.contains(&ext.as_str())
                                    || WP_VIDEO_EXTS.contains(&ext.as_str())
                                {
                                    let r = ui.selectable_label(false, name);
                                    if r.double_clicked() {
                                        chosen = Some(p);
                                    } else if r.clicked() {
                                        fill = Some(p.to_string_lossy().into_owned());
                                    }
                                }
                            }
                        }
                    });
                ui.label(
                    "Double-click a picture or video to apply it. Single click fills the path box.",
                );
            });
        if let Some(f) = fill {
            self.image_path = f;
        }
        if let Some(d) = nav {
            self.picker_dir = Some(d);
        }
        if !open {
            self.picker_dir = None;
        }
        if let Some(p) = chosen {
            self.picker_dir = None;
            if p.is_dir() {
                let mut cfg = read_config();
                let value = format!("slideshow:{}", p.display());
                cfg.insert("wallpaper".into(), value.clone());
                cfg.remove("wallpaper_poster");
                match write_config(&cfg) {
                    Ok(()) => {
                        self.wallpaper = value;
                        self.config = cfg;
                        self.status = "Slideshow wallpaper applied".into();
                    }
                    Err(e) => self.status = format!("Could not save: {e}"),
                }
            } else {
                self.start_wallpaper_apply(p.to_string_lossy().into_owned());
            }
        }
    }

    fn draw_start_icon_picker(&mut self, ui: &mut egui::Ui) {
        let Some(dir) = self.start_picker_dir.clone() else {
            return;
        };
        let mut open = true;
        let mut chosen: Option<PathBuf> = None;
        let mut nav: Option<PathBuf> = None;
        let mut fill: Option<String> = None;
        egui::Window::new("Choose Start icon picture")
            .open(&mut open)
            .collapsible(false)
            .default_size([620.0, 440.0])
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Up").clicked() {
                        nav = dir.parent().map(|p| p.to_path_buf());
                    }
                    ui.label(dir.display().to_string());
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(340.0)
                    .show(ui, |ui| {
                        let mut entries: Vec<PathBuf> = fs::read_dir(&dir)
                            .map(|rd| rd.flatten().map(|e| e.path()).collect())
                            .unwrap_or_default();
                        entries.sort_by_key(|p| {
                            (
                                !p.is_dir(),
                                p.file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .to_lowercase(),
                            )
                        });
                        for p in entries {
                            let name = p
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned();
                            if name.starts_with('.') {
                                continue;
                            }
                            if p.is_dir() {
                                if ui
                                    .selectable_label(false, format!("[folder] {name}"))
                                    .clicked()
                                {
                                    nav = Some(p);
                                }
                            } else {
                                let ext = p
                                    .extension()
                                    .and_then(|e| e.to_str())
                                    .unwrap_or("")
                                    .to_ascii_lowercase();
                                if matches!(ext.as_str(), "png" | "svg" | "jpg" | "jpeg") {
                                    let r = ui.selectable_label(false, name);
                                    if r.double_clicked() {
                                        chosen = Some(p);
                                    } else if r.clicked() {
                                        fill = Some(p.to_string_lossy().into_owned());
                                    }
                                }
                            }
                        }
                    });
                ui.label("Double-click a picture to apply it. Single click fills the path.");
            });

        if let Some(p) = nav {
            self.start_picker_dir = Some(p);
        }
        if let Some(f) = fill {
            self.start_icon_custom = f;
        }
        if let Some(p) = chosen {
            self.start_icon_custom = p.to_string_lossy().into_owned();
            self.start_icon = "custom".to_string();
            self.save_config();
            self.status = "Start icon updated.".to_string();
            self.start_picker_dir = None;
        }
        if !open {
            self.start_picker_dir = None;
        }
    }

    fn draw_personalization(&mut self, ui: &mut egui::Ui) {
        section_title(
            ui,
            "Personalization",
            "Wallpaper and accent colour are applied to the desktop immediately",
        );
        card(ui, "Background", |ui| {
            ui.label(RichText::new("Choose a wallpaper preset").color(palette().text_dim));
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for (id, name, color) in WALLPAPERS {
                    let selected = self.wallpaper == *id;
                    let (tile, resp) = ui
                        .allocate_exact_size(egui::vec2(140.0, 80.0), egui::Sense::click());
                    ui.painter().rect_filled(tile, Rounding::same(8.0), *color);
                    let preview = format!("/usr/share/backgrounds/infinity/{id}.png");
                    if std::path::Path::new(&preview).is_file() {
                        egui::Image::new(format!("file://{preview}"))
                            .fit_to_exact_size(tile.size())
                            .paint_at(ui, tile);
                    }
                    if resp.hovered() {
                        ui.painter().rect_filled(
                            tile,
                            Rounding::same(8.0),
                            Color32::from_white_alpha(18),
                        );
                    }
                    ui.painter().rect_stroke(
                        tile,
                        Rounding::same(8.0),
                        Stroke::new(
                            if selected { 2.5 } else { 1.0 },
                            if selected {
                                ACCENT
                            } else {
                                if palette().light {Color32::from_black_alpha(45)} else {Color32::from_white_alpha(45)}
                            },
                        ),
                    );
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(
                            egui::Pos2::new(tile.left() + 5.0, tile.bottom() - 24.0),
                            egui::vec2(tile.width() - 10.0, 19.0),
                        ),
                        Rounding::same(4.0),
                        Color32::from_black_alpha(130),
                    );
                    ui.painter().text(
                        egui::Pos2::new(tile.center().x, tile.bottom() - 14.5),
                        egui::Align2::CENTER_CENTER,
                        *name,
                        egui::FontId::proportional(11.0),
                        Color32::WHITE,
                    );
                    if selected {
                        let check_rect = egui::Rect::from_min_size(
                            egui::Pos2::new(tile.right() - 24.0, tile.top() + 6.0),
                            egui::vec2(18.0, 18.0),
                        );
                        paint_badge(ui.painter(), check_rect, BadgeIcon::Check);
                    }
                    if resp.clicked() {
                        self.wallpaper = (*id).to_string();
                        self.save_config();
                    }
                }
            });
            ui.add_space(8.0);
            ui.label(
                RichText::new("Built-in wallpapers: /usr/share/backgrounds/infinity. The desktop and this preview update immediately.")
                    .size(11.0)
                    .color(palette().text_dim),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Or use a picture, video or animated image from this computer")
                    .color(palette().text_dim),
            );
            ui.horizontal(|ui| {
                if primary_button(ui, "Browse…", true) {
                    let pics = home_dir().join("Pictures");
                    self.picker_dir = Some(if pics.is_dir() { pics } else { home_dir() });
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.image_path)
                        .desired_width(380.0)
                        .hint_text("~/Pictures/wallpaper.png"),
                );
                if primary_button(ui, "Use file", true) {
                    let path = self.image_path.trim().to_string();
                    if !path.is_empty() {
                        self.start_wallpaper_apply(path);
                    }
                }
            });
            ui.label(
                RichText::new("jpg/png/webp/gif/bmp/avif/heic pictures and mp4/webm/mov live wallpapers. You can also drag a file onto this window.")
                    .size(11.0)
                    .color(palette().text_dim),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label("Fit");
                let prev_fit = self.wallpaper_fit.clone();
                egui::ComboBox::from_id_salt("wallpaper-fit")
                    .selected_text(match self.wallpaper_fit.as_str() {
                        "fit" => "Fit",
                        "stretch" => "Stretch",
                        "center" => "Centre",
                        "tile" => "Tile",
                        _ => "Fill",
                    })
                    .width(130.0)
                    .show_ui(ui, |ui| {
                        for (id, label) in [
                            ("fill", "Fill"),
                            ("fit", "Fit"),
                            ("stretch", "Stretch"),
                            ("center", "Centre"),
                            ("tile", "Tile"),
                        ] {
                            if menu_check_item(ui, self.wallpaper_fit == id, label) {
                                self.wallpaper_fit = id.to_string();
                            }
                        }
                    });
                if self.wallpaper_fit != prev_fit {
                    self.save_config();
                }
                let dim = ui.add(
                    egui::Slider::new(&mut self.wallpaper_dim, 0..=80).text("Dim %"),
                );
                if dim.changed() {
                    self.save_config();
                }
            });
            ui.horizontal(|ui| {
                let fps = ui.add(
                    egui::Slider::new(&mut self.wallpaper_live_fps, 5..=30)
                        .text("Live fps"),
                );
                if fps.changed() {
                    self.save_config();
                }
                let mins = ui.add(
                    egui::Slider::new(&mut self.wallpaper_slideshow_mins, 1..=1440)
                        .text("Slideshow min"),
                );
                if mins.changed() {
                    self.save_config();
                }
            });
            ui.horizontal(|ui| {
                if ui
                    .checkbox(&mut self.wallpaper_pause_battery, "Pause live on battery")
                    .changed()
                {
                    self.save_config();
                }
                if ui
                    .checkbox(
                        &mut self.wallpaper_pause_fullscreen,
                        "Pause live under fullscreen apps",
                    )
                    .changed()
                {
                    self.save_config();
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("Solid colour");
                for (hex, color) in [
                    ("#1B2A4A", Color32::from_rgb(0x1B, 0x2A, 0x4A)),
                    ("#0B3D2E", Color32::from_rgb(0x0B, 0x3D, 0x2E)),
                    ("#3A1B4A", Color32::from_rgb(0x3A, 0x1B, 0x4A)),
                    ("#4A1B1B", Color32::from_rgb(0x4A, 0x1B, 0x1B)),
                    ("#222222", Color32::from_rgb(0x22, 0x22, 0x22)),
                    ("#E8E8E8", Color32::from_rgb(0xE8, 0xE8, 0xE8)),
                ] {
                    let resp = ui.add_sized(
                        [36.0, 24.0],
                        egui::Button::new("").fill(color).rounding(Rounding::same(4.0)),
                    );
                    if resp.clicked() {
                        self.wallpaper = format!("color:{hex}");
                        self.save_config();
                    }
                }
            });
            ui.add_space(4.0);
            let kind = if self.wallpaper.starts_with("live:") {
                "live wallpaper"
            } else if self.wallpaper.starts_with("slideshow:") {
                "slideshow"
            } else if self.wallpaper.starts_with("color:") {
                "solid colour"
            } else if self.wallpaper.starts_with("image:") {
                "custom picture"
            } else {
                "preset"
            };
            ui.label(
                RichText::new(format!(
                    "Active background: {} ({kind})",
                    self.wallpaper
                ))
                .size(11.5)
                .color(palette().text_dim),
            );
        });
        self.draw_wallpaper_picker(ui);
        self.draw_avatar_picker(ui);
        card(ui, "Accent colour", |ui| {
            ui.horizontal_wrapped(|ui| {
                for (id, name, color) in ACCENTS {
                    let selected = self.accent == *id;
                    let resp = ui.add_sized(
                        [104.0, 44.0],
                        egui::Button::new(
                            RichText::new(*name).color(Color32::BLACK).strong(),
                        )
                        .fill(*color)
                        .rounding(Rounding::same(8.0))
                        .stroke(if selected {
                            Stroke::new(2.5, palette().text)
                        } else {
                            Stroke::NONE
                        }),
                    );
                    if selected {
                        let check_rect = egui::Rect::from_min_size(
                            egui::Pos2::new(resp.rect.right() - 18.0, resp.rect.top() + 4.0),
                            egui::vec2(14.0, 14.0),
                        );
                        paint_badge(ui.painter(), check_rect, BadgeIcon::Check);
                    }
                    if resp.clicked() {
                        self.accent = (*id).to_string();
                        self.apply_theme_system();
                    }
                }
            });
        });
        card(ui, "Settings cards", |ui| {
            ui.label(
                RichText::new("Corner radius: 0–24 px")
                    .size(12.0)
                    .color(palette().text),
            );
            ui.label(
                RichText::new("Rounds the corners of cards and tiles.")
                    .size(11.0)
                    .color(palette().text_dim),
            );
            if slider_save_on_release(ui, &mut self.settings_corner_radius, 0..=24, " px") {
                self.save_config();
            }
            ui.add_space(6.0);
            ui.label(
                RichText::new("Card opacity: 55–100 %")
                    .size(12.0)
                    .color(palette().text),
            );
            ui.label(
                RichText::new("Controls surface transparency on cards and tiles.")
                    .size(11.0)
                    .color(palette().text_dim),
            );
            if slider_save_on_release(ui, &mut self.settings_card_opacity, 55..=100, " %") {
                self.save_config();
            }
            self.sync_card_style();
            ui.add_space(4.0);
            ui.label(
                RichText::new("Cards automatically use the accent colour selected above.")
                    .size(11.0)
                    .color(palette().text_dim),
            );
        });
        card(ui, "Window management", |ui| {
            ui.horizontal(|ui| {
                let changed = toggle_switch(ui, &mut self.wm_tiling_gaps);
                ui.label("Tiling gaps");
                if changed {
                    self.apply_window_management();
                }
            });
            ui.horizontal(|ui| {
                let changed = toggle_switch(ui, &mut self.wm_workspaces);
                ui.label("Workspaces (virtual desktops)");
                if changed {
                    self.apply_window_management();
                }
            });
            if ui
                .add(egui::Slider::new(&mut self.wm_gap_px, 0..=24).text("Gap px"))
                .changed()
            {
                self.apply_window_management();
            }
            if ui
                .add(egui::Slider::new(&mut self.wm_workspace_count, 2..=4).text("Workspace count"))
                .changed()
            {
                self.apply_window_management();
            }
            ui.label(
                RichText::new("Applies live via labwc reconfigure and is re-applied at boot by the session script. Reducing workspace count does not move windows automatically; how windows on removed workspaces are handled depends on labwc.")
                    .size(11.0)
                    .color(palette().text_dim),
            );
            ui.label(
                RichText::new("Shortcuts: Win+1..4 switch, Win+Shift+1..4 move, Win+Ctrl+1..4 move+follow, Win+Shift+H/V split snap toggle, Win+Shift+F fullscreen, Win+Shift+Space float/restore, Win+Q close, Win+arrows snap, Win+Shift+arrows move, Win+Alt+arrows cycle focus, Win+Tab Task View, Alt+Tab switcher.")
                    .size(11.0)
                    .color(palette().text_dim),
            );
        });
        card(ui, "Themes, icons & cursors", |ui| {
            ui.label(
                RichText::new("Themes and icon packs come from the Zorin OS GitHub organization (zorin-desktop-themes and zorin-icon-themes). Free desktop themes may be swapped at run time.")
                    .size(11.5)
                    .color(palette().text_dim),
            );
            ui.add_space(4.0);
            let prev_mode = self.theme_mode.clone();
            let prev_align = self.taskbar_align.clone();
            ui.horizontal(|ui| {
                ui.label("Mode");
                egui::ComboBox::from_id_salt("theme-mode")
                    .selected_text(if self.theme_mode == "light" { "Light" } else { "Dark" })
                    .width(130.0)
                    .show_ui(ui, |ui| {
                        if menu_check_item(ui, self.theme_mode == "dark", "Dark") {
                            self.theme_mode = "dark".into();
                        }
                        if menu_check_item(ui, self.theme_mode == "light", "Light") {
                            self.theme_mode = "light".into();
                        }
                    });
                ui.add_space(12.0);
                ui.label("Taskbar");
                egui::ComboBox::from_id_salt("taskbar-layout")
                    .selected_text(
                        TASKBAR_LAYOUTS
                            .iter()
                            .find(|(id, _)| *id == self.taskbar_align)
                            .map(|(_, name)| *name)
                            .unwrap_or("Centered (Windows 11)"),
                    )
                    .width(190.0)
                    .show_ui(ui, |ui| {
                        for (id, name) in TASKBAR_LAYOUTS {
                            if menu_check_item(ui, self.taskbar_align == *id, *name) {
                                self.taskbar_align = (*id).to_string();
                            }
                        }
                    });
            });
            if self.theme_mode != prev_mode {
                let light = self.theme_mode == "light";
                let swapped = if light {
                    self.gtk_theme.strip_suffix("-Dark").map(|b| format!("{b}-Light"))
                } else {
                    self.gtk_theme.strip_suffix("-Light").map(|b| format!("{b}-Dark"))
                };
                if let Some(candidate) = swapped {
                    if GTK_THEMES.iter().any(|(id, _)| *id == candidate) {
                        self.gtk_theme = candidate;
                    }
                }
            }
            if self.theme_mode != prev_mode || self.taskbar_align != prev_align {
                self.apply_theme_system();
                if self.theme_mode != prev_mode {
                    apply_theme_light(ui.ctx(), resolve_light(&self.config, "theme_settings"));
                }
            }
            ui.add_space(6.0);
            let prev_gtk = self.gtk_theme.clone();
            let prev_icon = self.icon_theme.clone();
            ui.horizontal(|ui| {
                ui.label("GTK theme");
                egui::ComboBox::from_id_salt("gtk-theme")
                    .selected_text(&self.gtk_theme)
                    .width(230.0)
                    .show_ui(ui, |ui| {
                        for (id, name) in GTK_THEMES {
                            if menu_check_item(ui, self.gtk_theme == *id, *name) {
                                self.gtk_theme = (*id).to_string();
                            }
                        }
                    });
                ui.add_space(10.0);
                ui.label("Icon pack");
                egui::ComboBox::from_id_salt("icon-theme")
                    .selected_text(&self.icon_theme)
                    .width(190.0)
                    .show_ui(ui, |ui| {
                        for id in ICON_THEMES {
                            if menu_check_item(ui, self.icon_theme == *id, *id) {
                                self.icon_theme = (*id).to_string();
                            }
                        }
                    });
            });
            if self.gtk_theme != prev_gtk || self.icon_theme != prev_icon {
                self.apply_theme_system();
            }
            ui.add_space(6.0);
            let prev_cursor = self.cursor_theme.clone();
            let prev_color = self.cursor_color.clone();
            ui.horizontal(|ui| {
                ui.label("Cursor");
                egui::ComboBox::from_id_salt("cursor-theme")
                    .selected_text(&self.cursor_theme)
                    .width(190.0)
                    .show_ui(ui, |ui| {
                        for id in CURSOR_THEMES {
                            if menu_check_item(ui, self.cursor_theme == *id, *id) {
                                self.cursor_theme = (*id).to_string();
                            }
                        }
                    });
                ui.add_space(8.0);
                ui.label("Colour");
                egui::ComboBox::from_id_salt("cursor-color")
                    .selected_text(
                        CURSOR_COLORS
                            .iter()
                            .find(|(id, _, _)| *id == self.cursor_color)
                            .map(|(_, name, _)| *name)
                            .unwrap_or("Default"),
                    )
                    .width(110.0)
                    .show_ui(ui, |ui| {
                        for (id, name, _) in CURSOR_COLORS {
                            if menu_check_item(ui, self.cursor_color == *id, *name) {
                                self.cursor_color = (*id).to_string();
                            }
                        }
                    });
                ui.add_space(10.0);
                if primary_button(ui, "Apply theme system-wide", true) {
                    self.apply_theme_system();
                }
            });
            if self.cursor_theme != prev_cursor || self.cursor_color != prev_color {
                self.apply_theme_system();
            }
            if button(ui, "Reset Infinity defaults") {
                self.gtk_theme = "ZorinBlue-Dark".into();
                self.icon_theme = "Zorin".into();
                self.cursor_theme = "Adwaita".into();
                self.cursor_color = "default".into();
                self.theme_mode = "dark".into();
                self.accent = "cyan".into();
                self.settings_corner_radius = 16;
                self.settings_card_opacity = 92;
                self.sync_card_style();
                self.taskbar_align = "center".into();
                self.component_themes.clear();
                for (key, _, _) in COMPONENT_THEMES {
                    self.component_themes.insert(key.to_string(), "system".to_string());
                }
                self.taskbar_style = "smooth".into();
                self.taskbar_glass = "default".into();
                self.start_icon = "infinity".into();
                self.start_icon_custom = String::new();
                self.tray_overflow = true;
                self.search_visible = true;
                self.filemanager_appearance = "opaque".into();
                self.filemanager_glass_alpha = 82;
                self.apply_theme_system();
                apply_theme_light(ui.ctx(), resolve_light(&self.config, "theme_settings"));
            }
            ui.add_space(4.0);
            ui.label(
                RichText::new("Apply writes GTK 3/4 settings, GVfs settings, labwc window decorations and Infinity shell settings, then reloads labwc.")
                    .size(11.0)
                    .color(palette().text_dim),
            );
        });
        let mut themes = self.component_themes.clone();
        let mut new_taskbar_style = self.taskbar_style.clone();
        let mut new_glass = self.taskbar_glass.clone();
        let mut new_start_icon = self.start_icon.clone();
        let mut new_tray_overflow = self.tray_overflow;
        let mut unhide_all = false;
        let mut browse_start = false;
        let mut start_custom_save = false;
        let mut new_search = self.search_visible;
        let mut new_fm_appearance = self.filemanager_appearance.clone();
        let mut new_fm_alpha = self.filemanager_glass_alpha;
        let mut fm_alpha_released = false;
        let mut changed_key: Option<String> = None;
        card(ui, "Appearance by component", |ui| {
            ui.label(
                RichText::new("System follows the global Mode above. Dark or Light pins that component. Saved in settings.conf and applied live where the component supports it.")
                    .size(11.5)
                    .color(palette().text_dim),
            );
            ui.add_space(4.0);
            for (key, label, desc) in COMPONENT_THEMES {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(230.0);
                        ui.label(RichText::new(*label).strong().size(13.0).color(palette().text));
                        ui.label(RichText::new(*desc).size(11.0).color(palette().text_dim));
                    });
                    let entry = themes.entry(key.to_string()).or_insert_with(|| "system".to_string());
                    let mut current = entry.clone();
                    segmented_theme(ui, &mut current);
                    if current != *entry {
                        *entry = current;
                        changed_key = Some(key.to_string());
                    }
                });
                ui.add_space(4.0);
            }
            ui.separator();
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(230.0);
                    ui.label(RichText::new("File Manager appearance").strong().size(13.0).color(palette().text));
                    ui.label(RichText::new("Opaque solid window, or Glass transparent window. Applies live.").size(11.0).color(palette().text_dim));
                });
                segmented_choice(ui, &mut new_fm_appearance, &[("opaque", "Opaque"), ("glass", "Glass")]);
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(230.0);
                    ui.label(RichText::new("Glass opacity").strong().size(13.0).color(palette().text));
                    ui.label(RichText::new("Background transparency level when Glass appearance is active.").size(11.0).color(palette().text_dim));
                });
                fm_alpha_released = slider_save_on_release(ui, &mut new_fm_alpha, 60..=95, " %");
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Taskbar style").strong().size(13.0).color(palette().text));
                    ui.label(RichText::new("Classic: solid bar. Smooth: floating rounded bar.").size(11.0).color(palette().text_dim));
                });
                segmented_choice(ui, &mut new_taskbar_style, &[("classic", "Classic"), ("smooth", "Smooth")]);
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Search on taskbar").strong().size(13.0).color(palette().text));
                    ui.label(RichText::new("Show the Search button/box on the taskbar.").size(11.0).color(palette().text_dim));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    toggle_switch(ui, &mut new_search);
                });
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Taskbar glass").strong().size(13.0).color(palette().text));
                    ui.label(RichText::new("Shiny translucent taskbar and popups (smooth style). Applies live.").size(11.0).color(palette().text_dim));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let current_label = TASKBAR_GLASSES
                        .iter()
                        .find(|(k, _)| *k == new_glass)
                        .map(|(_, l)| *l)
                        .unwrap_or("Default");
                    egui::ComboBox::from_id_salt("taskbar-glass")
                        .selected_text(current_label)
                        .show_ui(ui, |ui| {
                            for (k, l) in TASKBAR_GLASSES {
                                if menu_check_item(ui, new_glass == *k, l) {
                                    new_glass = k.to_string();
                                }
                            }
                        });
                });
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Start icon").strong().size(13.0).color(palette().text));
                    ui.label(RichText::new("Choose the logo displayed on the Start button.").size(11.0).color(palette().text_dim));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let current_label = START_ICONS
                        .iter()
                        .find(|(k, _)| *k == new_start_icon)
                        .map(|(_, l)| *l)
                        .unwrap_or("Infinity");
                    egui::ComboBox::from_id_salt("start-icon")
                        .selected_text(current_label)
                        .show_ui(ui, |ui| {
                            for (k, l) in START_ICONS {
                                if menu_check_item(ui, new_start_icon == *k, l) {
                                    new_start_icon = k.to_string();
                                }
                            }
                        });
                });
            });
            if new_start_icon == "custom" {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.start_icon_custom).desired_width(260.0));
                    if button(ui, "Browse...") {
                        browse_start = true;
                    }
                    if button(ui, "Apply") {
                        start_custom_save = true;
                    }
                });
                ui.label(RichText::new("PNG/SVG picture; falls back to Infinity if missing.").size(11.0).color(palette().text_dim));
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Show hidden tray icons (^)").strong().size(13.0).color(palette().text));
                    ui.label(RichText::new("Automatically manage overflow tray items.").size(11.0).color(palette().text_dim));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    toggle_switch(ui, &mut new_tray_overflow);
                });
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Unhide all tray icons").strong().size(13.0).color(palette().text));
                    ui.label(RichText::new("Per-app hide/show is in the ^ overflow popup on the taskbar.").size(11.0).color(palette().text_dim));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if button(ui, "Unhide All") {
                        unhide_all = true;
                    }
                });
            });
        });
        if let Some(key) = changed_key {
            self.component_themes = themes;
            if self.save_config() {
                if key == "theme_settings" {
                    let light = resolve_light(&self.config, "theme_settings");
                    apply_theme_light(ui.ctx(), light);
                } else if key == "theme_menus" {
                    self.apply_theme_system();
                }
                if let Some((_, label, _)) = COMPONENT_THEMES.iter().find(|(k, _, _)| *k == key) {
                    self.status = format!("{label} theme saved");
                }
            }
        }
        if new_taskbar_style != self.taskbar_style {
            let old_style = self.taskbar_style.clone();
            self.taskbar_style = new_taskbar_style;
            if self.save_config() {
                self.status = "Taskbar style saved".to_string();
            } else {
                self.taskbar_style = old_style;
            }
        }
        if new_search != self.search_visible {
            let old_search = self.search_visible;
            self.search_visible = new_search;
            if self.save_config() {
                self.status = "Search visibility saved".to_string();
            } else {
                self.search_visible = old_search;
            }
        }
        if new_glass != self.taskbar_glass {
            let old = self.taskbar_glass.clone();
            self.taskbar_glass = new_glass;
            if self.save_config() {
                self.status = "Taskbar glass saved".to_string();
            } else {
                self.taskbar_glass = old;
            }
        }
        if new_start_icon != self.start_icon {
            let old = self.start_icon.clone();
            self.start_icon = new_start_icon;
            if self.save_config() {
                self.status = "Start icon saved".to_string();
            } else {
                self.start_icon = old;
            }
        }
        if start_custom_save {
            self.start_icon = "custom".to_string();
            if self.save_config() {
                self.status = "Start icon picture saved".to_string();
            }
        }
        if browse_start {
            let pics = home_dir().join("Pictures");
            self.start_picker_dir = Some(if pics.is_dir() { pics } else { home_dir() });
        }
        if new_tray_overflow != self.tray_overflow {
            let old = self.tray_overflow;
            self.tray_overflow = new_tray_overflow;
            if self.save_config() {
                self.status = "Tray overflow saved".to_string();
            } else {
                self.tray_overflow = old;
            }
        }
        if unhide_all {
            self.tray_hidden = String::new();
            if self.save_config() {
                self.status = "All tray icons unhidden".to_string();
            }
        }
        self.draw_start_icon_picker(ui);
        if new_fm_appearance != self.filemanager_appearance {
            let old_val = self.filemanager_appearance.clone();
            self.filemanager_appearance = new_fm_appearance;
            if self.save_config() {
                self.status = "File Manager appearance saved".to_string();
            } else {
                self.filemanager_appearance = old_val;
            }
        }
        let saved_fm_alpha = self.filemanager_glass_alpha;
        self.filemanager_glass_alpha = new_fm_alpha;
        if new_fm_alpha != saved_fm_alpha {
            if fm_alpha_released {
                let old_val = saved_fm_alpha;
                if self.save_config() {
                    self.status = "File Manager appearance saved".to_string();
                } else {
                    self.filemanager_glass_alpha = old_val;
                }
            }
        }
        card(ui, "Desktop icons and taskbar", |ui| {
            ui.label("The desktop uses a Windows 11 layout: centered or left taskbar, rounded windows, Start menu, quick settings, window buttons and desktop context menu. Right-click empty taskbar space for Light/Dark theme, alignment and pin/unpin options; Mode and Taskbar above do the same from Settings.");
            ui.label("Drag desktop icons to reorder them. Right-click the desktop for New folder, New document, Open terminal, Select all, Change wallpaper and Take screenshot.");
        });
    }

    fn draw_network(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "Network & internet", "Real NetworkManager status and Wi-Fi control");
        card(ui, "Wi-Fi", |ui| {
            ui.horizontal(|ui| {
                if primary_button(ui, "Turn Wi-Fi on", !self.busy) {
                    self.start_job("Enabling Wi-Fi...", || {
                        let _ = cmd_output("rfkill", &["unblock", "all"]);
                        let radio = cmd_output("nmcli", &["radio", "wifi", "on"]);
                        std::thread::sleep(Duration::from_millis(1200));
                        let scan = cmd_output(
                            "timeout",
                            &["20", "nmcli", "device", "wifi", "rescan"],
                        );
                        format!("{radio}\n{scan}").trim().to_string()
                    });
                }
                if button(ui, "Turn off") {
                    self.start_job("Disabling Wi-Fi...", || {
                        cmd_output("nmcli", &["radio", "wifi", "off"])
                    });
                }
                if button(ui, "Refresh") {
                    self.refresh_network();
                }
                if button(ui, "Save Wi-Fi report") {
                    self.start_job("Collecting Wi-Fi diagnostics...", || {
                        let report = format!("{}/wifi-report.txt", home_dir().display());
                        cmd_output("infinity-wifi-report", &[report.as_str()])
                    });
                }
            });
            ui.add_space(6.0);
            ui.label(
                RichText::new("Use the Wi-Fi button in the taskbar to scan and connect to a network. Wired Ethernet connects automatically.")
                    .color(palette().text_dim)
                    .size(12.0),
            );
            ui.label(
                RichText::new(format!("If Wi-Fi fails, Save Wi-Fi report writes driver, firmware, rfkill and NetworkManager logs to {}/wifi-report.txt.", home_dir().display()))
                    .color(palette().text_dim)
                    .size(11.5),
            );
        });
        card(ui, "NetworkManager state", |ui| {
            collapsible_output(ui, "nm-state", "Show NetworkManager details", &self.net_text);
        });
        if self.busy {
            ui.label(RichText::new("Working...").color(ACCENT));
        }
        if self.job_rx.is_none() && !self.job_log.is_empty() {
            collapsible_output(ui, "network-job", "Show command output", &self.job_log);
        }
    }

    fn draw_devices(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "Bluetooth & devices", "Hardware detected on this computer");
        card(ui, "Detected hardware", |ui| {
            ui.horizontal(|ui| {
                if button(ui, "Refresh") {
                    self.refresh_devices();
                }
                if button(ui, "Keyboard settings") {
                    self.section = Section::Keyboard;
                }
                if button(ui, "Mouse settings") {
                    self.section = Section::Mouse;
                }
            });
            ui.add_space(6.0);
            collapsible_output(ui, "device-list", "Show detected hardware list", &self.devices_text);
        });
    }

    fn draw_apps(&mut self, ui: &mut egui::Ui) {
        if self.apps_refreshed.elapsed() > Duration::from_secs(5) {
            self.refresh_apps();
        }
        section_title(ui, "Apps", "Installed applications and the Software center");
        card(ui, "Software", |ui| {
            ui.label("Software is Ubuntu's GNOME Software center. It installs .deb packages through PackageKit/APT and Flatpak apps from Flathub. Snap packages are not supported in Infinity Linux.");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if primary_button(ui, "Open Software", true) {
                    let _ = Command::new("gnome-software").spawn();
                }
                if button(ui, "Update package lists") {
                    self.start_job("Updating Ubuntu package lists...", || apt_command(&["update"]));
                }
                if button(ui, "Refresh") {
                    self.refresh_apps();
                }
            });
            ui.add_space(6.0);
            ui.label(RichText::new(format!("Flatpak: {} · Ubuntu packages: apt / dpkg", cmd_output("flatpak", &["--version"]).lines().next().unwrap_or("not available"))).size(11.5).color(palette().text_dim));
        });
        card(ui, "Installed applications", |ui| {
            let apt_count = installed_packages().len();
            ui.label(
                RichText::new(format!(
                    "{} desktop applications · {} Ubuntu APT packages installed",
                    self.app_count, apt_count
                ))
                .size(11.5)
                .color(palette().text_dim),
            );
            ui.add_space(6.0);
            let mut launch: Option<usize> = None;
            egui::ScrollArea::vertical()
                .id_salt("installed-apps-list")
                .max_height(300.0)
                .show(ui, |ui| {
                    for (index, app) in self.apps.iter().enumerate() {
                        egui::Frame::none()
                            .fill(palette().elevated)
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(12.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let (badge_rect, _) = ui.allocate_exact_size(
                                        egui::vec2(30.0, 30.0),
                                        egui::Sense::hover(),
                                    );
                                    paint_badge(ui.painter(), badge_rect, BadgeIcon::App);
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(&app.name).size(13.0).strong());
                                        let executable = app
                                            .exec
                                            .split_whitespace()
                                            .next()
                                            .unwrap_or("")
                                            .trim_matches('"');
                                        ui.label(
                                            RichText::new(format!("{} · {}", app.source, executable))
                                                .size(10.5)
                                                .color(palette().text_dim),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if button(ui, "Open") {
                                                launch = Some(index);
                                            }
                                        },
                                    );
                                });
                            });
                        ui.add_space(4.0);
                    }
                });
            if let Some(index) = launch {
                if let Some(app) = self.apps.get(index) {
                    open_desktop_app(app);
                    self.status = format!("Opening {}", app.name);
                }
            }
        });
        card(ui, "Default apps", |ui| {
            ui.label("Web browser: Brave Browser");
            ui.label("File manager: Infinity Files");
            ui.label("Text editor: Infinity Notepad (default for text files, auto-updates from GitHub releases)");
            ui.label("Terminal: Infinity Terminal (sudo apt install works inside it)");
        });
    }

    fn draw_accounts(&mut self, ui: &mut egui::Ui) {
        let pal = palette();
        let identity = user_identity();
        let ctx = ui.ctx().clone();
        let tex = self.avatar_texture(&ctx);
        let groups = cmd_output("id", &[identity.username.as_str()]);
        let home = home_dir();

        let pw_validation_err: Option<String> = if self.pw_new.is_empty() {
            None
        } else {
            validate_new_password(&self.pw_new).err().map(|s| s.to_string())
        };
        let pw_new_valid = !self.pw_new.is_empty() && pw_validation_err.is_none();
        let pw_mismatch = !self.pw_confirm.is_empty() && self.pw_new != self.pw_confirm;
        let pw_same_as_old =
            self.pw_is_set && !self.pw_old.is_empty() && self.pw_new == self.pw_old;
        let can_submit_pw = pw_new_valid
            && !self.pw_confirm.is_empty()
            && self.pw_new == self.pw_confirm
            && !pw_same_as_old
            && (!self.pw_is_set || !self.pw_old.is_empty())
            && !self.account_busy;
        let can_save_name =
            sanitize_display_name(&self.display_name_edit).is_some() && !self.account_busy;

        let mut click_browse = false;
        let mut click_use_file = false;
        let mut click_remove = false;
        let mut click_save_name = false;
        let mut click_submit_pw = false;

        section_title(ui, "Accounts", "Your picture, name and password");

        card(ui, &identity.display_name, |ui| {
            ui.horizontal(|ui| {
                if let Some(ref handle) = tex {
                    ui.add(
                        egui::Image::new(handle).fit_to_exact_size(egui::vec2(72.0, 72.0)),
                    );
                } else {
                    let (rect, _resp) =
                        ui.allocate_exact_size(egui::vec2(72.0, 72.0), egui::Sense::hover());
                    let painter = ui.painter_at(rect);
                    let accent_color = ACCENT_BLUE;
                    painter.circle_filled(rect.center(), 36.0, accent_color);
                    let initial = identity
                        .display_name
                        .chars()
                        .next()
                        .unwrap_or('?')
                        .to_uppercase()
                        .to_string();
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        initial,
                        egui::FontId::proportional(30.0),
                        egui::Color32::WHITE,
                    );
                }

                ui.add_space(12.0);
                ui.vertical(|ui| {
                    ui.label(
                        egui::RichText::new(&identity.display_name)
                            .size(18.0)
                            .strong(),
                    );
                    ui.label(
                        egui::RichText::new(format!("@{}", identity.username)).color(pal.text_dim),
                    );
                    ui.label(
                        egui::RichText::new(format!("Home folder: {}", home.display()))
                            .color(pal.text_dim),
                    );
                    ui.label(
                        egui::RichText::new(format!("Groups: {groups}")).color(pal.text_dim),
                    );
                    ui.label(
                        egui::RichText::new(
                            "On the live image files and settings are in RAM. After installing to a disk they are saved on the disk.",
                        )
                        .size(11.5)
                        .color(pal.text_dim),
                    );
                });
            });
        });

        card(ui, "Profile picture", |ui| {
            ui.label("Shown on the lock screen, login screen and Start menu. PNG or JPEG.");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.avatar_path_edit)
                        .hint_text("~/Pictures/me.png")
                        .desired_width(320.0),
                );
                if button(ui, "Browse…") {
                    click_browse = true;
                }
                if primary_button(
                    ui,
                    "Use file",
                    !self.avatar_path_edit.trim().is_empty() && !self.account_busy,
                ) {
                    click_use_file = true;
                }
                if button(ui, "Remove") {
                    click_remove = true;
                }
            });
        });

        card(ui, "Display name", |ui| {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.display_name_edit)
                        .desired_width(320.0),
                );
                if primary_button(ui, "Save", can_save_name) {
                    click_save_name = true;
                }
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(
                    "Saved for Infinity immediately; a system authorization dialog may ask to update the system account name too.",
                )
                .size(11.5)
                .color(pal.text_dim),
            );
        });

        let is_live = identity.username == "live";
        card(ui, "Change password", |ui| {
            if !self.pw_is_set {
                ui.label(
                    egui::RichText::new(
                        "No password is set yet (live session). Set one below — after installing, it is asked on the lock/login screen and for sudo.",
                    )
                    .size(11.5)
                    .color(pal.text_dim),
                );
                ui.add_space(6.0);
            } else if is_live {
                ui.label(
                    egui::RichText::new(
                        "Live session: the current password is the live default \"infinity\" (set at build time). Changing it here applies to this live session; set your real password after installing.",
                    )
                    .size(11.5)
                    .color(pal.text_dim),
                );
                ui.add_space(6.0);
            } else {
                ui.label("Current password");
                ui.add(
                    egui::TextEdit::singleline(&mut self.pw_old)
                        .password(!self.pw_show)
                        .desired_width(320.0),
                );
                ui.add_space(6.0);
            }

            ui.label("New password");
            ui.add(
                egui::TextEdit::singleline(&mut self.pw_new)
                    .password(!self.pw_show)
                    .desired_width(320.0),
            );

            ui.label("Confirm password");
            ui.add(
                egui::TextEdit::singleline(&mut self.pw_confirm)
                    .password(!self.pw_show)
                    .desired_width(320.0),
            );

            ui.add_space(6.0);
            ui.checkbox(&mut self.pw_show, "Show passwords");

            if let Some(err) = pw_validation_err {
                ui.label(egui::RichText::new(err).color(ACCENT_RED));
            }
            if pw_mismatch {
                ui.label(
                    egui::RichText::new("Passwords do not match.")
                        .color(ACCENT_RED),
                );
            }
            if pw_same_as_old {
                ui.label(
                    egui::RichText::new("New password must differ from current password.")
                        .color(ACCENT_RED),
                );
            }

            ui.add_space(8.0);
            let btn_label = if self.account_busy {
                "Waiting for system authorization…"
            } else {
                "Change password"
            };
            if primary_button(ui, btn_label, can_submit_pw) {
                click_submit_pw = true;
            }

            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(
                    "A system authorization dialog will ask you to confirm. Your password is never stored by Settings.",
                )
                .size(11.5)
                .color(pal.text_dim),
            );
        });

        if click_browse {
            let pictures = home.join("Pictures");
            self.avatar_picker_dir = Some(if pictures.is_dir() { pictures } else { home });
        }
        if click_use_file {
            let trimmed = self.avatar_path_edit.trim().to_string();
            if !trimmed.is_empty() {
                self.install_avatar(std::path::Path::new(&trimmed));
            }
        }
        if click_remove {
            self.remove_avatar();
        }
        if click_save_name {
            self.save_display_name();
        }
        if click_submit_pw {
            self.submit_password_change();
        }
    }

    fn draw_avatar_picker(&mut self, ui: &mut egui::Ui) {
        let Some(mut dir) = self.avatar_picker_dir.clone() else {
            return;
        };
        let mut open = true;
        let mut chosen_install: Option<std::path::PathBuf> = None;
        let mut chosen_fill: Option<String> = None;

        egui::Window::new("Choose profile picture")
            .open(&mut open)
            .resizable(true)
            .default_size([420.0, 320.0])
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    if button(ui, "Up") {
                        if let Some(parent) = dir.parent() {
                            dir = parent.to_path_buf();
                        }
                    }
                    ui.label(dir.display().to_string());
                });
                ui.separator();

                egui::ScrollArea::vertical().show(ui, |ui| {
                    if let Ok(entries) = std::fs::read_dir(&dir) {
                        let mut dirs = Vec::new();
                        let mut files = Vec::new();
                        for entry in entries.flatten() {
                            let path = entry.path();
                            let name = entry.file_name().to_string_lossy().to_string();
                            if path.is_dir() {
                                dirs.push((name, path));
                            } else if path.is_file() {
                                let ext = path
                                    .extension()
                                    .and_then(|s| s.to_str())
                                    .map(|s| s.to_ascii_lowercase());
                                if matches!(ext.as_deref(), Some("png") | Some("jpg") | Some("jpeg"))
                                {
                                    files.push((name, path));
                                }
                            }
                        }
                        dirs.sort_by(|a, b| a.0.cmp(&b.0));
                        files.sort_by(|a, b| a.0.cmp(&b.0));

                        for (name, path) in dirs {
                            let resp = ui.selectable_label(false, format!("[Dir] {name}"));
                            if resp.double_clicked() {
                                dir = path;
                            }
                        }
                        for (name, path) in files {
                            let resp = ui.selectable_label(false, name);
                            if resp.clicked() {
                                chosen_fill = Some(path.display().to_string());
                            }
                            if resp.double_clicked() {
                                chosen_install = Some(path);
                            }
                        }
                    }
                });
            });

        self.avatar_picker_dir = Some(dir);
        if !open {
            self.avatar_picker_dir = None;
        }
        if let Some(path_str) = chosen_fill {
            self.avatar_path_edit = path_str;
        }
        if let Some(path) = chosen_install {
            self.avatar_picker_dir = None;
            self.install_avatar(&path);
        }
    }

    fn draw_time_language(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "Time & language", "Real clock, timezone, NTP sync and locale");
        card(ui, "Date and time", |ui| {
            let now = cmd_output("date", &["+%A, %d %B %Y  %H:%M:%S %Z"]);
            ui.label(RichText::new(now).size(17.0).strong());
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("timezone")
                    .selected_text(&self.timezone)
                    .width(230.0)
                    .show_ui(ui, |ui| {
                        for tz in TIMEZONES {
                            if menu_check_item(ui, self.timezone == *tz, *tz) {
                                self.timezone = (*tz).to_string();
                            }
                        }
                    });
                if primary_button(ui, "Apply timezone", true) {
                    self.apply_timezone();
                }
                if button(ui, "Sync time now") {
                    self.start_job("Syncing clock with the internet...", sync_time_now);
                }
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new("The clock syncs from an internet time server at boot. Use Sync time now after connecting to Wi-Fi.")
                    .size(11.5)
                    .color(palette().text_dim),
            );
        });
        card(ui, "Language & region", |ui| {
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("language")
                    .selected_text(&self.language)
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for (code, name) in LANGUAGES {
                            if menu_check_item(ui, self.language == *code, &format!("{name} ({code})")) {
                                self.language = (*code).to_string();
                            }
                        }
                    });
                if primary_button(ui, "Apply", true) {
                    if LANGUAGES.iter().any(|(code, _)| *code == self.language) {
                        let _ = write_system_file(
                            "/etc/default/locale",
                            &format!("LANG={}\n", self.language),
                        );
                        self.save_config();
                        self.status = format!("Language set to {}", self.language);
                    } else {
                        self.status = format!("Unknown language: {}", self.language);
                    }
                }
            });
        });
        if self.job_rx.is_none() && !self.job_log.is_empty() {
            collapsible_output(ui, "time-job", "Show time sync output", &self.job_log);
        }
    }

    fn draw_keyboard(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "Keyboard", "Layout and typing options for the Wayland session");
        card(ui, "Keyboard layout", |ui| {
            ui.horizontal_wrapped(|ui| {
                for (code, name) in LAYOUTS {
                    let selected = self.layout == *code;
                    let (response, painter) = ui.allocate_painter(
                        egui::vec2(150.0, 32.0),
                        egui::Sense::click(),
                    );
                    let rect = response.rect;
                    let fill = if selected {
                        ACCENT_BLUE
                    } else {
                        palette().elevated
                    };
                    let stroke = if selected {
                        Stroke::new(1.0, palette().text)
                    } else {
                        Stroke::NONE
                    };
                    painter.rect_filled(rect, Rounding::same(7.0), fill);
                    painter.rect_stroke(rect, Rounding::same(7.0), stroke);
                    if selected {
                        let c = egui::pos2(rect.left() + 14.0, rect.center().y);
                        painter.add(egui::Shape::line(
                            vec![c + egui::vec2(-4.0, 0.0), c + egui::vec2(-1.0, 3.0), c + egui::vec2(4.0, -3.0)],
                            Stroke::new(2.0, Color32::WHITE),
                        ));
                    }
                    painter.text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("{name} ({code})"),
                        egui::FontId::proportional(14.0),
                        if selected {
                            palette().text
                        } else {
                            palette().text_dim
                        },
                    );
                    if response.clicked() {
                        self.layout = (*code).to_string();
                    }
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if primary_button(ui, "Apply layout", true) {
                    self.apply_keyboard();
                }
            });
            ui.label(
                RichText::new("Shortcuts: Super opens the desktop menu, Super+F Files, Super+B Brave, Super+M Task Manager, Ctrl+Shift+Esc Task Manager, Print takes a screenshot.")
                    .size(11.5)
                    .color(palette().text_dim),
            );
        });
        card(ui, "Typing", |ui| {
            ui.label("Keyboard repeat and layout are stored in the labwc Wayland compositor configuration.");
            ui.label("Layout applies to new windows immediately and to every window after a session restart.");
        });
    }

    fn draw_mouse(&mut self, ui: &mut egui::Ui) {
        section_title(
            ui,
            "Mouse & touchpad",
            "Pointer theme, size, colour, scrolling and tap-to-click",
        );
        card(ui, "Pointer and touchpad", |ui| {
            ui.horizontal(|ui| {
                ui.label("Pointer theme");
                egui::ComboBox::from_id_salt("mouse-cursor-theme")
                    .selected_text(&self.cursor_theme)
                    .width(190.0)
                    .show_ui(ui, |ui| {
                        for id in CURSOR_THEMES {
                            if menu_check_item(ui, self.cursor_theme == *id, *id) {
                                self.cursor_theme = (*id).to_string();
                            }
                        }
                    });
                ui.add_space(8.0);
                ui.label("Pointer size");
                ui.add(egui::Slider::new(&mut self.cursor_size, 16..=64).suffix(" px"));
            });
            ui.add_space(2.0);
            ui.label("Pointer colour");
            ui.horizontal_wrapped(|ui| {
                for (id, name, color) in CURSOR_COLORS {
                    let selected = self.cursor_color == *id;
                    let text_color = if matches!(*id, "default" | "white") {
                        Color32::BLACK
                    } else {
                        Color32::WHITE
                    };
                    let resp = ui.add_sized(
                        [84.0, 34.0],
                        egui::Button::new(
                            RichText::new(*name).color(text_color).strong(),
                        )
                        .fill(*color)
                        .rounding(Rounding::same(7.0))
                        .stroke(if selected {
                            Stroke::new(2.5, palette().text)
                        } else {
                            Stroke::NONE
                        }),
                    );
                    if resp.clicked() {
                        self.cursor_color = (*id).to_string();
                    }
                }
            });
            ui.label(
                RichText::new("A colour other than Default writes an Infinity Xcursor theme into ~/.local/share/icons, so labwc, XWayland and GTK apps all use the same pointer.")
                    .size(11.0)
                    .color(palette().text_dim),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let changed = toggle_switch(ui, &mut self.natural_scroll);
                ui.label("Natural scrolling (touchpad)");
                if changed {
                    self.apply_pointer_settings();
                }
            });
            ui.horizontal(|ui| {
                let changed = toggle_switch(ui, &mut self.tap_click);
                ui.label("Tap to click");
                if changed {
                    self.apply_pointer_settings();
                }
            });
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(6.0);
            ui.label(RichText::new("Display scaling").strong());
            ui.label(
                RichText::new("Scales the Infinity desktop, Settings and Terminal for high-DPI screens.")
                    .size(11.5)
                    .color(palette().text_dim),
            );
            ui.horizontal(|ui| {
                ui.add(
                    egui::Slider::new(&mut self.ui_scale, 75..=200)
                        .step_by(5.0)
                        .suffix("%"),
                );
                if primary_button(ui, "Apply display scaling", true) {
                    self.save_config();
                    self.pending_scale = Some(self.ui_scale as f32 / 100.0);
                    self.status = format!("Display scaling set to {}%", self.ui_scale);
                }
            });
            ui.add_space(8.0);
            if primary_button(ui, "Apply pointer settings", true) {
                self.apply_pointer_settings();
            }
            ui.label(
                RichText::new("Pointer theme, size and colour are written to ~/.config/labwc/environment, GTK 3/4 settings and gsettings (XCURSOR_THEME / XCURSOR_SIZE / cursor-theme / cursor-size). Natural scrolling and tap-to-click update the <libinput> block in ~/.config/labwc/rc.xml. Everything reloads with labwc --reconfigure.")
                    .size(11.5)
                    .color(palette().text_dim),
            );
        });
    }

    fn draw_privacy(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "Privacy & security", "Device permissions and local data");
        card(ui, "Permissions", |ui| {
            let changed = toggle_row(
                ui,
                &mut self.camera,
                "Camera",
                "Allow applications to use the camera device.",
            ) | toggle_row(
                ui,
                &mut self.microphone,
                "Microphone",
                "Allow applications to record audio from the microphone.",
            ) | toggle_row(
                ui,
                &mut self.location,
                "Location",
                "Allow applications to read the approximate location.",
            );
            if changed {
                self.save_config();
            }
            ui.label(
                RichText::new(format!("Saved to /etc/infinity/privacy.conf and {}/.config/infinity-desktop/settings.conf.", home_dir().display()))
                    .size(11.0)
                    .color(palette().text_dim),
            );
        });
        card(ui, "Recent activity", |ui| {
            ui.label("Clear recent files, clipboard helper data and temporary files.");
            ui.add_space(4.0);
            if button(ui, "Clear recent files") {
                let recent = format!("{}/.local/share/recently-used.xbel", home_dir().display());
                let _ = fs::remove_file(&recent);
                let _ = fs::remove_dir_all(format!("{}/.cache/thumbnails", home_dir().display()));
                self.status = "Recent files cleared".to_string();
            }
        });
        card(ui, "Firewall", |ui| {
            ui.horizontal(|ui| {
                status_pill(ui, "UFW firewall", self.firewall_on);
                if button(ui, "Open firewall settings") {
                    self.section = Section::Firewall;
                }
            });
        });
    }

    fn draw_firewall(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "Firewall & updates", "UFW firewall and Ubuntu 26.04 LTS package updates");
        card(ui, "Firewall (UFW)", |ui| {
            ui.horizontal(|ui| {
                status_pill(ui, "UFW firewall", self.firewall_on);
                ui.add_space(6.0);
                if primary_button(ui, "Enable firewall", !self.busy && !self.firewall_on) {
                    self.start_job("Enabling firewall...", || {
                        cmd_output("/usr/bin/sudo", &["-n", "ufw", "--force", "enable"])
                    });
                }
                if button(ui, "Disable") {
                    self.start_job("Disabling firewall...", || {
                        cmd_output("/usr/bin/sudo", &["-n", "ufw", "disable"])
                    });
                }
                if button(ui, "Refresh") {
                    self.refresh_firewall();
                }
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new("UFW blocks unsolicited incoming connections. Rules and status come from the real ufw command.")
                    .size(11.0)
                    .color(palette().text_dim),
            );
            collapsible_output(ui, "ufw-status", "Show firewall status output", &self.firewall_text);
        });
        card(ui, "Software updates", |ui| {
            ui.label(format!("APT sources are linked to {} (resolute).", os_pretty_name()));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if primary_button(ui, "Check for updates", !self.busy) {
                    self.start_job("Checking Ubuntu repositories...", || {
                        let mut log = apt_command(&["update"]);
                        log.push_str("\n\nUpgradable packages:\n");
                        log.push_str(&cmd_output("apt", &["list", "--upgradable"]));
                        log
                    });
                }
                if button(ui, "Install updates") {
                    self.start_job("Installing updates (this can take a few minutes)...", || {
                        let mut log = apt_command(&["update"]);
                        log.push_str("\n\n");
                        log.push_str(&apt_command(&["-y", "upgrade"]));
                        log
                    });
                }
            });
            if self.busy {
                ui.add_space(4.0);
                ui.label(RichText::new("Working...").color(ACCENT));
            }
            if self.job_rx.is_none() && !self.job_log.is_empty() {
                ui.add_space(4.0);
                collapsible_output(ui, "apt-output", "Show update command output", &self.job_log);
            }
        });
    }

    fn draw_about(&mut self, ui: &mut egui::Ui) {
        section_title(ui, "About Infinity Linux", "A real Linux desktop built on Ubuntu 26.04 LTS");
        card(ui, OS_VERSION_NAME, |ui| {
            ui.label("Desktop: Infinity Desktop background + Infinity Panel taskbar (native Rust + egui on Wayland/labwc 0.9)");
            ui.label(format!("Base: {}", os_pretty_name()));
            ui.label(format!("Kernel: {}", read_trim("/proc/sys/kernel/osrelease")));
            ui.label("Browser: Brave (default)");
            ui.label("Task Manager: Infinity Task Manager");
            ui.label("Software: GNOME Software (Ubuntu APT packages and Flatpak/Flathub; no Snap)");
            ui.label("Text editor: Infinity Notepad (auto-updates from GitHub releases)");
            ui.label("Themes and icons: Zorin OS (github.com/ZorinOS)");
            ui.label("Package manager: apt / dpkg from the Ubuntu 26.04 LTS archive");
            ui.label("Windows apps: XWayland is enabled for Wine; install Wine from Software.");
            ui.label("Android apps: Waydroid needs a binder-enabled kernel and is not installed by default.");
        });
        card(ui, "Ubuntu repositories", |ui| {
            let sources = fs::read_to_string("/etc/apt/sources.list.d/ubuntu.sources")
                .unwrap_or_else(|_| "(sources file missing)".to_string());
            collapsible_output(ui, "apt-sources", "Show APT sources", &sources);
        });
    }
}

/// A slider that reports a completed change only when the handle is released
/// (or changed without dragging, for example with the keyboard or a click on
/// the track). While the handle is dragged no save is requested, so
/// settings.conf is not rewritten on every drag step.
fn slider_save_on_release(
    ui: &mut egui::Ui,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
    suffix: &str,
) -> bool {
    let response = ui.add(egui::Slider::new(value, range).suffix(suffix));
    response.drag_stopped() || (response.changed() && !response.dragged())
}

/// Target colour for a generated Xcursor theme. "default" keeps the base
/// theme unchanged.
fn cursor_rgb(id: &str) -> Option<(u8, u8, u8)> {
    match id {
        "white" => Some((0xFF, 0xFF, 0xFF)),
        "black" => Some((0x10, 0x12, 0x16)),
        "blue" => Some((0x3B, 0x82, 0xF6)),
        "cyan" => Some((0x63, 0xE2, 0xFF)),
        "green" => Some((0x4A, 0xDE, 0x80)),
        "orange" => Some((0xFB, 0x92, 0x3C)),
        "pink" => Some((0xF4, 0x72, 0xB6)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_valid_fm_appearance() {
        assert_eq!(valid_fm_appearance("glass"), "glass");
        assert_eq!(valid_fm_appearance("opaque"), "opaque");
        assert_eq!(valid_fm_appearance("random"), "opaque");
    }

    #[test]
    fn test_valid_taskbar_glass() {
        assert_eq!(valid_taskbar_glass("pink"), "pink");
        assert_eq!(valid_taskbar_glass("invalid"), "default");
        assert!(TASKBAR_GLASSES.iter().any(|(id, label)| *id == "pink" && *label == "Pink Glass"));
    }
    
    #[test]
    fn test_valid_start_icon() {
        assert_eq!(valid_start_icon("mac"), "mac");
        assert_eq!(valid_start_icon("invalid"), "infinity");
        assert!(START_ICONS.iter().any(|(id, label)| *id == "mac" && *label == "Mac-style"));
    }

    #[test]
    fn test_parse_fm_glass_percent() {
        assert_eq!(parse_fm_glass_percent("0.82"), 82);
        assert_eq!(parse_fm_glass_percent("82"), 82);
        assert_eq!(parse_fm_glass_percent("0.95"), 95);
        assert_eq!(parse_fm_glass_percent("0.50"), 60); // clamped to range 60..=95 min
        assert_eq!(parse_fm_glass_percent("100"), 95);  // clamped to max 95
        assert_eq!(parse_fm_glass_percent("invalid"), 82);
        assert_eq!(parse_fm_glass_percent("NaN"), 82);
    }

    #[test]
    fn test_format_fm_glass_alpha() {
        assert_eq!(format_fm_glass_alpha(82), "0.82");
        assert_eq!(format_fm_glass_alpha(60), "0.60");
        assert_eq!(format_fm_glass_alpha(95), "0.95");
        assert_eq!(format_fm_glass_alpha(40), "0.60"); // clamped
        assert_eq!(parse_fm_glass_percent("1.5"), 95);
        assert_eq!(parse_fm_glass_percent("30"), 60);
    }

    #[test]
    fn test_normalize_path_entry_valid() {
        let home = Path::new("/home/test");
        assert_eq!(normalize_path_entry("@/bin", home).unwrap(), "/home/test/bin");
        assert_eq!(normalize_path_entry("@bin", home).unwrap(), "/home/test/bin");
        assert_eq!(normalize_path_entry("@", home).unwrap(), "/home/test");
        assert_eq!(normalize_path_entry("~/bin", home).unwrap(), "/home/test/bin");
        assert_eq!(normalize_path_entry("~", home).unwrap(), "/home/test");
        assert_eq!(normalize_path_entry("bin", home).unwrap(), "/home/test/bin");
        assert_eq!(
            normalize_path_entry(".local/bin", home).unwrap(),
            "/home/test/.local/bin"
        );
        assert_eq!(
            normalize_path_entry("./bin", home).unwrap(),
            "/home/test/bin"
        );
        assert_eq!(
            normalize_path_entry("/opt//bin/", home).unwrap(),
            "/opt/bin"
        );
        assert_eq!(
            normalize_path_entry("/opt/./bin", home).unwrap(),
            "/opt/bin"
        );
    }

    #[test]
    fn test_normalize_path_entry_rejects() {
        let home = Path::new("/home/test");
        assert!(normalize_path_entry("", home).is_err());
        assert!(normalize_path_entry("/opt:/bin", home).is_err());
        assert!(normalize_path_entry("/opt/my bin", home).is_err());
        assert!(normalize_path_entry("../bin", home).is_err());
        assert!(normalize_path_entry("bin/../etc", home).is_err());
        assert!(normalize_path_entry("~other/bin", home).is_err());
    }

    #[test]
    fn test_update_window_management_gaps_and_clamping() {
        let rc = "<labwc_config>\n  <margin><top>10</top></margin>\n  <gap>12</gap>\n  <desktops number=\"3\" />\n  <placeholder>@FOO@</placeholder>\n</labwc_config>\n";
        let out_on = update_window_management(rc, true, 30, true, 5);
        assert!(out_on.contains("<gap>24</gap>"));
        assert!(out_on.contains("<desktops number=\"4\" />"));
        assert!(out_on.contains("<margin><top>10</top></margin>"));
        assert!(out_on.contains("<placeholder>@FOO@</placeholder>"));

        let out_off = update_window_management(rc, false, 16, true, 2);
        assert!(out_off.contains("<gap>0</gap>"));
        assert!(out_off.contains("<desktops number=\"2\" />"));
    }

    #[test]
    fn test_update_window_management_workspaces_off_and_missing_tags() {
        let rc = "<labwc_config>\n  <gap>6</gap>\n  <desktops number=\"4\">\n    <popupTime>1000</popupTime>\n  </desktops>\n</labwc_config>\n";
        let out_ws_off = update_window_management(rc, true, 8, false, 4);
        assert!(out_ws_off.contains("<gap>8</gap>"));
        assert!(out_ws_off.contains("<desktops number=\"1\">"));
        assert!(out_ws_off.contains("</desktops>"));

        let missing = "<labwc_config>\n  <margin><left>4</left></margin>\n</labwc_config>\n";
        assert_eq!(update_window_management(missing, true, 8, true, 4), missing);
    }
}

fn safe_theme_name(theme: &str) -> String {
    let name: String = theme
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if name.is_empty() {
        "Adwaita".to_string()
    } else {
        name
    }
}

fn replace_first_gap(rc: &str, gap_val: u32) -> String {
    let Some(start) = rc.find("<gap>") else {
        return rc.to_string();
    };
    let after_open = start + "<gap>".len();
    let Some(rel_close) = rc[after_open..].find("</gap>") else {
        return rc.to_string();
    };
    let close_start = after_open + rel_close;
    let mut out = String::with_capacity(rc.len() + 8);
    out.push_str(&rc[..after_open]);
    out.push_str(&gap_val.to_string());
    out.push_str(&rc[close_start..]);
    out
}

fn replace_desktops_number(rc: &str, count_val: u32) -> String {
    let mut search_from = 0;
    while let Some(rel_pos) = rc[search_from..].find("<desktops") {
        let tag_start = search_from + rel_pos;
        let after_name = tag_start + "<desktops".len();
        let next_ch = rc[after_name..].chars().next();
        if matches!(next_ch, Some(c) if c.is_ascii_whitespace() || c == '/' || c == '>') {
            if let Some(rel_end) = rc[after_name..].find('>') {
                let tag_end = after_name + rel_end;
                let open_tag = &rc[tag_start..=tag_end];
                if let Some(num_pos) = open_tag.find("number=\"") {
                    let val_start = tag_start + num_pos + "number=\"".len();
                    if let Some(rel_quote) = rc[val_start..tag_end].find('"') {
                        let val_end = val_start + rel_quote;
                        let mut out = String::with_capacity(rc.len() + 4);
                        out.push_str(&rc[..val_start]);
                        out.push_str(&count_val.to_string());
                        out.push_str(&rc[val_end..]);
                        return out;
                    }
                }
            }
        }
        search_from = after_name;
    }
    rc.to_string()
}

fn update_window_management(
    rc: &str,
    gaps_enabled: bool,
    gap_px: u32,
    workspaces_enabled: bool,
    workspace_count: u32,
) -> String {
    let gap_val = if gaps_enabled { gap_px.clamp(0, 24) } else { 0 };
    let count_val = if workspaces_enabled {
        workspace_count.clamp(2, 4)
    } else {
        1
    };
    let after_gap = replace_first_gap(rc, gap_val);
    replace_desktops_number(&after_gap, count_val)
}

fn cursor_source_dir(theme: &str) -> Option<std::path::PathBuf> {
    let home = home_dir();
    let candidates = [
        home.join(".local/share/icons").join(theme).join("cursors"),
        home.join(".icons").join(theme).join("cursors"),
        std::path::PathBuf::from("/usr/share/icons")
            .join(theme)
            .join("cursors"),
        std::path::PathBuf::from("/usr/share/pixmaps")
            .join(theme)
            .join("cursors"),
        std::path::PathBuf::from("/usr/share/cursors/xorg-x11")
            .join(theme)
            .join("cursors"),
    ];
    candidates.into_iter().find(|p| p.is_dir())
}

fn read_le_u32(data: &[u8], off: usize) -> Option<u32> {
    let b = data.get(off..off + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Recolour every Xcursor image chunk while keeping the alpha channel. The
/// shading (dark outline, bright edge) is preserved: each pixel keeps its
/// luminance and takes the target hue. Unknown chunks are copied unchanged.
fn recolor_xcursor(data: &[u8], rgb: (u8, u8, u8)) -> Vec<u8> {
    let mut out = data.to_vec();
    if data.len() < 16 || read_le_u32(data, 0) != Some(0x7275_6358) {
        return out;
    }
    let ntoc = read_le_u32(data, 12).unwrap_or(0) as usize;
    for i in 0..ntoc {
        let toc = 16 + i * 12;
        let ctype = match read_le_u32(data, toc) {
            Some(v) => v,
            None => break,
        };
        if ctype != 0xfffd_0002 {
            continue;
        }
        let pos = match read_le_u32(data, toc + 8) {
            Some(v) => v as usize,
            None => continue,
        };
        let width = match read_le_u32(data, pos + 16) {
            Some(v) => v as usize,
            None => continue,
        };
        let height = match read_le_u32(data, pos + 20) {
            Some(v) => v as usize,
            None => continue,
        };
        let pix_off = pos + 36;
        let count = width.saturating_mul(height);
        if count == 0 {
            continue;
        }
        let Some(end) = pix_off.checked_add(count.saturating_mul(4)) else {
            continue;
        };
        if end > data.len() {
            continue;
        }
        for j in 0..count {
            let o = pix_off + j * 4;
            let px = u32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
            let a = px >> 24;
            if a == 0 {
                continue;
            }
            let ur = ((px >> 16) & 0xff) * 255 / a;
            let ug = ((px >> 8) & 0xff) * 255 / a;
            let ub = (px & 0xff) * 255 / a;
            let lum = (0.2126 * ur as f32 + 0.7152 * ug as f32 + 0.0722 * ub as f32) / 255.0;
            let shade = 0.25 + 0.75 * lum.clamp(0.0, 1.0);
            let nr = (rgb.0 as f32 * shade).round().clamp(0.0, 255.0) as u32;
            let ng = (rgb.1 as f32 * shade).round().clamp(0.0, 255.0) as u32;
            let nb = (rgb.2 as f32 * shade).round().clamp(0.0, 255.0) as u32;
            let npx = (a << 24) | ((nr * a / 255) << 16) | ((ng * a / 255) << 8) | (nb * a / 255);
            out[o..o + 4].copy_from_slice(&npx.to_le_bytes());
        }
    }
    out
}

/// Return the theme name to give XCURSOR_THEME / GTK / gsettings. For a
/// colour other than "default" this creates ~/.local/share/icons/
/// Infinity-<theme>-<colour> from the base theme once; if the base theme is
/// missing or the copy fails, the plain theme name is used.
fn ensure_cursor_theme(theme: &str, color: &str) -> String {
    let base = safe_theme_name(theme);
    let Some(rgb) = cursor_rgb(color) else {
        return base;
    };
    let Some(src) = cursor_source_dir(theme).or_else(|| cursor_source_dir(&base)) else {
        return base;
    };
    let gen = format!("Infinity-{base}-{color}");
    let icons_dir = home_dir().join(".local/share/icons");
    let dest_root = icons_dir.join(&gen);
    if dest_root.join("cursors").is_dir() {
        return gen;
    }
    let tmp = icons_dir.join(format!(".{gen}.tmp"));
    let _ = fs::remove_dir_all(&tmp);
    let dest = tmp.join("cursors");
    if fs::create_dir_all(&dest).is_err() {
        return base;
    }
    if let Ok(entries) = fs::read_dir(&src) {
        for entry in entries.flatten() {
            let from = entry.path();
            let to = dest.join(entry.file_name());
            let Ok(ft) = entry.file_type() else { continue };
            if ft.is_symlink() {
                if let Ok(target) = fs::read_link(&from) {
                    let _ = std::os::unix::fs::symlink(target, &to);
                }
            } else if ft.is_file() {
                if let Ok(bytes) = fs::read(&from) {
                    let colored = if bytes.starts_with(b"Xcur") {
                        recolor_xcursor(&bytes, rgb)
                    } else {
                        bytes
                    };
                    let _ = fs::write(&to, colored);
                }
            }
        }
    }
    if let Some(theme_dir) = src.parent() {
        if let Ok(index) = fs::read(theme_dir.join("index.theme")) {
            let _ = fs::write(tmp.join("index.theme"), index);
        }
    }
    let _ = fs::remove_dir_all(&dest_root);
    if fs::rename(&tmp, &dest_root).is_err() {
        let _ = fs::remove_dir_all(&tmp);
        return base;
    }
    gen
}

/// Add or replace the <libinput> block in labwc rc.xml.
///
/// Categories follow labwc 0.9: `touchpad` matches laptop trackpads (this is
/// where tap-to-click applies), `non-touch` matches mice and `touch` would
/// only match touchscreens/drawing tablets.
fn update_libinput(rc: &str, natural: bool, tap: bool) -> String {
    let yn = |v: bool| if v { "yes" } else { "no" };
    let block = format!(
        "  <libinput>\n    <device>\n      <naturalScroll>{n}</naturalScroll>\n    </device>\n    <device category=\"touchpad\">\n      <naturalScroll>{n}</naturalScroll>\n      <tap>{t}</tap>\n      <tapAndDrag>yes</tapAndDrag>\n      <dragLock>no</dragLock>\n      <disableWhileTyping>yes</disableWhileTyping>\n    </device>\n    <device category=\"non-touch\">\n      <naturalScroll>{n}</naturalScroll>\n    </device>\n  </libinput>\n",
        n = yn(natural),
        t = yn(tap)
    );
    if let Some(start) = rc.find("<libinput>") {
        if let Some(rel_end) = rc[start..].find("</libinput>") {
            let end = start + rel_end + "</libinput>".len();
            let mut out = String::new();
            out.push_str(&rc[..start]);
            out.push_str(block.trim_end());
            out.push_str(&rc[end..]);
            return out;
        }
    }
    if let Some(pos) = rc
        .rfind("</labwc_config>")
        .or_else(|| rc.rfind("</openbox_config>"))
    {
        format!("{}{}{}", &rc[..pos], block, &rc[pos..])
    } else {
        rc.to_string()
    }
}

impl eframe::App for SettingsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.sync_card_style();
        // First click on the titlebar close X closes the whole app.
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.poll_job();
        self.poll_wallpaper();
        self.poll_account();
        let dropped: Vec<PathBuf> = ctx
            .input(|i| i.raw.dropped_files.clone())
            .into_iter()
            .filter_map(|f| f.path)
            .collect();
        if let Some(path) = dropped.into_iter().next() {
            self.start_wallpaper_apply(path.to_string_lossy().into_owned());
        }
        if let Some(scale) = self.pending_scale.take() {
            ctx.set_zoom_factor(scale.clamp(0.75, 2.0));
        }
        ctx.request_repaint_after(Duration::from_millis(750));

        egui::SidePanel::left("settings-sidebar")
            .exact_width(if self.sidebar_compact { 68.0 } else { 236.0 })
            .frame(
                egui::Frame::none()
                    .fill(palette().sidebar)
                    .inner_margin(Margin::symmetric(12.0, 8.0)),
            )
            .show(ctx, |ui| {
                self.sidebar(ui);
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(palette().canvas)
                    .inner_margin(Margin::symmetric(26.0, 22.0)),
            )
            .show(ctx, |ui| {
                if !self.status.is_empty() {
                    egui::Frame::none()
                        .fill(if palette().light {
                            Color32::from_rgb(0xDC, 0xE3, 0xF0)
                        } else {
                            Color32::from_rgb(0x1D, 0x2B, 0x40)
                        })
                        .rounding(Rounding::same(7.0))
                        .inner_margin(Margin::symmetric(12.0, 8.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(&self.status).size(12.0).color(if palette().light { ACCENT_BLUE } else { ACCENT }));
                        });
                    ui.add_space(8.0);
                }
                egui::ScrollArea::vertical()
                    .id_salt("settings-content-scroll")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .show(ui, |ui| {
                        match self.section {
                            Section::System => self.draw_system(ui),
                            Section::Personalization => self.draw_personalization(ui),
                            Section::Network => self.draw_network(ui),
                            Section::Devices => self.draw_devices(ui),
                            Section::Apps => self.draw_apps(ui),
                            Section::PathEnvironment => self.draw_path_environment(ui),
                            Section::Accounts => self.draw_accounts(ui),
                            Section::TimeLanguage => self.draw_time_language(ui),
                            Section::Keyboard => self.draw_keyboard(ui),
                            Section::Mouse => self.draw_mouse(ui),
                            Section::Privacy => self.draw_privacy(ui),
                            Section::Firewall => self.draw_firewall(ui),
                            Section::About => self.draw_about(ui),
                        }
                        ui.add_space(24.0);
                    });
            });
    }
}

fn main() -> eframe::Result<()> {
    // `infinity-settings --personalization` opens straight on the wallpaper and
    // theme page (used by the desktop "Change wallpaper" menu entry).
    let args: Vec<String> = std::env::args().skip(1).collect();
    let section = if args
        .iter()
        .any(|a| a == "--personalization" || a == "personalization")
    {
        Section::Personalization
    } else if args.iter().any(|a| a == "--path" || a == "path") {
        Section::PathEnvironment
    } else {
        Section::System
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Settings")
            .with_app_id("infinity-settings")
            .with_inner_size([1080.0, 720.0])
            .with_min_inner_size([820.0, 560.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Settings",
        options,
        Box::new(move |cc| Ok(Box::new(SettingsApp::new(cc, section)))),
    )
}
