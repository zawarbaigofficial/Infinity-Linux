// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Infinity OS Contributors
//! Shared helpers for Infinity Settings and the other Infinity control apps.
#![allow(float_literal_f32_fallback)]

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use eframe::egui::{
    self, Color32, FontFamily, FontId, Margin, RichText, Rounding, Shadow, Stroke, TextStyle, Vec2,
};

pub const CANVAS: Color32 = Color32::from_rgb(0x0F, 0x11, 0x17);
pub const SURFACE: Color32 = Color32::from_rgb(0x18, 0x1B, 0x24);
pub const ELEVATED: Color32 = Color32::from_rgb(0x22, 0x26, 0x34);
pub const HOVER: Color32 = Color32::from_rgb(0x2A, 0x30, 0x44);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x12, 0x15, 0x1E);
pub const BORDER: Color32 = Color32::from_rgba_premultiplied(28, 28, 28, 28);
pub const TEXT: Color32 = Color32::from_rgb(0xE6, 0xEC, 0xF5);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x9A, 0xA4, 0xB8);
pub const ACCENT: Color32 = Color32::from_rgb(0x63, 0xE2, 0xFF);
pub const ACCENT_BLUE: Color32 = Color32::from_rgb(0x3B, 0x82, 0xF6);
pub const ACCENT_GREEN: Color32 = Color32::from_rgb(0x4A, 0xDE, 0x80);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(0xFB, 0xBF, 0x24);
pub const ACCENT_RED: Color32 = Color32::from_rgb(0xF8, 0x71, 0x71);

/// Version string shown in Settings. Must match `RELEASE` and the Cargo
/// workspace version (`1.0.0-beta`).
pub const OS_VERSION_NAME: &str = "Infinity Linux 1.0 Beta";
pub const OS_VERSION_NUMBER: &str = "1.0.0-beta";

pub fn config_dir() -> PathBuf {
    home_dir().join(".config/infinity-desktop")
}

pub fn config_file() -> PathBuf {
    config_dir().join("settings.conf")
}

pub fn home_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    if !home.is_empty() && home != "/root" {
        return PathBuf::from(home);
    }
    // Fall back to the real uid's /etc/passwd home, never a hardcoded path.
    let uid = unsafe { libc::getuid() };
    if let Ok(passwd) = fs::read_to_string("/etc/passwd") {
        for line in passwd.lines() {
            let mut fields = line.split(':');
            let name = fields.next().unwrap_or("");
            let _pass = fields.next();
            let id = fields.next().unwrap_or("");
            let _gid = fields.next();
            let _gecos = fields.next();
            let dir = fields.next().unwrap_or("");
            if !name.is_empty() && id.parse::<u32>().ok() == Some(uid) && !dir.is_empty() {
                return PathBuf::from(dir);
            }
        }
    }
    PathBuf::from("/home/live")
}

static SETTINGS_LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static CARD_CORNER_RADIUS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(16);
static CARD_OPACITY_PCT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(92);
static CARD_ACCENT_RGB: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x0063_E2FF);

