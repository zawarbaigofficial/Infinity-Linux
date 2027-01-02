// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Infinity OS Contributors
//! Real system state for the Infinity desktop: settings, battery, clock.
#![allow(float_literal_f32_fallback)]

use std::collections::BTreeMap;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::Color32;

extern "C" {
    fn tzset();
}

/// Home folder of the desktop user (live: /home/live, installed: /home/<name>).
pub fn home_dir() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    if !home.is_empty() && home != "/root" {
        return home;
    }
    // Match infinity-control: real uid's passwd home, never assume "live"
    // (installed user != live would read a different settings.conf).
    let uid = unsafe { libc::getuid() };
    if let Ok(passwd) = fs::read_to_string("/etc/passwd") {
        for line in passwd.lines() {
            let f: Vec<&str> = line.split(':').collect();
            if f.len() > 5 && f[2].parse::<u32>().ok() == Some(uid) && !f[5].is_empty() {
                return f[5].to_string();
            }
        }
    }
    "/home/live".to_string()
}

pub fn config_file() -> String {
    format!("{}/.config/infinity-desktop/settings.conf", home_dir())
}

#[derive(Clone)]
pub struct DesktopPrefs {
    pub taskbar_glass: String,
    pub start_icon: String,
    pub start_icon_custom: String,
    pub tray_hidden: Vec<String>,
    pub tray_overflow: bool,
    pub wallpaper: String,
    pub accent: Color32,
    pub timezone: String,
    pub clock_24h: bool,
    /// UI scale in percent (100 = normal, 125 = 125%%). Applied to egui apps.
    pub ui_scale: u32,
    /// Taskbar layout: "center" (Windows 11) or "left".
    pub taskbar_align: String,
    /// Colour mode: "dark" (default) or "light". The taskbar, its popups
    /// and (through Settings) GTK/libadwaita apps follow this.
    pub theme_mode: String,
    pub taskbar_style: String,
    pub search_visible: bool,
    pub theme_desktop: String,
    pub theme_taskbar: String,
    pub theme_menus: String,
    pub start_menu_expanded: bool,
    /// Wallpaper fit: fill|fit|stretch|center|tile (default fill).
    pub wallpaper_fit: String,
    /// Wallpaper dim overlay, 0..=80 percent black.
    pub wallpaper_dim: u32,
    /// Poster frame for live/slideshow/colour wallpaper ("" = none).
    pub wallpaper_poster: String,
    /// Live wallpaper frame rate, 5..=30.
    pub wallpaper_live_fps: u32,
    pub wallpaper_pause_battery: bool,
    pub wallpaper_pause_fullscreen: bool,
    /// Slideshow rotation period in minutes, 1..=1440.
    pub wallpaper_slideshow_mins: u32,
}

impl DesktopPrefs {
    pub fn light(&self) -> bool {
        self.theme_mode == "light"
    }

    pub fn smooth(&self) -> bool {
        self.taskbar_style == "smooth"
    }

    pub fn desktop_light(&self) -> bool {
        match self.theme_desktop.as_str() {
            "system" => self.light(),
            "light" => true,
            _ => false,
        }
    }

    pub fn taskbar_light(&self) -> bool {
        match self.theme_taskbar.as_str() {
            "system" => self.light(),
            "light" => true,
            _ => false,
        }
    }

    pub fn menus_light(&self) -> bool {
        match self.theme_menus.as_str() {
            "system" => self.light(),
            "light" => true,
            _ => false,
        }
    }

    /// True when `app_id` is hidden from the taskbar by the tray overflow
    /// popup ("Hidden icons").
    pub fn tray_is_hidden(&self, app_id: &str) -> bool {
        !app_id.is_empty() && self.tray_hidden.iter().any(|k| k == app_id)
    }
}

fn accent_color(name: &str) -> Color32 {
    match name {
        "blue" => Color32::from_rgb(0x3B, 0x82, 0xF6),
        "purple" => Color32::from_rgb(0xA7, 0x7B, 0xFF),
        "green" => Color32::from_rgb(0x4A, 0xDE, 0x80),
        "orange" => Color32::from_rgb(0xFB, 0x92, 0x3C),
        "pink" => Color32::from_rgb(0xF4, 0x72, 0xB6),
        _ => Color32::from_rgb(0x63, 0xE2, 0xFF),
    }
}

