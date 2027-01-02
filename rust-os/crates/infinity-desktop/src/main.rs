// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Infinity OS Contributors
//! infinity-desktop — the Infinity OS desktop background.
//!
//! This window draws the wallpaper, the desktop shortcuts and the desktop
//! context menu. It is a fullscreen, borderless window that labwc keeps in the
//! **always-on-bottom** layer (window rule `infinity-desktop`), so application
//! windows always show above it and clicking the desktop never raises it over
//! an app. The taskbar, Start menu and panels live in separate always-on-top
//! windows (`infinity-panel`), and labwc reserves the bottom strip with a
//! margin so maximized windows never cover the taskbar.
#![allow(float_literal_f32_fallback)]

use infinity_desktop::apps::{
    app_entry, app_from_slug_any, app_slug, icon_px, launch_desktop_app, launch_external,
    launch_path, launch_settings_page, launch_terminal_in, paint_icon, scan_desktop_apps,
    AppId, DesktopApp as InstalledApp, DESKTOP_APPS, TASKBAR_H,
};
use infinity_desktop::icons::{self, IconKind, IconSet};
use infinity_desktop::system::{self, DesktopPrefs};
use infinity_desktop::theme;
use infinity_desktop::log as app_log;
use infinity_desktop::windows::WindowList;

use std::fs;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{sync_channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, FontId, Pos2, Rect, Rounding, Stroke, Vec2,
};

/// Log to stdout and the serial console so QEMU/CI can see desktop state.
fn log(msg: &str) {
    let line = format!("infinity-desktop: {msg}");
    println!("{line}");
    if let Ok(mut tty) = fs::OpenOptions::new().append(true).open("/dev/ttyS0") {
        use std::io::Write;
        let _ = writeln!(tty, "{line}");
    }
}