pub fn light_mode() -> bool {
    SETTINGS_LIGHT.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_light_mode(light: bool) {
    SETTINGS_LIGHT.store(light, std::sync::atomic::Ordering::Relaxed);
}

fn pack_rgb(c: Color32) -> u32 {
    ((c.r() as u32) << 16) | ((c.g() as u32) << 8) | (c.b() as u32)
}

fn unpack_rgb(v: u32) -> Color32 {
    Color32::from_rgb(((v >> 16) & 0xFF) as u8, ((v >> 8) & 0xFF) as u8, (v & 0xFF) as u8)
}

fn blend_color(base: Color32, target: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| -> u8 {
        ((a as f32) * (1.0 - t) + (b as f32) * t).round().clamp(0.0, 255.0) as u8
    };
    Color32::from_rgba_unmultiplied(
        mix(base.r(), target.r()),
        mix(base.g(), target.g()),
        mix(base.b(), target.b()),
        base.a(),
    )
}

pub fn set_card_style(corner_radius: u32, card_opacity: u32, accent: Color32) {
    use std::sync::atomic::Ordering::Relaxed;
    CARD_CORNER_RADIUS.store(corner_radius.clamp(0, 24), Relaxed);
    CARD_OPACITY_PCT.store(card_opacity.clamp(55, 100), Relaxed);
    CARD_ACCENT_RGB.store(pack_rgb(accent), Relaxed);
}

pub fn card_style() -> (f32, u32, Color32) {
    use std::sync::atomic::Ordering::Relaxed;
    let r = CARD_CORNER_RADIUS.load(Relaxed).clamp(0, 24) as f32;
    let op = CARD_OPACITY_PCT.load(Relaxed).clamp(55, 100);
    let raw = CARD_ACCENT_RGB.load(Relaxed);
    let accent = if raw == 0 { ACCENT } else { unpack_rgb(raw) };
    (r, op, accent)
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub light: bool,
    pub canvas: Color32,
    pub surface: Color32,
    pub elevated: Color32,
    pub hover: Color32,
    pub sidebar: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_dim: Color32,
}

pub fn palette() -> Palette {
    if light_mode() {
        Palette {
            light: true,
            canvas: Color32::from_rgb(0xF3, 0xF5, 0xFA),
            surface: Color32::WHITE,
            elevated: Color32::from_rgb(0xED, 0xF0, 0xF7),
            hover: Color32::from_rgb(0xDC, 0xE3, 0xF0),
            sidebar: Color32::from_rgb(0xE9, 0xED, 0xF5),
            border: Color32::from_rgba_premultiplied(24, 28, 40, 24),
            text: Color32::from_rgb(0x1B, 0x22, 0x30),
            text_dim: Color32::from_rgb(0x5A, 0x65, 0x78),
        }
    } else {
        Palette {
            light: false,
            canvas: CANVAS,
            surface: SURFACE,
            elevated: ELEVATED,
            hover: HOVER,
            sidebar: SIDEBAR,
            border: BORDER,
            text: TEXT,
            text_dim: TEXT_DIM,
        }
    }
}

pub fn resolve_light(config: &BTreeMap<String, String>, component_key: &str) -> bool {
    match config.get(component_key).map(|s| s.as_str()) {
        Some("light") => true,
        Some("dark") => false,
        _ => config.get("theme_mode").map(|s| s.as_str()) == Some("light"),
    }
}

pub fn apply_theme_light(ctx: &egui::Context, light: bool) {
    set_light_mode(light);
    let pal = palette();
    let mut style = (*ctx.style()).clone();
    style.text_styles = [
        (TextStyle::Small, FontId::new(11.5, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(13.5, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(13.5, FontFamily::Proportional)),
        (TextStyle::Heading, FontId::new(20.0, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
    ]
    .into();
    style.spacing.item_spacing = Vec2::new(10.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 7.0);
    style.spacing.interact_size = Vec2::new(38.0, 30.0);

    let mut visuals = if light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    visuals.override_text_color = Some(pal.text);
    visuals.panel_fill = Color32::from_rgba_unmultiplied(pal.canvas.r(), pal.canvas.g(), pal.canvas.b(), 240);
    visuals.window_fill = Color32::from_rgba_unmultiplied(pal.surface.r(), pal.surface.g(), pal.surface.b(), 240);
    visuals.window_stroke = Stroke::new(
        1.0,
        if light {
            Color32::from_black_alpha(48)
        } else {
            Color32::from_white_alpha(48)
        },
    );
    visuals.window_rounding = Rounding::same(18.0);
    visuals.menu_rounding = Rounding::same(18.0);
    visuals.window_shadow = Shadow {
        offset: Vec2::new(0.0, 12.0),
        blur: 32.0,
        spread: 0.0,
        color: Color32::from_black_alpha(120),
    };
    visuals.extreme_bg_color = if light {
        Color32::WHITE
    } else {
        Color32::from_rgb(0x0C, 0x0E, 0x14)
    };
    visuals.faint_bg_color = pal.elevated;
    visuals.selection = egui::style::Selection {
        bg_fill: Color32::from_rgba_unmultiplied(0x63, 0xE2, 0xFF, 52),
        stroke: Stroke::new(1.0, Color32::from_rgba_unmultiplied(0x63, 0xE2, 0xFF, 140)),
    };
    let inactive = egui::style::WidgetVisuals {
        bg_fill: pal.elevated,
        weak_bg_fill: pal.elevated,
        bg_stroke: Stroke::new(1.0, pal.border),
        rounding: Rounding::same(12.0),
        fg_stroke: Stroke::new(1.0, pal.text),
        expansion: 0.0,
    };
    let hovered = egui::style::WidgetVisuals {
        bg_fill: pal.hover,
        weak_bg_fill: pal.hover,
        bg_stroke: Stroke::new(1.0, if light {
            Color32::from_black_alpha(40)
        } else {
            Color32::from_white_alpha(40)
        }),
        rounding: Rounding::same(12.0),
        fg_stroke: Stroke::new(1.0, pal.text),
        expansion: 0.0,
    };
    visuals.widgets.noninteractive = inactive;
    visuals.widgets.inactive = inactive;
    visuals.widgets.hovered = hovered;
    visuals.widgets.active = hovered;
    visuals.widgets.open = inactive;
    style.visuals = visuals;
    ctx.set_style(style);
    let scale = config_value(&read_config(), "ui_scale", "100")
        .parse::<f32>()
        .unwrap_or(100.0)
        .clamp(75.0, 200.0)
        / 100.0;
    ctx.set_zoom_factor(scale);
}

/// Applies the Infinity OS theme to the egui context based on configuration.
pub fn apply_theme(ctx: &egui::Context) {
    apply_theme_light(ctx, resolve_light(&read_config(), "theme_settings"));
}

/// A glassy rounded card with subtle accent tint, soft shadow, and accent bar header.
pub fn card(ui: &mut egui::Ui, title: &str, add_contents: impl FnOnce(&mut egui::Ui)) {
    let pal = palette();
    let (radius, opacity_pct, accent) = card_style();
    let alpha = ((opacity_pct * 255) / 100).clamp(0, 255) as u8;
    let tinted = blend_color(pal.surface, accent, 0.06);
    let fill = Color32::from_rgba_unmultiplied(tinted.r(), tinted.g(), tinted.b(), alpha);
    let border = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 56);
    let shadow_alpha = if pal.light { 22 } else { 44 };
    egui::Frame::none()
        .fill(fill)
        .rounding(Rounding::same(radius))
        .stroke(Stroke::new(1.0, border))
        .inner_margin(Margin::same(16.0))
        .shadow(Shadow {
            offset: Vec2::new(0.0, 3.0),
            blur: 10.0,
            spread: 0.0,
            color: Color32::from_rgba_unmultiplied(0, 0, 0, shadow_alpha),
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(4.0, 16.0), egui::Sense::hover());
                ui.painter().rect_filled(bar_rect, Rounding::same(2.0), accent);
                ui.add_space(4.0);
                ui.label(egui::RichText::new(title).size(15.5).strong().color(pal.text));
            });
            ui.add_space(6.0);
            add_contents(ui);
        });
    ui.add_space(10.0);
}

pub fn section_title(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    let pal = palette();
    ui.label(egui::RichText::new(title).size(24.0).strong().color(pal.text));
    ui.label(egui::RichText::new(subtitle).color(pal.text_dim).size(12.5));
    ui.add_space(12.0);
}

pub fn button(ui: &mut egui::Ui, text: &str) -> bool {
    let pal = palette();
    ui.add(
        egui::Button::new(egui::RichText::new(text).size(13.0).color(pal.text))
            .fill(pal.elevated)
            .rounding(Rounding::same(12.0))
            .min_size(Vec2::new(86.0, 32.0)),
    )
    .clicked()
}

pub fn primary_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> bool {
    ui.add_enabled(
        enabled,
        egui::Button::new(egui::RichText::new(text).size(13.0).strong().color(Color32::WHITE))
            .fill(ACCENT_BLUE)
            .rounding(Rounding::same(12.0))
            .min_size(Vec2::new(92.0, 32.0)),
    )
    .clicked()
}

pub fn read_config() -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Ok(text) = fs::read_to_string(config_file()) {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                map.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }
    map
}