impl Default for DesktopPrefs {
    fn default() -> Self {
        Self {
            taskbar_glass: "default".to_string(),
            start_icon: "infinity".to_string(),
            start_icon_custom: String::new(),
            tray_hidden: Vec::new(),
            tray_overflow: true,
            wallpaper: "bloom".to_string(),
            accent: accent_color("cyan"),
            timezone: String::new(),
            clock_24h: true,
            ui_scale: 100,
            taskbar_align: "center".to_string(),
            theme_mode: "dark".to_string(),
            taskbar_style: "smooth".to_string(),
            search_visible: true,
            theme_desktop: "system".to_string(),
            theme_taskbar: "system".to_string(),
            theme_menus: "system".to_string(),
            start_menu_expanded: false,
            wallpaper_fit: "fill".to_string(),
            wallpaper_dim: 0,
            wallpaper_poster: String::new(),
            wallpaper_live_fps: 15,
            wallpaper_pause_battery: true,
            wallpaper_pause_fullscreen: true,
            wallpaper_slideshow_mins: 15,
        }
    }
}

pub fn normalize_taskbar_style(val: Option<&str>) -> String {
    match val.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("classic") => "classic".to_string(),
        _ => "smooth".to_string(),
    }
}

/// Normalized taskbar glass style: default|transparent|pink|blue|white|dark|purple|mint.
pub fn normalize_taskbar_glass(val: Option<&str>) -> String {
    match val.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("transparent") => "transparent".to_string(),
        Some("pink") => "pink".to_string(),
        Some("blue") => "blue".to_string(),
        Some("white") => "white".to_string(),
        Some("dark") => "dark".to_string(),
        Some("purple") => "purple".to_string(),
        Some("mint") => "mint".to_string(),
        _ => "default".to_string(),
    }
}

/// Normalized start icon style: infinity|mac|windows11|custom.
pub fn normalize_start_icon(val: Option<&str>) -> String {
    match val.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("mac") => "mac".to_string(),
        Some("windows11") => "windows11".to_string(),
        Some("custom") => "custom".to_string(),
        _ => "infinity".to_string(),
    }
}

/// Parse a comma-separated app_id list (tray_hidden). Empty/None = none.
pub fn parse_tray_hidden(val: Option<&str>) -> Vec<String> {
    val.unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_normalize() {
        assert_eq!(normalize_taskbar_style(Some("classic")), "classic");
        assert_eq!(normalize_taskbar_style(Some("  CLASSIC  ")), "classic");
        assert_eq!(normalize_taskbar_style(Some("smooth")), "smooth");
        assert_eq!(normalize_taskbar_style(Some("unknown")), "smooth");
        assert_eq!(normalize_taskbar_style(None), "smooth");
    }
    #[test]
    fn test_normalize_glass() {
        assert_eq!(normalize_taskbar_glass(Some("pink")), "pink");
        assert_eq!(normalize_taskbar_glass(Some(" WHITE ")), "white");
        assert_eq!(normalize_taskbar_glass(Some("mint")), "mint");
        assert_eq!(normalize_taskbar_glass(Some("unknown")), "default");
        assert_eq!(normalize_taskbar_glass(Some("")), "default");
        assert_eq!(normalize_taskbar_glass(None), "default");
    }
    #[test]
    fn test_normalize_start_icon() {
        assert_eq!(normalize_start_icon(Some("mac")), "mac");
        assert_eq!(normalize_start_icon(Some("Windows11")), "windows11");
        assert_eq!(normalize_start_icon(Some("custom")), "custom");
        assert_eq!(normalize_start_icon(Some("nope")), "infinity");
        assert_eq!(normalize_start_icon(None), "infinity");
    }
    #[test]
    fn test_parse_tray_hidden() {
        assert!(parse_tray_hidden(None).is_empty());
        assert!(parse_tray_hidden(Some("")).is_empty());
        assert_eq!(
            parse_tray_hidden(Some("foo.bar, baz.qux ,,quux")),
            vec!["foo.bar", "baz.qux", "quux"]
        );
    }

    #[test]
    fn test_sanitize_and_resolve_display_name() {
        assert_eq!(sanitize_display_name("  Alice Smith  "), Some("Alice Smith".to_string()));
        assert_eq!(sanitize_display_name(""), None);
        assert_eq!(sanitize_display_name("   "), None);
        assert_eq!(sanitize_display_name("Bad:Name"), None);
        assert_eq!(sanitize_display_name("Bad,Name"), None);
        assert_eq!(sanitize_display_name("Bad\nName"), None);
        assert_eq!(sanitize_display_name(&"a".repeat(65)), None);
        assert_eq!(
            resolve_display_name(Some("Custom Name"), "Gecos Name,Room,123", "jdoe"),
            "Custom Name"
        );
        assert_eq!(
            resolve_display_name(Some("Bad:Name"), "Gecos Name,Room,123", "jdoe"),
            "Gecos Name"
        );
        assert_eq!(
            resolve_display_name(None, ",Room,123", "jdoe"),
            "jdoe"
        );
    }
}