// Desktop icon order file lives in the desktop user's home folder.
fn draw_menu_icon(painter: &egui::Painter, center: Pos2, kind: &str, color: Color32) {
    let s = 18.0;
    let r = Rect::from_center_size(center, Vec2::splat(s));
    // Detail colour that contrasts with `color` in light and dark menus.
    let fg = if color.r() as u32 + color.g() as u32 + color.b() as u32 > 384 {
        Color32::from_rgb(27, 34, 48)
    } else {
        Color32::WHITE
    };

    let draw_badge = |p: &egui::Painter, pos: Pos2| {
        p.circle_filled(pos, 5.0, Color32::from_rgb(40, 160, 80));
        p.line_segment([pos + Vec2::new(-2.5, 0.0), pos + Vec2::new(2.5, 0.0)], Stroke::new(1.8, Color32::WHITE));
        p.line_segment([pos + Vec2::new(0.0, -2.5), pos + Vec2::new(0.0, 2.5)], Stroke::new(1.8, Color32::WHITE));
    };

    match kind {
        "folder" => {
            let amber = Color32::from_rgb(230, 160, 40);
            let rect = Rect::from_min_max(r.min + Vec2::new(1.0, 5.0), r.max - Vec2::new(1.0, 1.0));
            painter.rect_filled(rect, Rounding::same(3.0), amber);
            let tab = Rect::from_min_max(rect.min + Vec2::new(0.0, -4.0), rect.min + Vec2::new(8.0, 0.0));
            painter.rect_filled(tab, Rounding::same(2.0), amber);
        }
        "doc" => {
            let page_bg = Color32::from_rgb(240, 240, 245);
            let rect = Rect::from_center_size(center, Vec2::new(14.0, 16.0));
            painter.rect_filled(rect, Rounding::same(2.5), page_bg);
            let line_col = Color32::from_rgb(100, 110, 130);
            let lw = 1.6;
            painter.line_segment([rect.min + Vec2::new(3.0, 4.0), rect.min + Vec2::new(11.0, 4.0)], Stroke::new(lw, line_col));
            painter.line_segment([rect.min + Vec2::new(3.0, 7.0), rect.min + Vec2::new(11.0, 7.0)], Stroke::new(lw, line_col));
            painter.line_segment([rect.min + Vec2::new(3.0, 10.0), rect.min + Vec2::new(8.0, 10.0)], Stroke::new(lw, line_col));
        }
        "terminal" => {
            painter.rect_filled(r, Rounding::same(4.0), Color32::from_rgb(24, 28, 38));
            let green = Color32::from_rgb(60, 220, 100);
            let lw = 1.8;
            let p = r.min + Vec2::new(4.0, 5.0);
            painter.line_segment([p, p + Vec2::new(4.0, 4.0)], Stroke::new(lw, green));
            painter.line_segment([p + Vec2::new(4.0, 4.0), p + Vec2::new(0.0, 8.0)], Stroke::new(lw, green));
            painter.line_segment([p + Vec2::new(6.0, 8.0), p + Vec2::new(10.0, 8.0)], Stroke::new(lw, green));
        }
        "wallpaper" => {
            let bg = Color32::from_rgb(50, 90, 180);
            painter.rect_filled(r, Rounding::same(3.0), bg);
            painter.circle_filled(r.min + Vec2::new(5.0, 5.0), 2.5, Color32::from_rgb(255, 220, 100));
            let mountain = vec![
                r.min + Vec2::new(2.0, 15.0),
                r.min + Vec2::new(7.0, 8.0),
                r.min + Vec2::new(11.0, 13.0),
                r.min + Vec2::new(15.0, 7.0),
                r.min + Vec2::new(16.0, 15.0),
            ];
            painter.add(egui::Shape::convex_polygon(mountain, Color32::from_rgb(80, 140, 80), Stroke::NONE));
        }
        "display" => {
            let screen = Rect::from_min_max(r.min + Vec2::new(1.0, 2.0), r.max - Vec2::new(1.0, 5.0));
            painter.rect_filled(screen, Rounding::same(2.0), Color32::from_rgb(40, 110, 200));
            painter.rect_stroke(screen, Rounding::same(2.0), Stroke::new(1.6, color));
            let cx = center.x;
            painter.line_segment([Pos2::new(cx, screen.bottom()), Pos2::new(cx, r.bottom() - 2.0)], Stroke::new(1.8, color));
            painter.line_segment([Pos2::new(cx - 4.0, r.bottom() - 2.0), Pos2::new(cx + 4.0, r.bottom() - 2.0)], Stroke::new(1.8, color));
        }
        "screenshot" => {
            let body = Rect::from_min_max(r.min + Vec2::new(1.0, 4.0), r.max - Vec2::new(1.0, 1.0));
            painter.rect_filled(body, 2.0, color);
            let bump = Rect::from_min_max(r.min + Vec2::new(5.0, 1.0), r.min + Vec2::new(13.0, 4.0));
            painter.rect_filled(bump, 1.0, color);
            painter.circle_filled(center, 2.5, fg);
        }
        "drives" => {
            painter.rect_filled(r, 4.0, color);
            painter.circle_filled(center + Vec2::new(-4.0, -3.0), 1.5, fg);
            painter.circle_filled(center + Vec2::new(-1.0, -3.0), 1.5, fg);
            painter.line_segment([center + Vec2::new(-5.0, 2.0), center + Vec2::new(5.0, 2.0)], Stroke::new(1.5, fg));
        }
        "refresh" => {
            theme::draw_restart(painter, center, color);
        }
        "open" => {
            painter.circle_filled(center, 8.0, Color32::from_rgb(50, 180, 90));
            let p = center;
            painter.line_segment([p + Vec2::new(-2.0, -4.0), p + Vec2::new(3.0, 0.0)], Stroke::new(2.2, Color32::WHITE));
            painter.line_segment([p + Vec2::new(3.0, 0.0), p + Vec2::new(-2.0, 4.0)], Stroke::new(2.2, Color32::WHITE));
        }
        "select" => {
            painter.rect_filled(r, 4.0, color);
            theme::draw_check(painter, center, fg);
        }
        "remove" => {
            let can = Rect::from_center_size(center + Vec2::new(0.0, 1.0), Vec2::new(12.0, 12.0));
            let red = Color32::from_rgb(220, 60, 60);
            painter.rect_filled(can, Rounding::same(2.5), red);
            let lid = Rect::from_min_max(can.min + Vec2::new(-2.0, -3.0), can.min + Vec2::new(14.0, -1.0));
            painter.rect_filled(lid, Rounding::same(1.0), red);
            painter.line_segment([center + Vec2::new(-1.0, -6.0), center + Vec2::new(1.0, -6.0)], Stroke::new(1.8, red));
        }
        "back" => {
            painter.circle_filled(center, 8.0, color);
            painter.line_segment([center + Vec2::new(2.0, -4.0), center + Vec2::new(-3.0, 0.0)], Stroke::new(2.2, fg));
            painter.line_segment([center + Vec2::new(-3.0, 0.0), center + Vec2::new(2.0, 4.0)], Stroke::new(2.2, fg));
        }
        "add-app" => {
            let start = r.min + Vec2::new(1.0, 1.0);
            for y in 0..2 {
                for x in 0..2 {
                    let pos = start + Vec2::new((x * 8) as f32, (y * 8) as f32);
                    painter.rect_filled(Rect::from_min_size(pos, Vec2::splat(6.0)), 1.5, color);
                }
            }
            let badge_center = r.max - Vec2::new(3.0, 3.0);
            painter.circle_filled(badge_center, 5.0, Color32::from_rgb(46, 204, 113));
            painter.line_segment([badge_center + Vec2::new(-2.0, 0.0), badge_center + Vec2::new(2.0, 0.0)], Stroke::new(1.5, Color32::WHITE));
            painter.line_segment([badge_center + Vec2::new(0.0, -2.0), badge_center + Vec2::new(0.0, 2.0)], Stroke::new(1.5, Color32::WHITE));
        }
        "add-path" => {
            let amber = Color32::from_rgb(230, 160, 40);
            let rect = Rect::from_min_max(r.min + Vec2::new(1.0, 5.0), r.max - Vec2::new(3.0, 1.0));
            painter.rect_filled(rect, Rounding::same(3.0), amber);
            let tab = Rect::from_min_max(rect.min + Vec2::new(0.0, -4.0), rect.min + Vec2::new(7.0, 0.0));
            painter.rect_filled(tab, Rounding::same(2.0), amber);
            draw_badge(painter, r.max - Vec2::new(3.0, 3.0));
        }
        "app" => {
            painter.rect_filled(r, 4.0, color);
            for &(dx, dy) in &[(-3.0, -3.0), (3.0, -3.0), (-3.0, 3.0), (3.0, 3.0)] {
                painter.circle_filled(center + Vec2::new(dx, dy), 1.5, fg);
            }
        }
        _ => {
            painter.rect_filled(r, 4.0, color);
            painter.rect_stroke(r.shrink(2.0), Rounding::same(2.0), Stroke::new(1.0, fg));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuSection {
    Main,
    AddApp,
    AddPath,
    IconSize,
}

#[derive(Clone)]
struct DeskItem {
    key: String,
    x: f32,
    y: f32,
    size: f32,
}

#[derive(Clone, PartialEq, Eq)]
enum ItemIcon {
    Kind(IconKind),
    Name(String),
}

fn items_file() -> String {
    format!("{}/.config/infinity-desktop/desktop_icons.conf", system::home_dir())
}

fn escape_key(s: &str) -> String {
    s.replace('%', "%25").replace('\t', "%09").replace('\n', "%0A")
}

fn unescape_key(s: &str) -> String {
    s.replace("%0A", "\n").replace("%09", "\t").replace("%25", "%")
}

fn format_items(items: &[DeskItem]) -> String {
    let mut out = String::new();
    for item in items {
        out.push_str(&format!(
            "item\t{}\t{}\t{}\t{}\n",
            escape_key(&item.key),
            item.x,
            item.y,
            item.size
        ));
    }
    out
}

fn parse_items(text: &str) -> Vec<DeskItem> {
    let mut items = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() >= 5 && parts[0] == "item" {
            let key = unescape_key(parts[1]);
            if let (Ok(x), Ok(y), Ok(size)) = (
                parts[2].parse::<f32>(),
                parts[3].parse::<f32>(),
                parts[4].parse::<f32>(),
            ) {
                items.push(DeskItem {
                    key,
                    x,
                    y,
                    size: clamp_icon_size(size),
                });
            }
        }
    }
    items
}

fn clamp_icon_size(size: f32) -> f32 {
    size.clamp(36.0, 110.0)
}

fn default_items() -> Vec<DeskItem> {
    let mut items = Vec::new();
    let mut order = Vec::new();
    let old_conf = format!("{}/.config/infinity-desktop/desktop_order.conf", system::home_dir());
    if let Ok(text) = fs::read_to_string(old_conf) {
        for line in text.lines() {
            if let Some(id) = app_from_slug_any(line) {
                let slug = app_slug(id).to_string();
                if !order.contains(&slug) { order.push(slug); }
            }
        }
    }
    for id in DESKTOP_APPS {
        let slug = app_slug(*id).to_string();
        if !order.contains(&slug) { order.push(slug); }
    }
    let left=28.0; let top=24.0; let cell_w=116.0; let cell_h=120.0; let rows=5; let size=54.0;
    for (i, slug) in order.into_iter().enumerate() { let x = left + (i / rows) as f32 * cell_w; let y = top + (i % rows) as f32 * cell_h; items.push(DeskItem { key: slug, x, y, size }); }
    items
}

fn load_items() -> Vec<DeskItem> {
    let path = items_file();
    if let Ok(text) = fs::read_to_string(&path) {
        parse_items(&text)
    } else {
        let items = default_items();
        save_items(&items);
        items
    }
}

fn save_items(items: &[DeskItem]) {
    let path = items_file();
    if let Some(parent) = std::path::Path::new(&path).parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = format!("{path}.tmp");
    let text = format_items(items);
    if fs::write(&tmp, text).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
}

fn item_rect(item: &DeskItem) -> Rect {
    let w = (96.0f32).max(item.size + 44.0);
    let h = item.size + 62.0; // icon + gap + 2 label lines, no spill
    Rect::from_min_size(Pos2::new(item.x, item.y), Vec2::new(w, h))
}

fn free_slot(items: &[DeskItem], screen: Rect) -> Pos2 {
    let left = 28.0;
    let top = 24.0;
    let cell_w = 116.0;
    let cell_h = 120.0;
    let avail_h = (screen.height() - TASKBAR_H - 24.0 - 20.0).max(cell_h);
    let rows = ((avail_h / cell_h).floor() as usize).max(1);

    let mut candidate_slot = 0;
    loop {
        let col = (candidate_slot / rows) as f32;
        let row = (candidate_slot % rows) as f32;
        let pos = Pos2::new(left + col * cell_w, top + row * cell_h);
        let dummy = DeskItem {
            key: String::new(),
            x: pos.x,
            y: pos.y,
            size: 54.0,
        };
        let rect = item_rect(&dummy);
        let mut overlap = false;
        for it in items {
            if item_rect(it).intersects(rect) {
                overlap = true;
                break;
            }
        }
        if !overlap {
            return pos;
        }
        candidate_slot += 1;
        if candidate_slot > 1000 {
            let len = items.len() as f32;
            return Pos2::new(20.0 + len * 24.0, 24.0 + len * 24.0);
        }
    }
}

fn snap_to_pixel(v: f32, ppp: f32) -> f32 {
    (v * ppp).round() / ppp
}

/// Live (video / animated image) wallpaper: ffmpeg decodes at most
/// 1280-wide RGBA frames, `-re` paces it, one frame in flight, SIGSTOP
/// pause costs zero CPU. EOF/error marks it dead; the caller falls back
/// to the poster frame instead of respawning in a loop.
struct LiveWallpaper {
    child: Child,
    rx: Receiver<Vec<u8>>,
    tex: Option<egui::TextureHandle>,
    path: String,
    w: u32,
    h: u32,
    paused: bool,
    dead: bool,
}

impl LiveWallpaper {
    fn spawn(path: &str, screen_w: u32, screen_h: u32, fps: u32) -> Option<Self> {
        let tw = screen_w.min(1280) & !1;
        let th = ((screen_h as u64 * tw as u64 / screen_w.max(1) as u64) as u32).max(2) & !1;
        if tw < 2 {
            return None;
        }
        // Scale-to-cover then crop: never crop larger than the scaled frame.
        let vf = format!(
            "fps={fps},scale={tw}:{th}:force_original_aspect_ratio=increase,crop={tw}:{th},setsar=1"
        );
        let mut child = Command::new("/usr/bin/ffmpeg")
            .args([
                "-nostdin", "-loglevel", "quiet", "-stream_loop", "-1", "-re", "-i", path,
                "-an", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut out = child.stdout.take()?;
        let (tx, rx) = sync_channel::<Vec<u8>>(1);
        std::thread::spawn(move || {
            let mut buf = vec![0u8; (tw * th * 4) as usize];
            while out.read_exact(&mut buf).is_ok() {
                // Drop stale frames instead of queueing latency/memory.
                let _ = tx.try_send(buf.clone());
            }
        });
        Some(Self {
            child,
            rx,
            tex: None,
            path: path.to_string(),
            w: tw,
            h: th,
            paused: false,
            dead: false,
        })
    }

    fn set_paused(&mut self, pause: bool) {
        if self.paused != pause && !self.dead {
            self.paused = pause;
            unsafe {
                libc::kill(
                    self.child.id() as i32,
                    if pause { libc::SIGSTOP } else { libc::SIGCONT },
                );
            }
        }
    }

    /// Drain to the newest frame; true when a texture is ready to paint.
    fn poll(&mut self, ctx: &egui::Context) -> bool {
        if !self.paused {
            loop {
                match self.rx.try_recv() {
                    Ok(frame) => {
                        let img = egui::ColorImage::from_rgba_unmultiplied(
                            [self.w as usize, self.h as usize],
                            &frame,
                        );
                        match &mut self.tex {
                            Some(tex) => tex.set(img, egui::TextureOptions::LINEAR),
                            None => {
                                self.tex = Some(ctx.load_texture(
                                    "live-wallpaper",
                                    img,
                                    egui::TextureOptions::LINEAR,
                                ))
                            }
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.dead = true;
                        break;
                    }
                }
            }
        }
        self.tex.is_some()
    }
}

impl Drop for LiveWallpaper {
    fn drop(&mut self) {
        // Un-stop first so the kill lands; reap so no zombie ffmpeg remains.
        unsafe {
            libc::kill(self.child.id() as i32, libc::SIGCONT);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn uv_full() -> Rect {
    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0))
}

fn expand_home(path: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", system::home_dir()),
        None => path.to_string(),
    }
}

/// Deterministic slideshow rotation from the wall-clock period: no state
/// to persist or desync. Sorted picture files only.
fn slideshow_current(dir: &str, mins: u32) -> Option<String> {
    let mut files: Vec<String> = fs::read_dir(expand_home(dir))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| {
                        ["jpg", "jpeg", "png", "webp", "gif", "bmp"]
                            .contains(&e.to_ascii_lowercase().as_str())
                    })
                    .unwrap_or(false)
        })
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    files.sort();
    if files.is_empty() {
        return None;
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    Some(files[((secs / (mins.max(1) as u64 * 60)) % files.len() as u64) as usize].clone())
}

struct DesktopApp {
    prefs: DesktopPrefs,
    selected: Option<String>,
    context_menu: Option<(Pos2, Option<String>)>,
    menu_section: MenuSection,
    path_input: String,
    installed: Vec<InstalledApp>,
    last_tick: u64,
    applied_scale: f32,
    toast: Option<(String, Instant)>,
    items: Vec<DeskItem>,
    drag: Option<(String, Vec2)>,
    resize_drag: Option<String>,
    desktop_files: Vec<std::path::PathBuf>,
    selected_file: Option<std::path::PathBuf>,
    icons: IconSet,
    live: Option<LiveWallpaper>,
    live_failed_for: String,
    windows: Option<WindowList>,
    batt_paused: bool,
    batt_checked: Instant,
}

impl DesktopApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        let prefs = system::load_prefs();
        theme::apply_mode(&cc.egui_ctx, prefs.desktop_light());
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let applied_scale = (prefs.ui_scale as f32 / 100.0).clamp(0.75, 2.0);
        cc.egui_ctx.set_zoom_factor(applied_scale);
        Self {
            prefs,
            selected: None,
            context_menu: None,
            menu_section: MenuSection::Main,
            path_input: String::new(),
            installed: scan_desktop_apps(),
            last_tick: 0,
            applied_scale,
            toast: None,
            items: load_items(),
            drag: None,
            resize_drag: None,
            desktop_files: scan_desktop_files(),
            selected_file: None,
            icons: IconSet::new(),
            live: None,
            live_failed_for: String::new(),
            windows: WindowList::start(),
            batt_paused: false,
            batt_checked: Instant::now(),
        }
    }

    fn show_toast(&mut self, msg: &str) {
        self.toast = Some((msg.to_string(), Instant::now()));
    }

    fn save(&self) {
        save_items(&self.items);
    }

    fn add_item(&mut self, key: String, screen: Rect) {
        if self.items.iter().any(|i| i.key == key) {
            self.show_toast("Item already on desktop");
            return;
        }
        let pos = free_slot(&self.items, screen);
        self.items.push(DeskItem {
            key,
            x: pos.x,
            y: pos.y,
            size: 54.0,
        });
        self.save();
        self.show_toast("Added to desktop");
    }

    fn remove_item(&mut self, key: &str) {
        self.items.retain(|i| i.key != key);
        self.save();
        if self.selected.as_deref() == Some(key) {
            self.selected = None;
        }
    }

    fn open_item(&mut self, ctx: &egui::Context, key: &str) {
        let _ = ctx;
        if let Some(id) = app_from_slug_any(key) {
            if id == AppId::Screenshot {
                launch_external(id);
                self.show_toast("Screenshot saved in Pictures");
                return;
            }
            if launch_external(id) {
                app_log(&format!("Opening {}", app_entry(id).name));
            } else if id != AppId::Network {
                self.show_toast(&format!("Could not open {}", app_entry(id).name));
            }
            return;
        }

        if let Some(app) = self.installed.iter().find(|a| a.id == key) {
            if launch_desktop_app(app) {
                app_log(&format!("Opening app {}", app.name));
            } else {
                self.show_toast(&format!("Could not open {}", app.name));
            }
            return;
        }

        if key.starts_with('/') || key.starts_with("file://") || key.starts_with("~") {
            let p = if key.starts_with("file://") {
                &key[7..]
            } else {
                key
            };
            let expanded = if p.starts_with("~/") {
                format!("{}/{}", system::home_dir(), &p[2..])
            } else {
                p.to_string()
            };
            if launch_path(&expanded) {
                app_log(&format!("Opening path {expanded}"));
            } else {
                self.show_toast(&format!("Could not open {expanded}"));
            }
            return;
        }

        self.show_toast(&format!("Could not find item {key}"));
    }

    fn item_display(&self, key: &str) -> (String, String, ItemIcon) {
        if let Some(id) = app_from_slug_any(key) {
            let entry = app_entry(id);
            return (
                entry.name.to_string(),
                entry.subtitle.to_string(),
                ItemIcon::Kind(entry.icon),
            );
        }

        if let Some(app) = self.installed.iter().find(|a| a.id == key) {
            let icon = if app.icon.is_empty() {
                ItemIcon::Kind(IconKind::Generic)
            } else {
                ItemIcon::Name(app.icon.clone())
            };
            return (app.name.clone(), app.comment.clone(), icon);
        }

        let p = if key.starts_with("file://") {
            &key[7..]
        } else {
            key
        };
        let name = std::path::Path::new(p)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(p)
            .to_string();

        let kind = if std::path::Path::new(p).is_dir() {
            ItemIcon::Kind(IconKind::Files)
        } else if let Some(ext) = std::path::Path::new(p).extension().and_then(|e| e.to_str()) {
            let ext = ext.to_lowercase();
            if ["png", "jpg", "jpeg", "webp", "gif", "bmp"].contains(&ext.as_str()) {
                ItemIcon::Name(p.to_string())
            } else if ["txt", "md", "rs", "toml", "json", "log"].contains(&ext.as_str()) {
                ItemIcon::Kind(IconKind::Notepad)
            } else {
                ItemIcon::Kind(IconKind::Generic)
            }
        } else {
            ItemIcon::Kind(IconKind::Generic)
        };

        (name, p.to_string(), kind)
    }

    fn terminal_dir_for(&self, key: &str) -> Option<String> {
        if let Some(id) = app_from_slug_any(key) {
            if id == AppId::Files || id == AppId::ThisPc {
                return Some(system::home_dir());
            }
            if id == AppId::Trash {
                let trash = format!("{}/.local/share/Trash", system::home_dir());
                return Some(if std::path::Path::new(&trash).is_dir() {
                    trash
                } else {
                    system::home_dir()
                });
            }
            return None;
        }
        if self.installed.iter().any(|a| a.id == key) {
            return None;
        }
        let p = if key.starts_with("file://") {
            &key[7..]
        } else {
            key
        };
        let path = std::path::Path::new(p);
        if path.is_dir() {
            Some(p.to_string())
        } else {
            path.parent().map(|parent| parent.to_string_lossy().to_string())
        }
    }

    fn create_new_item(&mut self, directory: bool, template: Option<&std::path::Path>, screen: Rect) {
        let desktop = format!("{}/Desktop", system::home_dir());
        let _ = fs::create_dir_all(&desktop);

        if let Some(tpl) = template {
            let tpl_name = tpl.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Document.txt".to_string());
            let (stem, ext) = split_stem_ext(&tpl_name);
            let mut index = 1;
            let (path, mut dest_file) = loop {
                let candidate = candidate_name(&desktop, &stem, &ext, index);
                match fs::OpenOptions::new().write(true).create_new(true).open(&candidate) {
                    Ok(f) => break (candidate, f),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => index += 1,
                    Err(_) => {
                        self.show_toast("Could not create item from template");
                        return;
                    }
                }
            };
            let dest_path = std::path::Path::new(&path);
            let mut success = false;
            match Ok::<_, std::io::Error>(&mut dest_file) {
                Ok(mut dest_file) => {
                    if let Ok(mut src_file) = fs::File::open(tpl) {
                        if std::io::copy(&mut src_file, &mut dest_file).is_ok() {
                            success = true;
                        }
                    }
                }
                Err(_) => {}
            }
            #[cfg(unix)]
            if success {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = fs::metadata(tpl) {
                    let _ = fs::set_permissions(dest_path, fs::Permissions::from_mode(meta.permissions().mode()));
                }
            }
            if success {
                if let Some(name) = dest_path.file_name() {
                    self.show_toast(&format!("Created {}", name.to_string_lossy()));
                }
                self.scan_desktop(screen);
                self.add_item(path.clone(), screen);
            } else {
                let _ = fs::remove_file(dest_path);
                self.show_toast("Could not create item from template");
            }
        } else {
            let base = if directory { "New Folder" } else { "New Document" };
            let ext = if directory { "" } else { ".txt" };
            let mut index = 1;
            let path = loop {
                let candidate = candidate_name(&desktop, base, ext, index);
                let res = if directory {
                    fs::create_dir(&candidate)
                } else {
                    fs::OpenOptions::new().write(true).create_new(true).open(&candidate).map(|_| ())
                };
                match res {
                    Ok(_) => break candidate,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        index += 1;
                        continue;
                    }
                    Err(e) => {
                        self.show_toast(&format!("Could not create item: {e}"));
                        return;
                    }
                }
            };
            if let Some(name) = std::path::Path::new(&path).file_name() {
                self.show_toast(&format!("Created {}", name.to_string_lossy()));
            }
            self.scan_desktop(screen);
            self.add_item(path.clone(), screen);
        }
    }

    /// Keep Desktop-folder files visible as desktop items: files created
    /// outside the shell (File Manager, terminal, templates) appear, and
    /// items pointing at deleted Desktop files are pruned. App shortcuts
    /// and paths outside ~/Desktop are untouched, so remove/add/drag/resize
    /// keep working for them.
    fn scan_desktop(&mut self, screen: Rect) {
        self.desktop_files = scan_desktop_files();
        let desktop_dir = format!("{}/Desktop/", system::home_dir());
        let before = self.items.len();
        self.items.retain(|i| {
            !(i.key.starts_with(&desktop_dir) && !std::path::Path::new(&i.key).exists())
        });
        let mut changed = self.items.len() != before;
        for path in self.desktop_files.clone() {
            let key = path.to_string_lossy().to_string();
            if !self.items.iter().any(|i| i.key == key) {
                let pos = free_slot(&self.items, screen);
                self.items.push(DeskItem { key, x: pos.x, y: pos.y, size: 54.0 });
                changed = true;
            }
        }
        if changed {
            self.save();
        }
    }


    fn paint_dim(&self, painter: &egui::Painter, rect: Rect) {
        if self.prefs.wallpaper_dim > 0 {
            painter.rect_filled(
                rect,
                Rounding::ZERO,
                Color32::from_black_alpha((self.prefs.wallpaper_dim * 255 / 100) as u8),
            );
        }
    }

    /// Paint a still honouring wallpaper_fit. False = undecodable.
    fn paint_image(
        &mut self,
        ctx: &egui::Context,
        painter: &egui::Painter,
        rect: Rect,
        path: &str,
    ) -> bool {
        let ppp = ctx.pixels_per_point();
        let w_px = (rect.width() * ppp).round().max(1.0) as u32;
        let h_px = (rect.height() * ppp).round().max(1.0) as u32;
        let fit = self.prefs.wallpaper_fit.clone();
        let Some((tex, tw, th)) = self.icons.wallpaper(ctx, path, w_px, h_px, &fit) else {
            return false;
        };
        painter.rect_filled(rect, Rounding::ZERO, Color32::from_rgb(0x0B, 0x0E, 0x15));
        let img = Vec2::new(tw as f32 / ppp, th as f32 / ppp);
        match fit.as_str() {
            "tile" => {
                let mut y = rect.top();
                while y < rect.bottom() {
                    let mut x = rect.left();
                    while x < rect.right() {
                        painter.image(
                            tex.id(),
                            Rect::from_min_size(Pos2::new(x, y), img),
                            uv_full(),
                            Color32::WHITE,
                        );
                        x += img.x.max(1.0);
                    }
                    y += img.y.max(1.0);
                }
            }
            "center" | "fit" => {
                let r = Rect::from_center_size(rect.center(), img.min(rect.size()));
                painter.image(tex.id(), r, uv_full(), Color32::WHITE);
            }
            _ => {
                painter.image(tex.id(), rect, uv_full(), Color32::WHITE);
            }
        }
        true
    }

    fn live_should_pause(&mut self) -> bool {
        if self.prefs.wallpaper_pause_battery
            && self.batt_checked.elapsed() > Duration::from_secs(5)
        {
            self.batt_checked = Instant::now();
            self.batt_paused = system::battery_info()
                .map(|b| b.status.eq_ignore_ascii_case("Discharging"))
                .unwrap_or(false);
        }
        if self.prefs.wallpaper_pause_battery && self.batt_paused {
            return true;
        }
        if self.prefs.wallpaper_pause_fullscreen {
            if let Some(wl) = &self.windows {
                if let Ok(list) = wl.list.lock() {
                    return list
                        .iter()
                        .any(|w| w.fullscreen && w.activated && w.app_id != "infinity-desktop");
                }
            }
        }
        false
    }

    fn paint_wallpaper(&mut self, ctx: &egui::Context, painter: &egui::Painter, rect: Rect) {
        fn bloom(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32, layers: u32) {
            for i in 0..layers {
                let t = i as f32 / layers as f32;
                let r = radius * (1.0 - t * 0.72);
                let alpha = ((t * 0.9 + 0.1) * color.a() as f32) as u8;
                painter.circle_filled(
                    center + Vec2::new(t * 26.0, -t * 20.0),
                    r,
                    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha),
                );
            }
        }
        // Real picture first: a custom image or one of the built-in presets
        // installed in /usr/share/backgrounds/infinity (or the user's home).
        let ppp = ctx.pixels_per_point();
        let w_px = (rect.width() * ppp).round().max(1.0) as u32;
        let h_px = (rect.height() * ppp).round().max(1.0) as u32;
        let wp = self.prefs.wallpaper.clone();
        // Solid colour wallpaper.
        if let Some(hex) = wp.strip_prefix("color:#") {
            if let Ok(rgb) = u32::from_str_radix(hex, 16) {
                painter.rect_filled(
                    rect,
                    Rounding::ZERO,
                    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8),
                );
                self.paint_dim(painter, rect);
                return;
            }
        }
        // Live video / animated image wallpaper.
        if let Some(path) = wp.strip_prefix("live:") {
            let path = path.to_string();
            let stale = self
                .live
                .as_ref()
                .map(|l| l.path != path || l.dead)
                .unwrap_or(false);
            if stale {
                self.live = None; // Drop kills ffmpeg
            }
            if self.live.is_none() && self.live_failed_for != path {
                self.live =
                    LiveWallpaper::spawn(&path, w_px, h_px, self.prefs.wallpaper_live_fps);
                if self.live.is_none() {
                    self.live_failed_for = path.clone();
                }
            }
            let pause = self.live_should_pause();
            let mut painted = false;
            let mut dead = false;
            if let Some(live) = &mut self.live {
                live.set_paused(pause);
                if live.poll(ctx) {
                    if let Some(tex) = &live.tex {
                        painter.image(tex.id(), rect, uv_full(), Color32::WHITE);
                        painted = true;
                    }
                }
                dead = live.dead;
            }
            if dead {
                self.live_failed_for = path.clone();
            }
            if painted {
                self.paint_dim(painter, rect);
                return;
            }
            // Fallback still: poster frame, then the gradient below.
            if !self.prefs.wallpaper_poster.is_empty() {
                let poster = self.prefs.wallpaper_poster.clone();
                if self.paint_image(ctx, painter, rect, &poster) {
                    self.paint_dim(painter, rect);
                    return;
                }
            }
        } else if self.live.is_some() {
            self.live = None; // switched away from live: stop ffmpeg now
        }
        // Slideshow folder.
        if let Some(dir) = wp.strip_prefix("slideshow:") {
            if let Some(path) = slideshow_current(dir, self.prefs.wallpaper_slideshow_mins) {
                if self.paint_image(ctx, painter, rect, &path) {
                    self.paint_dim(painter, rect);
                    return;
                }
            }
        }
        let image_path = match self.prefs.wallpaper.strip_prefix("image:") {
            Some(path) => Some(expand_home(path)),
            None => {
                let preset = self.prefs.wallpaper.as_str();
                let user_file = format!(
                    "{}/.local/share/backgrounds/infinity/{preset}.png",
                    system::home_dir()
                );
                if std::path::Path::new(&user_file).is_file() {
                    Some(user_file)
                } else {
                    icons::wallpaper_file(preset)
                }
            }
        };
        if let Some(path) = image_path {
            if self.paint_image(ctx, painter, rect, &path) {
                self.paint_dim(painter, rect);
                return;
            }
        }
        // Fallback (no picture file): procedural gradient wallpaper.
        let id = match self.prefs.wallpaper.as_str() {
            "ocean" => "ocean",
            "sunset" => "sunset",
            "aurora" => "aurora",
            "lilac" => "lilac",
            "graphite" => "graphite",
            _ => "bloom",
        };
        let (bg, c1, c2, c3) = match id {
            "ocean" => (
                Color32::from_rgb(0x04, 0x12, 0x20),
                Color32::from_rgb(0x0B, 0x8F, 0xA6),
                Color32::from_rgb(0x1D, 0x5F, 0xD8),
                Color32::from_rgb(0x10, 0xB9, 0x8A),
            ),
            "sunset" => (
                Color32::from_rgb(0x16, 0x08, 0x14),
                Color32::from_rgb(0xF0, 0x6A, 0x3B),
                Color32::from_rgb(0xC0, 0x3A, 0x8E),
                Color32::from_rgb(0x5B, 0x2A, 0xA8),
            ),
            "aurora" => (
                Color32::from_rgb(0x04, 0x13, 0x12),
                Color32::from_rgb(0x1F, 0xC8, 0x8A),
                Color32::from_rgb(0x2B, 0x8A, 0xE0),
                Color32::from_rgb(0x7A, 0x4A, 0xE0),
            ),
            "lilac" => (
                Color32::from_rgb(0x0F, 0x0A, 0x20),
                Color32::from_rgb(0x8B, 0x5C, 0xF6),
                Color32::from_rgb(0xE0, 0x6A, 0xC8),
                Color32::from_rgb(0x4A, 0x5A, 0xE8),
            ),
            "graphite" => (
                Color32::from_rgb(0x0C, 0x0F, 0x14),
                Color32::from_rgb(0x3A, 0x44, 0x55),
                Color32::from_rgb(0x26, 0x30, 0x40),
                Color32::from_rgb(0x1B, 0x22, 0x2E),
            ),
            _ => (
                Color32::from_rgb(0x06, 0x09, 0x12),
                Color32::from_rgb(0x25, 0x63, 0xEB),
                Color32::from_rgb(0x7C, 0x3A, 0xED),
                Color32::from_rgb(0x0E, 0x74, 0x90),
            ),
        };
        painter.rect_filled(rect, Rounding::ZERO, bg);
        let w = rect.width();
        let h = rect.height();
        bloom(painter, Pos2::new(rect.left() + w * 0.66, rect.top() + h * 0.50), h * 0.56, c1, 14);
        bloom(painter, Pos2::new(rect.left() + w * 0.80, rect.top() + h * 0.72), h * 0.36, c2, 10);
        bloom(painter, Pos2::new(rect.left() + w * 0.20, rect.top() + h * 0.94), h * 0.42, c3, 10);
        bloom(painter, Pos2::new(rect.left() + w * 0.30, rect.top() + h * 0.20), h * 0.28, c1, 8);
        let p1 = Pos2::new(rect.left() + w * 0.42, rect.top() + h * 0.08);
        let p2 = Pos2::new(rect.left() + w * 0.92, rect.top() + h * 0.36);
        painter.line_segment([p1, p2], Stroke::new(1.0, Color32::from_white_alpha(10)));
        painter.line_segment(
            [p1 + Vec2::new(0.0, 14.0), p2 + Vec2::new(0.0, 14.0)],
            Stroke::new(1.0, Color32::from_white_alpha(8)),
        );
    }

    fn draw_desktop_icons(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, screen: Rect) {
        let ppp = ctx.pixels_per_point();
        let taskbar_h = 56.0;

        let ctrl_scroll = ctx.input(|i| {
            if i.modifiers.ctrl {
                i.smooth_scroll_delta.y
            } else {
                0.0
            }
        });

        if ctrl_scroll != 0.0 && screen.contains(ctx.input(|i| i.pointer.hover_pos()).unwrap_or_default()) {
            let delta = ctrl_scroll.signum() * 4.0;
            for it in &mut self.items {
                it.size = clamp_icon_size(it.size + delta);
            }
            self.save();
        }

        let items_cloned = self.items.clone();
        let mut open_target: Option<String> = None;
        let mut move_finished: Option<String> = None;
        let mut resize_finished: Option<(String, f32)> = None;

        for item in items_cloned {
            self.draw_one_item(ui, ctx, screen, &item, ppp, taskbar_h, &mut open_target, &mut move_finished, &mut resize_finished);
        }

        if let Some(key) = open_target {
            self.context_menu = None;
            self.open_item(ctx, &key);
        }

        if let Some(key) = move_finished {
            self.save();
            let name = self.item_display(&key).0;
            self.show_toast(&format!("Moved {}", name));
        }

        if let Some((_key, sz)) = resize_finished {
            self.save();
            self.show_toast(&format!("Icon size: {}px", sz as i32));
        }
    }

    fn draw_one_item(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        screen: Rect,
        item: &DeskItem,
        ppp: f32,
        taskbar_h: f32,
        open_target: &mut Option<String>,
        move_finished: &mut Option<String>,
        resize_finished: &mut Option<(String, f32)>,
    ) {
        let w = 96.0f32.max(item.size + 44.0);
        let h = item.size + 62.0; // icon + gap + 2 label lines, no spill

        // Keep the whole cell (and its centered label) off the screen edge:
        // persisted/dragged items at x=0 clipped left-column labels.
        let min_x = screen.min.x + 8.0;
        let max_x = (screen.right() - w).max(min_x);
        let max_y = (screen.bottom() - taskbar_h - h).max(0.0);
        let draw_x = item.x.clamp(min_x, max_x);
        let draw_y = item.y.clamp(0.0, max_y);

        let rect = Rect::from_min_size(Pos2::new(draw_x, draw_y), Vec2::new(w, h));

        if let Some((ref dragging_key, offset)) = self.drag {
            if dragging_key == &item.key {
                if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                    let raw_x = pos.x - offset.x;
                    let raw_y = pos.y - offset.y;
                    let cx = raw_x.clamp(min_x, max_x);
                    let cy = raw_y.clamp(0.0, max_y);
                    if let Some(it) = self.items.iter_mut().find(|i| i.key == item.key) {
                        it.x = snap_to_pixel(cx, ppp);
                        it.y = snap_to_pixel(cy, ppp);
                    }
                }
                if ctx.input(|i| i.pointer.any_released()) {
                    self.drag = None;
                    *move_finished = Some(item.key.clone());
                }
            }
        }

        if let Some(ref resizing_key) = self.resize_drag {
            if resizing_key == &item.key {
                if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                    let new_w_approx = pos.x - rect.left() - 44.0;
                    let new_h_approx = pos.y - rect.top() - 62.0;
                    let target_sz = clamp_icon_size(new_w_approx.max(new_h_approx));
                    if let Some(it) = self.items.iter_mut().find(|i| i.key == item.key) {
                        it.size = target_sz;
                    }
                }
                if ctx.input(|i| i.pointer.any_released()) {
                    let final_sz = self.items.iter().find(|i| i.key == item.key).map(|i| i.size).unwrap_or(item.size);
                    self.resize_drag = None;
                    *resize_finished = Some((item.key.clone(), final_sz));
                }
            }
        }

        let response = ui.interact(rect, egui::Id::new(("desktop-item", &item.key)), egui::Sense::click_and_drag());

        if response.drag_started() {
            self.selected = Some(item.key.clone());
            self.context_menu = None;
            let pointer_pos = ctx.input(|i| i.pointer.interact_pos()).unwrap_or(rect.min);
            self.drag = Some((item.key.clone(), pointer_pos - rect.min));
        }

        if response.clicked() {
            self.selected = Some(item.key.clone());
            self.selected_file = if item.key.starts_with('/') {
                Some(std::path::PathBuf::from(&item.key))
            } else {
                None
            };
            self.context_menu = None;
            *open_target = Some(item.key.clone());
        }

        if response.secondary_clicked() {
            self.selected = Some(item.key.clone());
            self.selected_file = if item.key.starts_with('/') {
                Some(std::path::PathBuf::from(&item.key))
            } else {
                None
            };
            self.context_menu = Some((ctx.input(|i| i.pointer.interact_pos()).unwrap_or(rect.center()), Some(item.key.clone())));
            self.menu_section = MenuSection::Main;
        }

        let is_selected = self.selected.as_ref() == Some(&item.key);
        let is_hovered = response.hovered();

        if is_selected || is_hovered {
            let inset = rect.shrink(3.0);
            ui.painter().rect_filled(
                inset.translate(Vec2::new(0.0, 2.0)),
                egui::Rounding::same(16.0),
                Color32::from_black_alpha(70),
            );
            let fill = if is_selected {
                let a = self.prefs.accent;
                Color32::from_rgba_unmultiplied(
                    ((255u16 + a.r() as u16) / 2) as u8,
                    ((255u16 + a.g() as u16) / 2) as u8,
                    ((255u16 + a.b() as u16) / 2) as u8,
                    64,
                )
            } else {
                Color32::from_white_alpha(26)
            };
            let stroke = Stroke::new(
                1.0,
                Color32::from_white_alpha(if is_selected { 90 } else { 50 }),
            );
            ui.painter().rect(inset, egui::Rounding::same(16.0), fill, stroke);
            let highlight_alpha = if is_selected { 110 } else { 60 };
            ui.painter().line_segment(
                [
                    Pos2::new(inset.min.x + 16.0, inset.min.y + 1.0),
                    Pos2::new(inset.max.x - 16.0, inset.min.y + 1.0),
                ],
                Stroke::new(1.0, Color32::from_white_alpha(highlight_alpha)),
            );
        }

        let (name, subtitle, icon_info) = self.item_display(&item.key);

        let icon_sz = item.size;
        let icon_center_x = rect.center().x;
        let icon_top_y = rect.min.y + 4.0;
        let icon_rect = Rect::from_center_size(
            Pos2::new(icon_center_x, icon_top_y + icon_sz / 2.0),
            Vec2::splat(icon_sz),
        );
        let snapped_icon_rect = Rect::from_min_max(
            Pos2::new(snap_to_pixel(icon_rect.min.x, ppp), snap_to_pixel(icon_rect.min.y, ppp)),
            Pos2::new(snap_to_pixel(icon_rect.max.x, ppp), snap_to_pixel(icon_rect.max.y, ppp)),
        );

        let px = icon_px(ctx, snapped_icon_rect);

        let tex = match &icon_info {
            ItemIcon::Kind(k) => self.icons.texture(ctx, *k, px),
            ItemIcon::Name(n) => {
                let t = self.icons.texture_for_name(ctx, n, px);
                if t.is_some() {
                    t
                } else {
                    self.icons.texture(ctx, IconKind::Generic, px)
                }
            }
        };

        let kind_for_paint = match &icon_info {
            ItemIcon::Kind(k) => *k,
            ItemIcon::Name(_) => IconKind::Generic,
        };

        paint_icon(ui, snapped_icon_rect, tex.as_ref(), kind_for_paint);

        let font_sz = (item.size * 0.22).clamp(11.0, 15.0);
        let font_id = FontId::proportional(font_sz);
        let max_text_w = (rect.width() - 10.0).max(10.0);
        let mut job = egui::text::LayoutJob::single_section(
            name.clone(),
            egui::TextFormat { font_id, color: Color32::WHITE, ..Default::default() },
        );
        job.halign = egui::Align::Center;
        job.wrap.max_width = max_text_w;
        job.wrap.max_rows = 2;
        job.wrap.break_anywhere = true;
        job.wrap.overflow_character = Some('…');
        let galley = ui.fonts(|f| f.layout_job(job));

        // Centered LayoutJob rows are offset within wrap.max_width and
        // painter.galley() adds those offsets, so anchor by the galley's
        // bounding box (subtract galley.rect.min.x); omitting it double-
        // shifts the label left when a centered row overflows, clipping
        // leading characters at the screen edge. Clamp the bounding box
        // inside the screen as a final guard.
        let desired_left = rect.center().x - galley.rect.width() / 2.0;
        let min_left = screen.min.x + 4.0;
        let max_left = (screen.max.x - 4.0 - galley.rect.width()).max(min_left);
        let clamped_left = desired_left.clamp(min_left, max_left);
        let text_x = snap_to_pixel(clamped_left - galley.rect.min.x, ppp);
        let text_y = snap_to_pixel(icon_top_y + icon_sz + 6.0, ppp);
        let text_pos = Pos2::new(text_x, text_y);

        let pill_w = galley.rect.width() + 16.0;
        let pill_h = galley.rect.height() + 6.0;
        let pill_x = (clamped_left - 8.0).clamp(screen.min.x + 2.0, (screen.max.x - 2.0 - pill_w).max(screen.min.x + 2.0));
        let pill_y = text_y - 3.0;
        let pill_rect = Rect::from_min_size(Pos2::new(pill_x, pill_y), Vec2::new(pill_w, pill_h));
        let pill_radius = (pill_h / 2.0).min(10.0);
        ui.painter().rect(
            pill_rect,
            egui::Rounding::same(pill_radius),
            Color32::from_black_alpha(105),
            Stroke::new(1.0, Color32::from_white_alpha(if is_selected { 36 } else { 18 })),
        );

        let shadow_pos = Pos2::new(text_pos.x, text_pos.y + 1.0 / ppp);
        ui.painter().galley(shadow_pos, galley.clone(), Color32::from_black_alpha(160));
        ui.painter().galley(text_pos, galley, Color32::WHITE);

        if is_hovered && self.drag.is_none() {
            response.on_hover_text(format!("{} ({})", name, subtitle));
        }

        if is_selected {
            let handle_sz = 18.0;
            let handle_rect = Rect::from_min_size(
                Pos2::new(rect.max.x - handle_sz - 2.0, rect.max.y - handle_sz - 2.0),
                Vec2::splat(handle_sz),
            );
            let center = handle_rect.center();
            ui.painter().circle_filled(center + Vec2::new(0.0, 1.0), 8.0, Color32::from_black_alpha(80));
            ui.painter().circle_filled(center, 8.0, Color32::from_white_alpha(200));
            ui.painter().circle_stroke(center, 8.0, Stroke::new(1.5, self.prefs.accent));
            let grip_stroke = Stroke::new(1.2, Color32::from_rgba_unmultiplied(27, 34, 48, 180));
            ui.painter().line_segment(
                [center + Vec2::new(-3.0, 1.0), center + Vec2::new(1.0, -3.0)],
                grip_stroke,
            );
            ui.painter().line_segment(
                [center + Vec2::new(-1.0, 3.0), center + Vec2::new(3.0, -1.0)],
                grip_stroke,
            );

            let handle_resp = ui.interact(handle_rect, egui::Id::new(("resize", &item.key)), egui::Sense::click_and_drag());
            if handle_resp.drag_started() {
                self.resize_drag = Some(item.key.clone());
                self.context_menu = None;
            }
        }
    }


    fn draw_context_menu(&mut self, ctx: &egui::Context, screen: Rect) {
        let Some((pos, target)) = self.context_menu.clone() else { return; };
        let pal = theme::palette(self.prefs.menus_light());
        let taskbar_h = TASKBAR_H;
        let templates = if target.is_none() { scan_templates() } else { Vec::new() };
        let max_h = 560.0 + templates.len() as f32 * 36.0;
        let x = pos.x.clamp(screen.min.x, (screen.max.x - 280.0).max(screen.min.x));
        let y = pos.y.clamp(screen.min.y, (screen.max.y - taskbar_h - max_h).max(screen.min.y));

        #[derive(Clone)]
        enum MenuAction {
            Open(String),
            OpenTerm(String),
            OpenTermHome,
            Remove(String),
            Select(String),
            SetIconSize(Option<String>, f32),
            NewFolder,
            NewDoc,
            NewTemplate(std::path::PathBuf),
            Section(MenuSection),
            AddApp(String),
            AddPath(String),
            Wallpaper,
            Display,
            Screenshot,
            ThisPc,
            Refresh,
            Back,
        }

        let mut action: Option<MenuAction> = None;
        let mut path_input = std::mem::take(&mut self.path_input);
        let target_after = target.clone();
        let target_name = target.as_ref().map(|k| {
            let (name, _, _) = self.item_display(k);
            name
        });
        let terminal_dir = target.as_ref().and_then(|k| self.terminal_dir_for(k));
        // Real app icons for the Add-app rows, resolved before the menu Area.
        let menu_icon_px = (18.0 * ctx.pixels_per_point()).ceil().clamp(18.0, 72.0) as u32;
        let removed_builtins: Vec<(String, String, Option<egui::TextureHandle>)> =
            DESKTOP_APPS.iter().filter_map(|app_id| {
                let slug = app_slug(*app_id);
                if !self.items.iter().any(|i| i.key == slug) {
                    let entry = app_entry(*app_id);
                    let tex = self.icons.texture(ctx, entry.icon, menu_icon_px);
                    Some((slug.to_string(), entry.name.to_string(), tex))
                } else {
                    None
                }
            }).collect();
        let installed_list: Vec<(String, String, Option<egui::TextureHandle>)> =
            self.installed.iter().filter_map(|ia| {
                let key = ia.id.clone();
                if !self.items.iter().any(|i| i.key == key) {
                    let tex = if ia.icon.is_empty() {
                        None
                    } else {
                        self.icons.texture_for_name(ctx, &ia.icon, menu_icon_px)
                    };
                    Some((key, ia.name.clone(), tex))
                } else {
                    None
                }
            }).collect();
        let home = system::home_dir();
        let desktop_dir = format!("{home}/Desktop");
        let terminal_here = if std::path::Path::new(&desktop_dir).is_dir() { desktop_dir } else { home.clone() };
        let quick_paths: Vec<(String, String)> = {
            let mut v = Vec::new();
            for (label, path) in [
                ("Home", home.clone()),
                ("Desktop", format!("{home}/Desktop")),
                ("Documents", format!("{home}/Documents")),
                ("Downloads", format!("{home}/Downloads")),
                ("Pictures", format!("{home}/Pictures")),
            ] {
                if std::path::Path::new(&path).exists() {
                    v.push((label.to_string(), path));
                }
            }
            v
        };
        let section = self.menu_section;
        let desktop_terminal_dir = terminal_here;

        egui::Area::new(egui::Id::new("desktop_context_menu"))
            .fixed_pos(Pos2::new(x, y))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 2.0);
                theme::apply_menu_visuals(ui, &pal);
                theme::menu_frame(&pal).show(ui, |ui| {
                    ui.set_width(280.0);

                    let menu_row = |ui: &mut egui::Ui, label: &str, kind: &str, tex: Option<&egui::TextureHandle>, pal: &theme::Palette| -> bool {
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(272.0, 34.0), egui::Sense::click());
                        let hovered = resp.hovered();
                        if hovered {
                            ui.painter().rect_filled(rect, 10.0, pal.menu_hover);
                        }
                        let icon_center = Pos2::new(rect.min.x + 18.0, rect.center().y);
                        if let Some(tex) = tex {
                            let icon_rect = Rect::from_center_size(icon_center, Vec2::splat(18.0));
                            ui.painter().image(
                                tex.id(),
                                icon_rect,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        } else {
                            draw_menu_icon(ui.painter(), icon_center, kind, pal.text);
                        }
                        ui.painter().text(
                            Pos2::new(rect.min.x + 38.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            label,
                            egui::FontId::proportional(12.5),
                            pal.text,
                        );
                        resp.clicked()
                    };

                    match section {
                        MenuSection::Main => {
                            if let Some(key) = target {
                                if let Some(name) = target_name {
                                    if menu_row(ui, &format!("Open \"{}\"", name), "open", None, &pal) {
                                        action = Some(MenuAction::Open(key.clone()));
                                    }
                                }
                                if terminal_dir.is_some() {
                                    if menu_row(ui, "Open Terminal here", "terminal", None, &pal) {
                                        action = Some(MenuAction::OpenTerm(terminal_dir.unwrap()));
                                    }
                                }
                                if menu_row(ui, "Icon size", "display", None, &pal) {
                                    action = Some(MenuAction::Section(MenuSection::IconSize));
                                }
                                if menu_row(ui, "Remove from desktop", "remove", None, &pal) {
                                    action = Some(MenuAction::Remove(key.clone()));
                                }
                                if menu_row(ui, "Select", "select", None, &pal) {
                                    action = Some(MenuAction::Select(key));
                                }
                            } else {
                                if menu_row(ui, "New folder", "folder", None, &pal) {
                                    action = Some(MenuAction::NewFolder);
                                }
                                if menu_row(ui, "New document", "doc", None, &pal) {
                                    action = Some(MenuAction::NewDoc);
                                }
                                for tpl in &templates {
                                    if let Some(name) = tpl.file_name() {
                                        let (stem, _) = split_stem_ext(&name.to_string_lossy());
                                        if menu_row(ui, &format!("New {stem}"), "doc", None, &pal) {
                                            action = Some(MenuAction::NewTemplate(tpl.clone()));
                                        }
                                    }
                                }
                                theme::menu_separator(ui, &pal);
                                if menu_row(ui, "Add app shortcut", "add-app", None, &pal) {
                                    action = Some(MenuAction::Section(MenuSection::AddApp));
                                }
                                if menu_row(ui, "Add file/folder shortcut", "add-path", None, &pal) {
                                    action = Some(MenuAction::Section(MenuSection::AddPath));
                                }
                                theme::menu_separator(ui, &pal);
                                if !desktop_terminal_dir.is_empty() {
                                    if menu_row(ui, "Open Terminal here", "terminal", None, &pal) {
                                        action = Some(MenuAction::OpenTerm(desktop_terminal_dir));
                                    }
                                }
                                if menu_row(ui, "Open Terminal", "terminal", None, &pal) {
                                    action = Some(MenuAction::OpenTermHome);
                                }
                                if menu_row(ui, "Change wallpaper", "wallpaper", None, &pal) {
                                    action = Some(MenuAction::Wallpaper);
                                }
                                if menu_row(ui, "Display settings", "display", None, &pal) {
                                    action = Some(MenuAction::Display);
                                }
                                if menu_row(ui, "Icon size", "display", None, &pal) {
                                    action = Some(MenuAction::Section(MenuSection::IconSize));
                                }
                                theme::menu_separator(ui, &pal);
                                if menu_row(ui, "Take screenshot", "screenshot", None, &pal) {
                                    action = Some(MenuAction::Screenshot);
                                }
                                if menu_row(ui, "This PC (Disks)", "drives", None, &pal) {
                                    action = Some(MenuAction::ThisPc);
                                }
                                if menu_row(ui, "Refresh desktop", "refresh", None, &pal) {
                                    action = Some(MenuAction::Refresh);
                                }
                            }
                        }
                        MenuSection::AddApp => {
                            if menu_row(ui, "← Back", "back", None, &pal) {
                                action = Some(MenuAction::Back);
                            }
                            theme::menu_separator(ui, &pal);
                            egui::ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                                let mut add_slug = None;
                                for (slug, name, tex) in removed_builtins {
                                    if menu_row(ui, &name, "app", tex.as_ref(), &pal) {
                                        add_slug = Some(slug);
                                    }
                                }
                                for (key, name, tex) in installed_list {
                                    if menu_row(ui, &name, "app", tex.as_ref(), &pal) {
                                        add_slug = Some(key);
                                    }
                                }
                                if let Some(s) = add_slug {
                                    action = Some(MenuAction::AddApp(s));
                                }
                            });
                        }
                        MenuSection::AddPath => {
                            if menu_row(ui, "← Back", "back", None, &pal) {
                                action = Some(MenuAction::Back);
                            }
                            theme::menu_separator(ui, &pal);
                            ui.horizontal(|ui| {
                                ui.label("Quick:");
                                for (label, path_val) in quick_paths {
                                    let (rect, resp) = ui.allocate_exact_size(ui.fonts(|f| f.layout_no_wrap(label.clone(), egui::FontId::proportional(12.0), pal.text)).size() + egui::vec2(12.0, 6.0), egui::Sense::click());
                                    if resp.hovered() {
                                        ui.painter().rect_filled(rect, 10.0, pal.menu_hover);
                                    }
                                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(12.0), pal.text);
                                    if resp.clicked() {
                                        action = Some(MenuAction::AddPath(path_val.clone()));
                                    }
                                }
                            });
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                let te = egui::TextEdit::singleline(&mut path_input).hint_text("/path/to/file or folder");
                                let res = ui.add(te);
                                if res.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                    action = Some(MenuAction::AddPath(path_input.clone()));
                                }
                                if ui.button("Add").clicked() {
                                    action = Some(MenuAction::AddPath(path_input.clone()));
                                }
                            });
                        }
                        MenuSection::IconSize => {
                            if menu_row(ui, "← Back", "back", None, &pal) {
                                action = Some(MenuAction::Back);
                            }
                            theme::menu_separator(ui, &pal);
                            let item_target = target.clone();
                            if menu_row(ui, "Small (42px)", "display", None, &pal) {
                                action = Some(MenuAction::SetIconSize(item_target.clone(), 42.0));
                            }
                            if menu_row(ui, "Medium (54px)", "display", None, &pal) {
                                action = Some(MenuAction::SetIconSize(item_target.clone(), 54.0));
                            }
                            if menu_row(ui, "Large (72px)", "display", None, &pal) {
                                action = Some(MenuAction::SetIconSize(item_target.clone(), 72.0));
                            }
                            if menu_row(ui, "Extra Large (96px)", "display", None, &pal) {
                                action = Some(MenuAction::SetIconSize(item_target, 96.0));
                            }
                        }
                    }
                });
            });

        self.path_input = path_input;

        if let Some(act) = action {
            self.context_menu = None;
            self.menu_section = MenuSection::Main;
            match act {
                MenuAction::Open(k) => self.open_item(ctx, &k),
                MenuAction::OpenTerm(d) => { let _ = launch_terminal_in(&d); }
                MenuAction::OpenTermHome => {
                    let _ = launch_terminal_in(&system::home_dir());
                }
                MenuAction::Remove(k) => self.remove_item(&k),
                MenuAction::Select(k) => self.selected = Some(k),
                MenuAction::SetIconSize(target_opt, sz) => {
                    if let Some(k) = target_opt {
                        if let Some(it) = self.items.iter_mut().find(|i| i.key == k) {
                            it.size = sz;
                        }
                    } else {
                        for it in &mut self.items {
                            it.size = sz;
                        }
                    }
                    self.save();
                }
                MenuAction::NewFolder => self.create_new_item(true, None, screen),
                MenuAction::NewDoc => self.create_new_item(false, None, screen),
                MenuAction::NewTemplate(p) => self.create_new_item(false, Some(&p), screen),
                MenuAction::Section(s) => {
                    self.menu_section = s;
                    self.context_menu = Some((pos, target_after.clone()));
                }
                MenuAction::AddApp(slug) => {
                    self.add_item(slug, screen);
                }
                MenuAction::AddPath(raw_path) => {
                    let expanded = if raw_path.starts_with("~/") {
                        format!("{}/{}", system::home_dir(), &raw_path[2..])
                    } else {
                        raw_path
                    };
                    if std::path::Path::new(&expanded).exists() {
                        self.add_item(expanded, screen);
                    } else {
                        self.show_toast("Path does not exist");
                    }
                }
                MenuAction::Wallpaper => {
                    let _ = launch_settings_page("--personalization");
                }
                MenuAction::Display => {
                    let _ = launch_settings_page("--display");
                }
                MenuAction::Screenshot => {
                    let _ = launch_external(AppId::Screenshot);
                }
                MenuAction::ThisPc => {
                    let _ = launch_external(AppId::ThisPc);
                }
                MenuAction::Refresh => {
                    self.installed = scan_desktop_apps();
                    self.scan_desktop(screen);
                    self.show_toast("Desktop refreshed");
                }
                MenuAction::Back => {
                    self.menu_section = MenuSection::Main;
                    self.context_menu = Some((pos, target_after.clone()));
                }
            }
        }
    }
}