pub fn write_config(map: &BTreeMap<String, String>) -> Result<(), String> {
    fs::create_dir_all(config_dir()).map_err(|e| e.to_string())?;
    let mut text = String::from("# Infinity OS desktop settings\n");
    for (k, v) in map {
        text.push_str(k);
        text.push('=');
        text.push_str(v);
        text.push('\n');
    }
    // Atomic: the desktop polls settings.conf every second; a truncating
    // write lets it read a half-written file and flash default prefs.
    let tmp = config_dir().join(format!(".settings.conf.tmp-{}", std::process::id()));
    fs::write(&tmp, text).map_err(|e| e.to_string())?;
    fs::rename(&tmp, config_file()).map_err(|e| e.to_string())
}

pub fn config_value(map: &BTreeMap<String, String>, key: &str, default: &str) -> String {
    map.get(key).cloned().unwrap_or_else(|| default.to_string())
}

pub fn set_config(key: &str, value: &str) -> Result<(), String> {
    let mut map = read_config();
    map.insert(key.to_string(), value.to_string());
    write_config(&map)
}

pub fn cmd_output(program: &str, args: &[&str]) -> String {
    match Command::new(program).args(args).output() {
        Ok(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            if text.is_empty() {
                text = err;
            } else if !err.is_empty() {
                text.push('\n');
                text.push_str(&err);
            }
            if text.is_empty() {
                format!("exit {}", out.status)
            } else {
                text
            }
        }
        Err(err) => format!("{program}: {err}"),
    }
}

/// Write a root-owned system file. Falls back to passwordless sudo when the
/// desktop runs as a normal user (live image and installed system).
pub fn write_system_file(path: &str, text: &str) -> bool {
    if fs::write(path, text).is_ok() {
        return true;
    }
    Command::new("/usr/bin/sudo")
        .args(["-n", "/usr/bin/tee", "--", path])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .and_then(|mut child| {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            child.wait()
        })
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn shell(script: &str) -> String {
    cmd_output("/bin/sh", &["-c", script])
}

pub fn read_trim(path: &str) -> String {
    fs::read_to_string(path)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

pub fn os_pretty_name() -> String {
    let text = read_trim("/etc/os-release");
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("PRETTY_NAME=") {
            return v.trim_matches('"').to_string();
        }
    }
    OS_VERSION_NAME.to_string()
}

pub fn installed_packages() -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    if let Ok(out) = Command::new("dpkg-query")
        .args(["-W", "-f=${Package} ${db:Status-Abbrev}\n"])
        .output()
    {
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let mut it = line.split_whitespace();
            if let (Some(name), Some(status)) = (it.next(), it.next()) {
                if status.starts_with("ii") {
                    set.insert(name.to_string());
                }
            }
        }
    }
    set
}

pub fn package_installed(pkg: &str) -> bool {
    Command::new("dpkg-query")
        .args(["-W", "-f=${db:Status-Abbrev}", pkg])
        .output()
        .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).starts_with("ii"))
        .unwrap_or(false)
}