pub fn sanitize_display_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 64 {
        return None;
    }
    if trimmed.chars().any(|c| c.is_control() || c == ':' || c == ',') {
        return None;
    }
    Some(trimmed.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserIdentity {
    pub username: String,
    pub display_name: String,
    pub home: String,
    pub avatar_path: Option<std::path::PathBuf>,
}

pub fn resolve_display_name(config: Option<&str>, gecos: &str, username: &str) -> String {
    if let Some(name) = config.and_then(sanitize_display_name) {
        return name;
    }
    let gecos_first = gecos.split(',').next().unwrap_or("");
    if let Some(name) = sanitize_display_name(gecos_first) {
        return name;
    }
    username.to_string()
}

fn expand_home_tilde_str(raw: &str, home: &str) -> std::path::PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return std::path::PathBuf::from(home);
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return std::path::PathBuf::from(home).join(rest);
    }
    std::path::PathBuf::from(trimmed)
}

pub fn user_identity() -> UserIdentity {
    let fallback_home = home_dir();
    let uid = unsafe { libc::getuid() };
    let mut found_name: Option<String> = None;
    let mut found_gecos: String = String::new();
    let mut found_home: Option<String> = None;

    if let Ok(passwd) = fs::read_to_string("/etc/passwd") {
        for line in passwd.lines() {
            let f: Vec<&str> = line.split(':').collect();
            if f.len() > 5 && !f[0].is_empty() && f[2].parse::<u32>().ok() == Some(uid) {
                found_name = Some(f[0].to_string());
                found_gecos = f[4].to_string();
                if !f[5].is_empty() {
                    found_home = Some(f[5].to_string());
                }
                break;
            }
        }
    }

    let username = found_name.unwrap_or_else(|| "live".to_string());
    let home = found_home.unwrap_or(fallback_home);

    let cfg_display = setting_value("display_name");
    let display_name = resolve_display_name(cfg_display.as_deref(), &found_gecos, &username);

    let mut avatar_path: Option<std::path::PathBuf> = None;
    if let Some(cfg_avatar) = setting_value("avatar")
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let candidate = expand_home_tilde_str(cfg_avatar, &home);
        if candidate.is_file() {
            avatar_path = Some(candidate);
        }
    }
    if avatar_path.is_none() {
        let base_home = std::path::PathBuf::from(&home);
        let face = base_home.join(".face");
        if face.is_file() {
            avatar_path = Some(face);
        } else {
            let face_icon = base_home.join(".face.icon");
            if face_icon.is_file() {
                avatar_path = Some(face_icon);
            }
        }
    }

    UserIdentity {
        username,
        display_name,
        home,
        avatar_path,
    }
}

/// Read one raw `key=value` from settings.conf.
pub fn setting_value(key: &str) -> Option<String> {
    let text = fs::read_to_string(config_file()).ok()?;
    text.lines().find_map(|line| {
        let (k, v) = line.split_once('=')?;
        (k.trim() == key).then(|| v.trim().to_string())
    })
}

/// Update one key in settings.conf, preserving every other line. The write
/// is atomic (temp file + rename in the same directory) so a crash mid-write
/// cannot truncate the user's settings. Keys/values with newlines or `=`
/// in the key are rejected.
pub fn set_setting(key: &str, value: &str) -> bool {
    if key.is_empty()
        || key.contains(|c: char| c == '=' || c.is_whitespace())
        || value.contains(['\n', '\r'])
    {
        return false;
    }
    let file = config_file();
    let mut lines: Vec<String> = fs::read_to_string(&file)
        .map(|t| t.lines().map(str::to_string).collect())
        .unwrap_or_default();
    let mut replaced = false;
    for line in &mut lines {
        if let Some((k, _)) = line.split_once('=') {
            if k.trim() == key {
                *line = format!("{key}={value}");
                replaced = true;
            }
        }
    }
    if !replaced {
        lines.push(format!("{key}={value}"));
    }
    let Some(parent) = std::path::Path::new(&file).parent() else {
        return false;
    };
    if fs::create_dir_all(parent).is_err() {
        return false;
    }
    let tmp = format!("{file}.tmp-{}", std::process::id());
    if fs::write(&tmp, lines.join("\n") + "\n").is_err() {
        return false;
    }
    fs::rename(&tmp, &file).is_ok()
}