impl eframe::App for DesktopApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now_unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        if now_unix.saturating_sub(self.last_tick) >= 1 {
            let old_light = self.prefs.desktop_light();
            self.prefs = system::load_prefs();
            if self.prefs.desktop_light() != old_light {
                theme::apply_mode(ctx, self.prefs.desktop_light());
            }
            self.last_tick = now_unix;
            self.scan_desktop(ctx.screen_rect());
        }

        let scale = (self.prefs.ui_scale as f32 / 100.0).clamp(0.75, 2.0);
        if (scale - self.applied_scale).abs() > 0.001 {
            ctx.set_zoom_factor(scale);
            self.applied_scale = scale;
        }

        if let Some((_, ref time)) = self.toast {
            if time.elapsed() > Duration::from_secs(4) {
                self.toast = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            }
        }

        match &self.live {
            Some(l) if !l.paused && !l.dead => ctx.request_repaint_after(
                Duration::from_millis((1000 / self.prefs.wallpaper_live_fps.max(1)) as u64),
            ),
            _ => ctx.request_repaint_after(Duration::from_secs(1)),
        }

        let screen = ctx.screen_rect();

        if self.context_menu.is_none() && self.selected.is_some() && ctx.input(|i| i.key_pressed(egui::Key::Delete)) {
            if let Some(k) = self.selected.take() {
                self.remove_item(&k);
                self.show_toast("Item removed");
            }
        }

        egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| {
            let painter = ui.painter();
            self.paint_wallpaper(ctx, painter, screen);

            let bg_resp = ui.interact(screen, egui::Id::new("desktop-bg"), egui::Sense::click());
            if bg_resp.clicked() {
                self.context_menu = None;
                self.selected = None;
                self.selected_file = None;
            }
            if bg_resp.secondary_clicked() {
                let pos = bg_resp.interact_pointer_pos().unwrap_or_else(|| screen.center());
                self.installed = scan_desktop_apps();
                self.context_menu = Some((pos, None));
                self.menu_section = MenuSection::Main;
                self.selected = None;
            }

            self.draw_desktop_icons(ui, ctx, screen);
        });

        self.draw_context_menu(ctx, screen);

        if let Some((ref msg, _)) = self.toast {
            let pal = theme::palette(self.prefs.menus_light());
            egui::Area::new(egui::Id::new("desktop_toast_area"))
                .fixed_pos(Pos2::new(screen.right() - 330.0, screen.bottom() - TASKBAR_H - 74.0))
                .order(egui::Order::Tooltip)
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(pal.acrylic)
                        .stroke(Stroke::new(1.0, pal.border_strong))
                        .rounding(Rounding::same(10.0))
                        .inner_margin(egui::Margin::symmetric(14.0, 8.0))
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new(msg).color(pal.text).size(13.0));
                        });
                });
        }
    }
}