/// Run an apt command with a non-interactive frontend. Works as root or with
/// passwordless sudo on the live image. A non-root desktop user cannot run
/// apt-get directly, so go through sudo instead of failing on the dpkg lock.
pub fn apt_command(args: &[&str]) -> String {
    let is_root = unsafe { libc::getuid() } == 0;
    let mut cmd = Command::new("/usr/bin/timeout");
    cmd.arg("900");
    if is_root {
        cmd.arg("/usr/bin/apt-get");
    } else {
        cmd.arg("/usr/bin/sudo").arg("-n").arg("/usr/bin/apt-get");
    }
    cmd.args(args)
        .env("DEBIAN_FRONTEND", "noninteractive")
        .env("APT_LISTCHANGES_FRONTEND", "none");
    let output = cmd.output();
    match output {
        Ok(out) => {
            let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&out.stderr));
            if !out.status.success() {
                let code = out.status.code().unwrap_or(-1);
                let hint = if code == 124 {
                    " (timed out after 15 minutes)".to_string()
                } else if text.contains("Could not get lock") || text.contains("dpkg frontend lock") {
                    " (another package manager is running; wait and retry)".to_string()
                } else if text.contains("Temporary failure resolving") || text.contains("Failed to fetch") {
                    " (network error; check your connection)".to_string()
                } else {
                    String::new()
                };
                if text.trim().is_empty() {
                    text = format!(
                        "apt-get failed with status {}{}; on an installed system, run `sudo apt {}` in Infinity Terminal",
                        code, hint, args.join(" ")
                    );
                } else {
                    text.push_str(&format!("\napt-get failed with status {}{}", code, hint));
                }
            }
            text
        }
        Err(e) => format!("apt-get failed: {e}"),
    }
}

pub fn sync_time_now() -> String {
    if Path::new("/usr/lib/infinity/time-sync").is_file() {
        return cmd_output("/usr/lib/infinity/time-sync", &[]);
    }
    let header = cmd_output(
        "curl",
        &["-fsSI", "--max-time", "8", "https://www.cloudflare.com"],
    );
    for line in header.lines() {
        if let Some(value) = line
            .strip_prefix("date:")
            .or_else(|| line.strip_prefix("Date:"))
        {
            let value = value.trim();
            let out = cmd_output("date", &["-u", "-s", value]);
            return if out.is_empty() {
                "Time synced".to_string()
            } else {
                out
            };
        }
    }
    "Could not reach a time server".to_string()
}

pub fn run_background<F>(job: F) -> std::sync::mpsc::Receiver<String>
where
    F: FnOnce() -> String + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(job());
    });
    rx
}

pub fn write_file(path: &str, content: &str) -> Result<(), String> {
    if let Some(parent) = Path::new(path).parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut f = fs::File::create(path).map_err(|e| e.to_string())?;
    f.write_all(content.as_bytes()).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Colored vector badges and clean UI building blocks
// ---------------------------------------------------------------------------

/// Vector badge icons. They are drawn with the egui painter, so they never
/// depend on a font glyph being installed (no empty boxes, no red missing
/// glyph triangles).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BadgeIcon {
    System,
    Personalization,
    Network,
    Devices,
    Apps,
    Accounts,
    Time,
    Keyboard,
    Mouse,
    Privacy,
    Firewall,
    About,
    Path,
    App,
    Package,
    Check,
    Dot,
}

pub fn badge_color(icon: BadgeIcon) -> Color32 {
    match icon {
        BadgeIcon::System => Color32::from_rgb(0x63, 0xB5, 0xFF),
        BadgeIcon::Personalization => Color32::from_rgb(0xA7, 0x7B, 0xFF),
        BadgeIcon::Network => Color32::from_rgb(0x3B, 0xE0, 0xD8),
        BadgeIcon::Devices => Color32::from_rgb(0x7A, 0x9C, 0xFF),
        BadgeIcon::Apps => Color32::from_rgb(0x4A, 0xDE, 0x80),
        BadgeIcon::Accounts => Color32::from_rgb(0xFB, 0x92, 0x3C),
        BadgeIcon::Time => Color32::from_rgb(0xFB, 0xBF, 0x24),
        BadgeIcon::Keyboard => Color32::from_rgb(0x2D, 0xD4, 0xBF),
        BadgeIcon::Mouse => Color32::from_rgb(0xF4, 0x72, 0xB6),
        BadgeIcon::Privacy => Color32::from_rgb(0xF8, 0x71, 0x71),
        BadgeIcon::Firewall => Color32::from_rgb(0xFF, 0xA8, 0x4D),
        BadgeIcon::About => Color32::from_rgb(0x63, 0xE2, 0xFF),
        BadgeIcon::Path => Color32::from_rgb(0x34, 0xD3, 0x99),
        BadgeIcon::App => Color32::from_rgb(0x7D, 0xC8, 0xFF),
        BadgeIcon::Package => Color32::from_rgb(0xB4, 0x7E, 0xFF),
        BadgeIcon::Check => ACCENT_GREEN,
        BadgeIcon::Dot => ACCENT,
    }
}

fn badge_arc(p: &egui::Painter, center: egui::Pos2, radius: f32, start: f32, end: f32, stroke: Stroke) {
    let steps = 10;
    let pts: Vec<egui::Pos2> = (0..=steps)
        .map(|i| {
            let t = start + (end - start) * i as f32 / steps as f32;
            egui::Pos2::new(center.x + radius * t.cos(), center.y + radius * t.sin())
        })
        .collect();
    p.add(egui::Shape::line(pts, stroke));
}