pub fn load_prefs() -> DesktopPrefs {
    let mut map = BTreeMap::new();
    if let Ok(text) = fs::read_to_string(config_file()) {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                map.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }
    let timezone = map.get("timezone").cloned().unwrap_or_default();
    let accent_name = map
        .get("accent")
        .cloned()
        .unwrap_or_else(|| "cyan".to_string());
    let taskbar_style = normalize_taskbar_style(map.get("taskbar_style").map(|s| s.as_str()));
    let taskbar_glass = normalize_taskbar_glass(map.get("taskbar_glass").map(|s| s.as_str()));
    let start_icon = normalize_start_icon(map.get("start_icon").map(|s| s.as_str()));
    let tray_hidden = parse_tray_hidden(map.get("tray_hidden").map(|s| s.as_str()));
    let tray_overflow = map
        .get("tray_overflow")
        .map(|v| {
            let s = v.to_lowercase();
            !(s == "false" || s == "0" || s == "no")
        })
        .unwrap_or(true);
    let search_visible = map
        .get("search_visible")
        .map(|v| {
            let s = v.to_lowercase();
            !(s == "false" || s == "0" || s == "no")
        })
        .unwrap_or(true);
    let theme_desktop = map
        .get("theme_desktop")
        .cloned()
        .filter(|v| v == "system" || v == "dark" || v == "light")
        .unwrap_or_else(|| "system".to_string());
    let theme_taskbar = map
        .get("theme_taskbar")
        .cloned()
        .filter(|v| v == "system" || v == "dark" || v == "light")
        .unwrap_or_else(|| "system".to_string());
    let theme_menus = map
        .get("theme_menus")
        .cloned()
        .filter(|v| v == "system" || v == "dark" || v == "light")
        .unwrap_or_else(|| "system".to_string());
    DesktopPrefs {
        taskbar_glass,
        start_icon,
        start_icon_custom: map
            .get("start_icon_custom")
            .cloned()
            .unwrap_or_default()
            .trim()
            .to_string(),
        tray_hidden,
        tray_overflow,
        wallpaper: map
            .get("wallpaper")
            .cloned()
            .unwrap_or_else(|| "bloom".to_string()),
        accent: accent_color(&accent_name),
        timezone,
        clock_24h: map.get("clock_24h").map(|v| v != "false").unwrap_or(true),
        ui_scale: map
            .get("ui_scale")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(100)
            .clamp(75, 200),
        taskbar_align: map
            .get("taskbar_align")
            .cloned()
            .unwrap_or_else(|| "center".to_string()),
        theme_mode: if map.get("theme_mode").map(String::as_str) == Some("light") {
            "light".to_string()
        } else {
            "dark".to_string()
        },
        taskbar_style,
        search_visible,
        theme_desktop,
        theme_taskbar,
        theme_menus,
        start_menu_expanded: map.get("start_menu_expanded")
            .map(|v| v == "true" || v == "1" || v == "yes")
            .unwrap_or(false),
        wallpaper_fit: map
            .get("wallpaper_fit")
            .filter(|v| ["fill", "fit", "stretch", "center", "tile"].contains(&v.as_str()))
            .cloned()
            .unwrap_or_else(|| "fill".into()),
        wallpaper_dim: map
            .get("wallpaper_dim")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
            .min(80),
        wallpaper_poster: map.get("wallpaper_poster").cloned().unwrap_or_default(),
        wallpaper_live_fps: map
            .get("wallpaper_live_fps")
            .and_then(|v| v.parse().ok())
            .unwrap_or(15)
            .clamp(5, 30),
        wallpaper_pause_battery: map
            .get("wallpaper_pause_battery")
            .map(|v| v != "false")
            .unwrap_or(true),
        wallpaper_pause_fullscreen: map
            .get("wallpaper_pause_fullscreen")
            .map(|v| v != "false")
            .unwrap_or(true),
        wallpaper_slideshow_mins: map
            .get("wallpaper_slideshow_mins")
            .and_then(|v| v.parse().ok())
            .unwrap_or(15)
            .clamp(1, 1440),
    }
}

/// Preferred mode of the first connected DRM output, for example "1366 × 768".
pub fn screen_mode() -> String {
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        for entry in entries.flatten() {
            let dir = entry.path();
            let status = fs::read_to_string(dir.join("status")).unwrap_or_default();
            if status.trim() != "connected" {
                continue;
            }
            let modes = fs::read_to_string(dir.join("modes")).unwrap_or_default();
            if let Some(mode) = modes.lines().next() {
                if let Some((w, h)) = mode.trim().split_once('x') {
                    if w.parse::<u32>().ok().filter(|v| *v >= 640).is_some()
                        && h.parse::<u32>().ok().filter(|v| *v >= 480).is_some()
                    {
                        return format!("{w} × {h}");
                    }
                }
            }
        }
    }
    "Display".to_string()
}