fn scan_desktop_files_in(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if !name.starts_with('.') {
                    files.push(path);
                }
            }
        }
    }
    files.sort_by(|a, b| {
        let a_dir = a.is_dir();
        let b_dir = b.is_dir();
        if a_dir != b_dir {
            b_dir.cmp(&a_dir)
        } else {
            let a_name = a.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            let b_name = b.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            a_name.cmp(&b_name)
        }
    });
    if files.len() > 60 {
        files.truncate(60);
    }
    files
}

fn scan_desktop_files() -> Vec<std::path::PathBuf> {
    let desktop = std::path::PathBuf::from(format!("{}/Desktop", system::home_dir()));
    scan_desktop_files_in(&desktop)
}

fn scan_templates_in(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut tpls = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() {
                if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                    if !name.starts_with('.') {
                        tpls.push(path);
                    }
                }
            }
        }
    }
    tpls.sort_by(|a, b| {
        let a_name = a.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let b_name = b.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        a_name.cmp(&b_name)
    });
    if tpls.len() > 8 {
        tpls.truncate(8);
    }
    tpls
}

fn scan_templates() -> Vec<std::path::PathBuf> {
    let templates_dir = std::path::PathBuf::from(format!("{}/Templates", system::home_dir()));
    scan_templates_in(&templates_dir)
}