/// Draw a colored rounded badge with a crisp vector icon inside `rect`.
pub fn paint_badge(painter: &egui::Painter, rect: egui::Rect, icon: BadgeIcon) {
    let color = badge_color(icon);
    let radius = Rounding::same(rect.width() * 0.26);
    painter.rect_filled(
        rect,
        radius,
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 44),
    );
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 150)),
    );
    let c = rect.center();
    let s = rect.width().min(rect.height()) / 24.0;
    let white = if light_mode() {
        color
    } else {
        Color32::from_rgb(0xF4, 0xF7, 0xFD)
    };
    let st = Stroke::new((1.7 * s).max(1.1), white);
    let dot = |x: f32, y: f32, r: f32| {
        painter.circle_filled(c + egui::Vec2::new(x * s, y * s), r * s, white);
    };
    match icon {
        BadgeIcon::System => {
            let screen = egui::Rect::from_center_size(c + egui::Vec2::new(0.0, -1.5 * s), egui::Vec2::new(13.0 * s, 9.0 * s));
            painter.rect_stroke(screen, Rounding::same(1.6 * s), st);
            painter.line_segment([c + egui::Vec2::new(0.0, 3.0 * s), c + egui::Vec2::new(0.0, 6.5 * s)], st);
            painter.line_segment([c + egui::Vec2::new(-4.5 * s, 6.5 * s), c + egui::Vec2::new(4.5 * s, 6.5 * s)], st);
        }
        BadgeIcon::Personalization => {
            painter.circle_stroke(c, 6.0 * s, st);
            dot(-2.4, -1.8, 1.0);
            dot(1.2, -2.8, 1.0);
            dot(2.8, 0.8, 1.0);
        }
        BadgeIcon::Network => {
            dot(0.0, 4.6, 1.3);
            badge_arc(painter, c + egui::Vec2::new(0.0, 4.6 * s), 4.6 * s, -135f32.to_radians(), -45f32.to_radians(), st);
            badge_arc(painter, c + egui::Vec2::new(0.0, 4.6 * s), 8.2 * s, -135f32.to_radians(), -45f32.to_radians(), st);
        }
        BadgeIcon::Devices => {
            painter.line_segment([c + egui::Vec2::new(0.0, -6.5 * s), c + egui::Vec2::new(0.0, 6.5 * s)], st);
            for pts in [
                [(0.0, -6.5), (4.2, -3.2), (-3.2, 2.4)],
                [(0.0, 6.5), (4.2, 3.2), (-3.2, -2.4)],
            ] {
                painter.add(egui::Shape::line(
                    pts.iter().map(|(x, y)| c + egui::Vec2::new(x * s, y * s)).collect(),
                    st,
                ));
            }
        }
        BadgeIcon::Apps => {
            for (x, y) in [(-4.6, -4.6), (1.2, -4.6), (-4.6, 1.2), (1.2, 1.2)] {
                let r = egui::Rect::from_min_size(c + egui::Vec2::new(x * s, y * s), egui::Vec2::splat(3.4 * s));
                painter.rect_filled(r, Rounding::same(0.8 * s), white);
            }
        }
        BadgeIcon::Accounts => {
            painter.circle_filled(c + egui::Vec2::new(0.0, -3.2 * s), 2.8 * s, white);
            let body = egui::Rect::from_min_size(c + egui::Vec2::new(-5.5 * s, 1.2 * s), egui::Vec2::new(11.0 * s, 5.6 * s));
            painter.rect_filled(body, Rounding::same(2.6 * s), white);
        }
        BadgeIcon::Time => {
            painter.circle_stroke(c, 6.2 * s, st);
            painter.line_segment([c + egui::Vec2::new(0.0, -3.4 * s), c], st);
            painter.line_segment([c, c + egui::Vec2::new(2.8 * s, 1.8 * s)], st);
        }
        BadgeIcon::Keyboard => {
            let r = egui::Rect::from_center_size(c, egui::Vec2::new(14.0 * s, 9.0 * s));
            painter.rect_stroke(r, Rounding::same(1.6 * s), st);
            for x in [-4.2, -1.4, 1.4, 4.2] {
                dot(x, -2.0, 0.75);
            }
            painter.line_segment([c + egui::Vec2::new(-3.5 * s, 2.2 * s), c + egui::Vec2::new(3.5 * s, 2.2 * s)], st);
        }
        BadgeIcon::Mouse => {
            let r = egui::Rect::from_center_size(c, egui::Vec2::new(7.6 * s, 13.0 * s));
            painter.rect_stroke(r, Rounding::same(3.8 * s), st);
            painter.line_segment([c + egui::Vec2::new(0.0, -6.5 * s), c + egui::Vec2::new(0.0, -1.6 * s)], st);
        }
        BadgeIcon::Privacy => {
            let pts = vec![
                c + egui::Vec2::new(0.0, -7.0 * s),
                c + egui::Vec2::new(5.8 * s, -4.6 * s),
                c + egui::Vec2::new(5.2 * s, 1.8 * s),
                c + egui::Vec2::new(0.0, 7.0 * s),
                c + egui::Vec2::new(-5.2 * s, 1.8 * s),
                c + egui::Vec2::new(-5.8 * s, -4.6 * s),
            ];
            painter.add(egui::Shape::convex_polygon(pts, Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 190), st));
            painter.add(egui::Shape::line(
                vec![
                    c + egui::Vec2::new(-2.6 * s, 0.2 * s),
                    c + egui::Vec2::new(-0.4 * s, 2.6 * s),
                    c + egui::Vec2::new(3.0 * s, -2.0 * s),
                ],
                Stroke::new((1.9 * s).max(1.2), white),
            ));
        }
        BadgeIcon::Firewall => {
            let r = egui::Rect::from_center_size(c, egui::Vec2::new(13.0 * s, 11.0 * s));
            painter.rect_stroke(r, Rounding::same(1.4 * s), st);
            painter.line_segment([c + egui::Vec2::new(-6.5 * s, 0.0), c + egui::Vec2::new(6.5 * s, 0.0)], st);
            painter.line_segment([c + egui::Vec2::new(-2.2 * s, -5.5 * s), c + egui::Vec2::new(-2.2 * s, 0.0)], st);
            painter.line_segment([c + egui::Vec2::new(2.2 * s, 0.0), c + egui::Vec2::new(2.2 * s, 5.5 * s)], st);
        }
        BadgeIcon::About => {
            painter.circle_stroke(c + egui::Vec2::new(-3.0 * s, 0.0), 3.6 * s, st);
            painter.circle_stroke(c + egui::Vec2::new(3.0 * s, 0.0), 3.6 * s, st);
        }
        BadgeIcon::Path => {
            painter.add(egui::Shape::line(
                vec![
                    c + egui::Vec2::new(-5.5 * s, 5.5 * s),
                    c + egui::Vec2::new(-1.0 * s, 5.5 * s),
                    c + egui::Vec2::new(-1.0 * s, -1.0 * s),
                    c + egui::Vec2::new(5.5 * s, -5.5 * s),
                ],
                st,
            ));
            dot(-5.5, 5.5, 1.6);
            dot(5.5, -5.5, 1.6);
        }
        BadgeIcon::App => {
            let r = egui::Rect::from_center_size(c, egui::Vec2::new(12.0 * s, 10.5 * s));
            painter.rect_stroke(r, Rounding::same(1.8 * s), st);
            painter.line_segment([c + egui::Vec2::new(-6.0 * s, -2.6 * s), c + egui::Vec2::new(6.0 * s, -2.6 * s)], st);
            dot(-3.8, -4.3, 0.8);
            dot(-1.6, -4.3, 0.8);
        }
        BadgeIcon::Package => {
            let r = egui::Rect::from_center_size(c, egui::Vec2::new(11.5 * s, 11.0 * s));
            painter.rect_stroke(r, Rounding::same(1.4 * s), st);
            painter.line_segment([c + egui::Vec2::new(-5.7 * s, -2.6 * s), c + egui::Vec2::new(5.7 * s, -2.6 * s)], st);
            painter.line_segment([c + egui::Vec2::new(0.0, -2.6 * s), c + egui::Vec2::new(0.0, -5.5 * s)], st);
            dot(0.0, 2.2, 1.1);
        }
        BadgeIcon::Check => {
            painter.add(egui::Shape::line(
                vec![
                    c + egui::Vec2::new(-4.4 * s, 0.2 * s),
                    c + egui::Vec2::new(-1.2 * s, 3.4 * s),
                    c + egui::Vec2::new(4.6 * s, -3.4 * s),
                ],
                Stroke::new((2.2 * s).max(1.4), white),
            ));
        }
        BadgeIcon::Dot => {
            dot(0.0, 0.0, 3.2);
        }
    }
}