pub struct BatteryInfo {
    pub percent: Option<u32>,
    pub status: String,
    pub detail: String,
}

fn read_number(path: &std::path::Path) -> Option<f64> {
    fs::read_to_string(path).ok()?.trim().parse::<f64>().ok()
}

/// Read the real battery state from sysfs. Returns None when the machine has
/// no battery (a desktop or a VM on AC power).
pub fn battery_info() -> Option<BatteryInfo> {
    let entries = fs::read_dir("/sys/class/power_supply").ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("BAT") {
            continue;
        }
        let dir = entry.path();
        let mut percent = read_number(&dir.join("capacity")).map(|v| v.round() as u32);
        if percent.is_none() {
            let now = read_number(&dir.join("energy_now"))
                .or_else(|| read_number(&dir.join("charge_now")));
            let full = read_number(&dir.join("energy_full"))
                .or_else(|| read_number(&dir.join("charge_full")));
            if let (Some(now), Some(full)) = (now, full) {
                if full > 0.0 {
                    percent = Some(((now / full) * 100.0).round().clamp(0.0, 100.0) as u32);
                }
            }
        }
        let percent = percent?;
        let status = fs::read_to_string(dir.join("status"))
            .unwrap_or_else(|_| "Unknown".to_string())
            .trim()
            .to_string();
        let power = read_number(&dir.join("power_now"))
            .or_else(|| read_number(&dir.join("current_now")));
        let energy = read_number(&dir.join("energy_now"))
            .or_else(|| read_number(&dir.join("charge_now")));
        let energy_full = read_number(&dir.join("energy_full"))
            .or_else(|| read_number(&dir.join("charge_full")));
        let mut detail = format!("{percent}% · {status}");
        if let (Some(power), Some(energy)) = (power, energy) {
            if power > 0.0 && status.eq_ignore_ascii_case("Discharging") {
                let hours = energy / power;
                detail.push_str(&format!(" · {:.0}h {:02}m left", hours.floor(), ((hours.fract()) * 60.0) as u32));
            } else if power > 0.0 && status.eq_ignore_ascii_case("Charging") {
                if let Some(full) = energy_full {
                    let hours = ((full - energy).max(0.0)) / power;
                    detail.push_str(&format!(" · {:.0}h {:02}m to full", hours.floor(), ((hours.fract()) * 60.0) as u32));
                }
            }
        }
        let ac = fs::read_dir("/sys/class/power_supply")
            .ok()
            .map(|it| {
                it.flatten().any(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    (n.starts_with("AC") || n.starts_with("ADP"))
                        && fs::read_to_string(e.path().join("online"))
                            .map(|v| v.trim() == "1")
                            .unwrap_or(false)
                })
            })
            .unwrap_or(false);
        if ac && status.eq_ignore_ascii_case("Full") {
            detail = format!("{percent}% · Plugged in · Fully charged");
        }
        return Some(BatteryInfo {
            percent: Some(percent),
            status,
            detail,
        });
    }
    None
}

pub fn clock_strings(prefs: &DesktopPrefs) -> (String, String) {
    if !prefs.timezone.is_empty() && prefs.timezone != "Etc/UTC" {
        if let Ok(zone) = std::ffi::CString::new(prefs.timezone.as_str()) {
            unsafe {
                libc::setenv(b"TZ\0".as_ptr() as *const i8, zone.as_ptr(), 1);
                tzset();
            }
        }
    } else {
        unsafe {
            libc::unsetenv(b"TZ\0".as_ptr() as *const i8);
            tzset();
        }
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ok = unsafe { !libc::localtime_r(&secs, &mut tm).is_null() };
    if !ok {
        return ("--:--".to_string(), String::new());
    }
    let weekdays = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = months.get(tm.tm_mon as usize).copied().unwrap_or("Jan");
    let weekday = weekdays.get(tm.tm_wday as usize).copied().unwrap_or("Sun");
    let clock = if prefs.clock_24h {
        format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
    } else {
        let h = if tm.tm_hour % 12 == 0 { 12 } else { tm.tm_hour % 12 };
        format!("{h}:{:02} {}", tm.tm_min, if tm.tm_hour < 12 { "AM" } else { "PM" })
    };
    (clock, format!("{weekday}, {month} {:02}", tm.tm_mday))
}