fn split_stem_ext(filename: &str) -> (String, String) {
    if let Some(idx) = filename.rfind('.') {
        if idx > 0 {
            return (filename[..idx].to_string(), filename[idx..].to_string());
        }
    }
    (filename.to_string(), "".to_string())
}

fn candidate_name(dir: &str, stem: &str, ext: &str, index: usize) -> String {
    if index == 1 {
        format!("{dir}/{stem}{ext}")
    } else {
        format!("{dir}/{stem} {index}{ext}")
    }
}


fn main() -> eframe::Result<()> {
    // Make sure every shell spawned in a terminal tab sees a color-capable TERM.
    if std::env::var("TERM").map(|t| t.is_empty() || t == "dumb").unwrap_or(true) {
        std::env::set_var("TERM", "xterm-256color");
    }
    if std::env::var("SHELL").map(|s| s.is_empty()).unwrap_or(true) {
        std::env::set_var("SHELL", "/bin/bash");
    }
    // Borderless background window sized to the full output by labwc's
    // `infinity-desktop` window rule (MoveTo/ResizeTo), which also puts it
    // in the always-on-bottom layer so every app window (and the taskbar)
    // is always above it. Wallpaper runs behind the floating taskbar pill
    // so its transparent margins show wallpaper, never black edges. It is
    // not a fullscreen-state window; the bottom strip is reserved for the
    // taskbar via the labwc `<margin>` setting, and icon/menu layout here
    // stays TASKBAR_H-aware so nothing hides under the pill.
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Infinity Linux Desktop")
            .with_app_id("infinity-desktop")
            .with_decorations(false)
            .with_inner_size([1366.0, 768.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Infinity Linux Desktop",
        options,
        Box::new(|cc| {
            log("native desktop ready");
            Ok(Box::new(DesktopApp::new(cc)))
        }),
    )
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_escape_unescape_key() {
        let original = "key_with\\backslash_and\nnewline";
        let escaped = escape_key(original);
        let unescaped = unescape_key(&escaped);
        assert_eq!(original, unescaped);
    }

    #[test]
    fn test_format_and_parse_items() {
        let items = vec![
            DeskItem { key: "a".to_string(), x: 10.0f32, y: 20.0f32, size: 48.0f32 },
            DeskItem { key: "b".to_string(), x: 30.0f32, y: 40.0f32, size: 64.0f32 },
        ];
        let formatted = format_items(&items);
        let parsed = parse_items(&formatted);
        assert_eq!(items.len(), parsed.len());
        assert_eq!(items[0].key, parsed[0].key);
        assert_eq!(items[0].x, parsed[0].x);
        assert_eq!(items[0].y, parsed[0].y);
        assert_eq!(items[0].size, parsed[0].size);
    }

    #[test]
    fn test_clamp_icon_size() {
        assert_eq!(clamp_icon_size(20.0f32), 36.0f32);
        assert_eq!(clamp_icon_size(50.0f32), 50.0f32);
        assert_eq!(clamp_icon_size(150.0f32), 110.0f32);
    }

    #[test]
    fn test_free_slot_and_item_rect() {
        let items = vec![
            DeskItem { key: "a".to_string(), x: 0.0f32, y: 0.0f32, size: 40.0f32 }
        ];
        let bound = Rect { min: Pos2 { x: 0.0f32, y: 0.0f32 }, max: Pos2 { x: 200.0f32, y: 200.0f32 } };
        let slot = free_slot(&items, bound);
        let rect = item_rect(&items[0]);
        assert!(rect.max.x > rect.min.x);
        assert!(slot.x >= bound.min.x);
    }
    #[test]
    fn test_candidate_naming() {
        assert_eq!(candidate_name("/home/user/Desktop", "New Folder", "", 1), "/home/user/Desktop/New Folder");
        assert_eq!(candidate_name("/home/user/Desktop", "New Folder", "", 2), "/home/user/Desktop/New Folder 2");
        assert_eq!(candidate_name("/home/user/Desktop", "Document", ".txt", 1), "/home/user/Desktop/Document.txt");
        assert_eq!(candidate_name("/home/user/Desktop", "Document", ".txt", 3), "/home/user/Desktop/Document 3.txt");
    }

    #[test]
    fn test_desktop_scan_filtering() {
        let tmp = std::env::temp_dir().join(format!("infinity_desk_test_{}", uuid_simple()));
        let _ = fs::create_dir_all(&tmp);
        let _ = fs::write(tmp.join("visible.txt"), b"");
        let _ = fs::write(tmp.join(".hidden.txt"), b"");
        let _ = fs::create_dir_all(tmp.join("subdir"));

        let files = scan_desktop_files_in(&tmp);
        assert_eq!(files.len(), 2);
        // dirs first check
        assert!(files[0].is_dir());
        assert!(files[1].is_file());

        let _ = fs::remove_dir_all(&tmp);
    }

    fn uuid_simple() -> u64 {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos() as u64
    }
}