/// Green/gray status pill: a colored dot plus a short label.
pub fn status_pill(ui: &mut egui::Ui, label: &str, active: bool) {
    let text = format!("{}  {}", if active { "Active" } else { "Inactive" }, label);
    let galley = ui.painter().layout_no_wrap(text, egui::FontId::proportional(12.0), palette().text);
    let size = egui::vec2(galley.size().x + 34.0, 26.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let p = ui.painter();
    let color = if active { ACCENT_GREEN } else { palette().text_dim };
    p.rect_filled(
        rect,
        Rounding::same(13.0),
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 34),
    );
    p.rect_stroke(
        rect,
        Rounding::same(13.0),
        Stroke::new(1.0, Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 160)),
    );
    p.circle_filled(egui::pos2(rect.left() + 14.0, rect.center().y), 4.0, if active { ACCENT_GREEN } else { palette().text_dim });
    p.galley(egui::pos2(rect.left() + 24.0, rect.center().y - galley.size().y / 2.0), galley, palette().text);
}

/// Horizontal usage bar (0.0..=1.0) with rounded ends.
pub fn usage_bar(ui: &mut egui::Ui, ratio: f32, color: Color32) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 7.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, Rounding::same(3.5), if light_mode() { Color32::from_black_alpha(22) } else { Color32::from_white_alpha(22) });
    let filled = rect.width() * ratio.clamp(0.0, 1.0);
    if filled > 0.5 {
        p.rect_filled(
            egui::Rect::from_min_size(rect.min, egui::vec2(filled.max(7.0).min(rect.width()), rect.height())),
            Rounding::same(3.5),
            color,
        );
    }
}

/// A rounded stat card: colored badge, small label, value and optional bar.
pub fn stat_tile(
    ui: &mut egui::Ui,
    icon: BadgeIcon,
    label: &str,
    value: &str,
    bar: Option<(f32, Color32)>,
) {
    let pal = palette();
    let (radius, opacity_pct, accent) = card_style();
    let tile_radius = (radius.round() as u32).saturating_sub(4).max(4) as f32;
    let alpha = ((opacity_pct * 255) / 100).clamp(0, 255) as u8;
    let tinted = blend_color(pal.elevated, accent, 0.07);
    let fill = Color32::from_rgba_unmultiplied(tinted.r(), tinted.g(), tinted.b(), alpha);
    let border = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 48);
    egui::Frame::none()
        .fill(fill)
        .rounding(Rounding::same(tile_radius))
        .stroke(Stroke::new(1.0, border))
        .inner_margin(Margin::same(12.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (badge_rect, _) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::hover());
                paint_badge(ui.painter(), badge_rect, icon);
                ui.add_space(2.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(label).size(11.0).color(palette().text_dim));
                    ui.add(
                        egui::Label::new(RichText::new(value).size(13.5).strong().color(palette().text))
                            .wrap(),
                    );
                });
            });
            if let Some((ratio, color)) = bar {
                ui.add_space(6.0);
                usage_bar(ui, ratio, color);
            }
        });
}

/// Command output in a neat box that only appears when there is text. It is
/// collapsed by default so raw CLI lines do not fill the page.
/// Command output in a neat box that only appears when there is text. It is
/// collapsed by default so raw CLI lines do not fill the page.
pub fn collapsible_output(ui: &mut egui::Ui, id_salt: &str, title: &str, text: &str) {
    if text.trim().is_empty() {
        return;
    }
    egui::CollapsingHeader::new(RichText::new(title).size(12.5).color(palette().text_dim))
        .id_salt(id_salt)
        .default_open(false)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt((id_salt, "scroll"))
                .max_height(200.0)
                .show(ui, |ui| {
                    monospace(ui, text);
                });
        });
}

/// Small dark command-output box used by `collapsible_output`.
pub fn monospace(ui: &mut egui::Ui, text: &str) {
    egui::Frame::none()
        .fill(if light_mode() { Color32::from_rgb(0xED, 0xF0, 0xF7) } else { Color32::from_rgb(0x0B, 0x0E, 0x15) })
        .rounding(Rounding::same(7.0))
        .inner_margin(Margin::same(10.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(RichText::new(text).monospace().size(11.5).color(palette().text)).wrap(),
            );
        });
}

/// A permission/preference row: checkbox, title and short description.
/// Win11-style menu check item without dot/radio/unicode check.
pub fn menu_check_item(ui: &mut egui::Ui, selected: bool, label: &str) -> bool {
    let height = 32.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label)
    });
    let p = ui.painter();
    let hover_fill = if resp.hovered() { palette().hover } else { Color32::TRANSPARENT };
    p.rect_filled(rect, Rounding::same(6.0), hover_fill);
    if selected {
        let accent_tint = Color32::from_rgba_unmultiplied(0x3B, 0x82, 0xF6, if light_mode() { 36 } else { 56 });
        p.rect_filled(rect, Rounding::same(6.0), accent_tint);
        let center = egui::pos2(rect.left() + 16.0, rect.center().y);
        let check_points = vec![
            center + egui::Vec2::new(-5.0, 0.0),
            center + egui::Vec2::new(-1.5, 3.5),
            center + egui::Vec2::new(5.0, -3.5),
        ];
        p.add(egui::Shape::line(check_points, Stroke::new(2.0, ACCENT_BLUE)));
    }
    p.text(
        rect.left_center() + egui::Vec2::new(32.0, 0.0),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(13.0),
        palette().text,
    );
    if resp.has_focus() {
        p.rect_stroke(rect.shrink(1.0), Rounding::same(6.0), Stroke::new(2.0, ACCENT_BLUE));
    }
    resp.clicked()
}

/// Toggle switch with pill background and sliding knob.
pub fn toggle_switch(ui: &mut egui::Ui, checked: &mut bool) -> bool {
    let size = egui::vec2(42.0, 22.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *checked, if *checked { "On" } else { "Off" })
    });
    let p = ui.painter();
    let pill_fill = if *checked { ACCENT_BLUE } else { palette().elevated };
    let pill_stroke = if !*checked { Stroke::new(1.0, palette().border) } else { Stroke::NONE };
    p.rect_filled(rect, Rounding::same(11.0), pill_fill);
    p.rect_stroke(rect, Rounding::same(11.0), pill_stroke);
    let knob_center_x = if *checked { rect.right() - 11.0 } else { rect.left() + 11.0 };
    let knob_center = egui::pos2(knob_center_x, rect.center().y);
    let knob_fill = if *checked { Color32::WHITE } else { palette().text_dim };
    p.circle_filled(knob_center, 8.0, knob_fill);
    if *checked {
        let check_points = vec![
            knob_center + egui::Vec2::new(-3.0, 0.0),
            knob_center + egui::Vec2::new(-1.0, 2.0),
            knob_center + egui::Vec2::new(2.0, -2.0),
        ];
        p.add(egui::Shape::line(check_points, Stroke::new(1.6, ACCENT_BLUE)));
    }
    if resp.has_focus() {
        p.rect_stroke(rect.shrink(1.0), Rounding::same(11.0), Stroke::new(2.0, ACCENT_BLUE));
    }
    if resp.clicked() {
        *checked = !*checked;
        true
    } else {
        false
    }
}

/// A permission/preference row: title, description and toggle switch.
pub fn toggle_row(ui: &mut egui::Ui, checked: &mut bool, title: &str, description: &str) -> bool {
    let mut changed = false;
    egui::Frame::none()
        .fill(palette().elevated)
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::symmetric(12.0, 9.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).size(13.0).color(palette().text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    changed = toggle_switch(ui, checked);
                });
            });
            ui.label(RichText::new(description).size(11.0).color(palette().text_dim));
        });
    ui.add_space(4.0);
    changed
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

pub fn validate_new_password(pw: &str) -> Result<(), &'static str> {
    let len = pw.chars().count();
    if len < 8 || len > 256 {
        return Err("Password must be between 8 and 256 characters");
    }
    if pw.chars().any(|c| c == '\0' || c == '\r' || c == '\n') {
        return Err("Password must not contain NUL, CR, or LF");
    }
    Ok(())
}

pub fn avatar_image_kind(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else {
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserIdentity {
    pub username: String,
    pub display_name: String,
    pub home: PathBuf,
    pub avatar_path: Option<PathBuf>,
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

fn expand_home_tilde(raw: &str, home: &PathBuf) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed == "~" {
        return home.clone();
    }
    if let Some(rest) = trimmed.strip_prefix("~/") {
        return home.join(rest);
    }
    PathBuf::from(trimmed)
}

pub fn user_identity() -> UserIdentity {
    let fallback_home = home_dir();
    let uid = unsafe { libc::getuid() };
    let mut found_name: Option<String> = None;
    let mut found_gecos: String = String::new();
    let mut found_home: Option<PathBuf> = None;

    if let Ok(passwd) = fs::read_to_string("/etc/passwd") {
        for line in passwd.lines() {
            let mut fields = line.split(':');
            let name = fields.next().unwrap_or("");
            let _pass = fields.next();
            let id = fields.next().unwrap_or("");
            let _gid = fields.next();
            let gecos = fields.next().unwrap_or("");
            let dir = fields.next().unwrap_or("");
            if !name.is_empty() && id.parse::<u32>().ok() == Some(uid) {
                found_name = Some(name.to_string());
                found_gecos = gecos.to_string();
                if !dir.is_empty() {
                    found_home = Some(PathBuf::from(dir));
                }
                break;
            }
        }
    }

    let username = found_name.unwrap_or_else(|| "live".to_string());
    let home = found_home.unwrap_or(fallback_home);

    let cfg = read_config();
    let cfg_display = cfg.get("display_name").map(|s| s.as_str());
    let display_name = resolve_display_name(cfg_display, &found_gecos, &username);

    let mut avatar_path: Option<PathBuf> = None;
    if let Some(cfg_avatar) = cfg.get("avatar").map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let candidate = expand_home_tilde(cfg_avatar, &home);
        if candidate.is_file() {
            avatar_path = Some(candidate);
        }
    }
    if avatar_path.is_none() {
        let face = home.join(".face");
        if face.is_file() {
            avatar_path = Some(face);
        } else {
            let face_icon = home.join(".face.icon");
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

#[cfg(test)]
mod identity_tests {
    use super::*;

    #[test]
    fn test_sanitize_display_name() {
        assert_eq!(sanitize_display_name("  Alice Smith  "), Some("Alice Smith".to_string()));
        assert_eq!(sanitize_display_name(""), None);
        assert_eq!(sanitize_display_name("   "), None);
        assert_eq!(sanitize_display_name("Bad:Name"), None);
        assert_eq!(sanitize_display_name("Bad,Name"), None);
        assert_eq!(sanitize_display_name("Bad\nName"), None);
        let long = "a".repeat(65);
        assert_eq!(sanitize_display_name(&long), None);
        let max_ok = "a".repeat(64);
        assert_eq!(sanitize_display_name(&max_ok), Some(max_ok));
    }

    #[test]
    fn test_validate_new_password() {
        assert!(validate_new_password("12345678").is_ok());
        assert!(validate_new_password("1234567").is_err());
        assert!(validate_new_password(&"x".repeat(257)).is_err());
        assert!(validate_new_password("valid\0pass").is_err());
        assert!(validate_new_password("valid\rpass").is_err());
        assert!(validate_new_password("valid\npass").is_err());
    }

    #[test]
    fn test_avatar_image_kind() {
        assert_eq!(
            avatar_image_kind(&[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00]),
            Some("png")
        );
        assert_eq!(avatar_image_kind(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(avatar_image_kind(&[0x00, 0x01, 0x02]), None);
        assert_eq!(avatar_image_kind(&[]), None);
    }

    #[test]
    fn test_resolve_display_name() {
        assert_eq!(
            resolve_display_name(Some("Custom Name"), "Gecos Name,Room,123", "jdoe"),
            "Custom Name"
        );
        assert_eq!(
            resolve_display_name(Some("Invalid:Name"), "Gecos Name,Room,123", "jdoe"),
            "Gecos Name"
        );
        assert_eq!(
            resolve_display_name(None, ",Room,123", "jdoe"),
            "jdoe"
        );
    }
}
