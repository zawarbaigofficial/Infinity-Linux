// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Infinity OS Contributors
//! infinity-panel — always-on-top taskbar and its popup windows.
//!
//! The taskbar is its own window (`infinity-taskbar`) that labwc pins to the
//! bottom strip with `<margin>` reserving that strip for normal/maximized
//! windows. It is always on top of app windows and never covered by them.
//!
//! Popup windows run as separate short-lived processes so each one is an
//! always-on-top window that labwc can position:
//!   --start       Start menu (pinned app grid, search, power)
//!   --quick       Quick settings (Wi-Fi, battery, display, power)
//!   --network     Network & Wi-Fi panel (scan, connect, disconnect)
//!   --windowmenu  Per-window menu (switch, minimize, maximize, close)
//!   --toast       Small notification window (also fed by `infinity-notify`)
//!   --drives      "This PC": disks and partitions with mount/unmount/open
#![allow(float_literal_f32_fallback)]

use std::fs;
use std::process::Command;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui::{
    self, Align2, Color32, FontId, Margin, Pos2, Rect, RichText, Rounding, Stroke, Vec2,
};

use infinity_desktop::apps::{
    self, app_entry, draw_wifi_bars, draw_wifi_glyph, icon_px, launch_desktop_app,
    launch_external, paint_icon, paint_icon_named, AppId, DesktopApp, APPS, TASKBAR_H,
};
use infinity_desktop::icons::{IconKind, IconSet};
use infinity_desktop::network::{self, NetworkSnapshot, WifiNetwork};
use infinity_desktop::notify::{self, NotificationRecord};
use infinity_desktop::system::{self, DesktopPrefs};
use infinity_desktop::theme;
use infinity_desktop::windows::{WindowCmd, WindowList, WindowInfo};

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;

static IS_TASKBAR: AtomicBool = AtomicBool::new(false);
static LAST_PANEL_UPDATE: AtomicU64 = AtomicU64::new(0);
static HEARTBEAT_STARTED: AtomicBool = AtomicBool::new(false);

pub(crate) fn mark_taskbar() {
    IS_TASKBAR.store(true, Ordering::Relaxed);
}

/// Current taskbar/popup palette, following `theme_mode` in settings.conf.
/// Cached for one second so drawing code can call it freely.
fn pal() -> theme::Palette {
    thread_local! {
        static CACHE: std::cell::Cell<(u64, bool, bool, &'static str, bool)> = const { std::cell::Cell::new((0, false, false, "default", false)) };
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let is_tb = IS_TASKBAR.load(Ordering::Relaxed);
    CACHE.with(|c| {
        let (at, light, smooth, glass_str, tb) = c.get();
        if at != now || tb != is_tb {
            let prefs = system::load_prefs();
            let cur_smooth = prefs.smooth();
            let cur_light = if is_tb { prefs.taskbar_light() } else { prefs.menus_light() };
            let glass_string = prefs.taskbar_glass.clone();
            let glass_static: &'static str = match glass_string.as_str() {
                "transparent" => "transparent",
                "pink" => "pink",
                "blue" => "blue",
                "white" => "white",
                "dark" => "dark",
                "purple" => "purple",
                "mint" => "mint",
                _ => "default",
            };
            c.set((now, cur_light, cur_smooth, glass_static, is_tb));
            let base = if is_tb && cur_smooth {
                theme::smooth_palette(cur_light)
            } else {
                theme::palette(cur_light)
            };
            theme::glass_palette(base, glass_static)
        } else {
            let base = if tb && smooth {
                theme::smooth_palette(light)
            } else {
                theme::palette(light)
            };
            theme::glass_palette(base, glass_str)
        }
    })
}

fn init_env() {
    if std::env::var("TERM")
        .map(|t| t.is_empty() || t == "dumb")
        .unwrap_or(true)
    {
        std::env::set_var("TERM", "xterm-256color");
    }
    if std::env::var("SHELL").map(|s| s.is_empty()).unwrap_or(true) {
        std::env::set_var("SHELL", "/bin/bash");
    }
}

/// Open one eframe window. When `popup` is set, the process writes/removes the
/// popup pid file used by the taskbar (open/close/toggle).
fn run_window<A, F>(
    title: &str,
    app_id: &str,
    size: [f32; 2],
    popup: Option<&str>,
    build: F,
) -> eframe::Result<()>
where
    A: eframe::App + 'static,
    F: FnOnce(&eframe::CreationContext<'_>) -> A + 'static,
{
    if let Some(mode) = popup {
        let _ = fs::write(
            apps::popup_pid_file(mode),
            format!("{}\n", std::process::id()),
        );
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_app_id(app_id)
            .with_decorations(false)
            .with_inner_size(size)
            .with_resizable(false)
            .with_transparent(true)
            .with_window_level(egui::WindowLevel::AlwaysOnTop),
        ..Default::default()
    };
    let is_tb = app_id == "infinity-taskbar";
    let res = eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            let prefs = system::load_prefs();
            let light = if is_tb {
                prefs.taskbar_light()
            } else {
                prefs.menus_light()
            };
            let base = if is_tb && prefs.smooth() {
                theme::smooth_palette(light)
            } else {
                theme::palette(light)
            };
            let glass_str = prefs.taskbar_glass.as_str();
            let final_palette = theme::glass_palette(base, glass_str);
            theme::apply_palette(&cc.egui_ctx, &final_palette);
            egui_extras::install_image_loaders(&cc.egui_ctx);
            Ok(Box::new(build(cc)) as Box<dyn eframe::App>)
        }),
    );

    if let Some(mode) = popup {
        let _ = fs::remove_file(apps::popup_pid_file(mode));
    }
    res
}

/// Auto-close a popup window when it loses focus (or on Escape).
struct PopupClose {
    armed: bool,
    lost_at: Option<Instant>,
}

impl PopupClose {
    fn new() -> Self {
        Self {
            armed: false,
            lost_at: None,
        }
    }

    /// Returns true when the popup should close.
    fn check(&mut self, ctx: &egui::Context) -> bool {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return true;
        }
        let focused = ctx.input(|i| i.viewport().focused);
        if focused == Some(true) {
            self.armed = true;
            self.lost_at = None;
            return false;
        }
        if self.armed && focused == Some(false) {
            let at = *self.lost_at.get_or_insert_with(Instant::now);
            if at.elapsed() > Duration::from_millis(350) {
                return true;
            }
            ctx.request_repaint_after(Duration::from_millis(40));
        }
        false
    }
}

fn close_self(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
}

fn menu_popup_frame() -> egui::Frame {
    theme::menu_frame(&pal())
}

#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq)]
enum MenuIcon {
    None,
    Check,
    Power,
    Restart,
    Lock,
    Globe,
    Wifi,
    Settings,
    Pin,
    Unpin,
    Close,
    Minimize,
    Maximize,
    Restore,
    Switch,
    Search,
    Desktop,
    Sun,
    Moon,
    AlignCenter,
    AlignLeft,
    Classic,
    Smooth,
    TaskManager,
    Folder,
    Bluetooth,
    Volume,
    VolumeMuted,
}

fn draw_menu_icon(p: &egui::Painter, center: Pos2, icon: MenuIcon, color: Color32, accent: Color32) {
    match icon {
        MenuIcon::None => {}
        MenuIcon::Check => {
            theme::draw_check(p, center, color);
        }
        MenuIcon::Power => {
            theme::draw_power(p, center, color);
        }
        MenuIcon::Restart => {
            theme::draw_restart(p, center, color);
        }
        MenuIcon::Lock => {
            theme::draw_lock(p, center, color);
        }
        MenuIcon::Globe => {
            theme::draw_globe(p, center, 7.0, color);
        }
        MenuIcon::Wifi => {
            apps::draw_wifi_glyph(p, center + Vec2::new(0.0, 2.0), color);
        }
        MenuIcon::Settings => {
            p.circle_stroke(center, 5.0, Stroke::new(1.3, color));
            for i in 0..4 {
                let angle = i as f32 * std::f32::consts::FRAC_PI_2;
                let dir = Vec2::angled(angle);
                p.line_segment([center + dir * 5.0, center + dir * 7.5], Stroke::new(1.3, color));
            }
        }
        MenuIcon::Pin => {
            p.circle_filled(center + Vec2::new(0.0, -3.0), 3.5, accent);
            p.line_segment([center, center + Vec2::new(0.0, 7.0)], Stroke::new(2.0, color));
            p.line_segment([center + Vec2::new(-4.5, 0.5), center + Vec2::new(4.5, 0.5)], Stroke::new(1.8, color));
        }
        MenuIcon::Unpin => {
            p.circle_stroke(center + Vec2::new(0.0, -3.0), 3.5, Stroke::new(1.8, color));
            p.line_segment([center, center + Vec2::new(0.0, 5.0)], Stroke::new(2.0, color));
            p.line_segment([center + Vec2::new(-4.5, 0.5), center + Vec2::new(4.5, 0.5)], Stroke::new(1.8, color));
            p.line_segment([center + Vec2::new(-6.0, 6.0), center + Vec2::new(6.0, -6.0)], Stroke::new(1.8, Color32::from_rgb(0xE5, 0x48, 0x4D)));
        }
        MenuIcon::Close => {
            theme::draw_close_x(p, center, color);
        }
        MenuIcon::Minimize => {
            p.line_segment([center + Vec2::new(-5.0, 1.0), center + Vec2::new(5.0, 1.0)], Stroke::new(1.3, color));
        }
        MenuIcon::Maximize => {
            p.rect_stroke(Rect::from_center_size(center, Vec2::splat(10.0)), Rounding::same(1.5), Stroke::new(1.3, color));
        }
        MenuIcon::Restore => {
            p.rect_stroke(Rect::from_center_size(center + Vec2::new(-1.5, 1.5), Vec2::splat(8.0)), Rounding::same(1.0), Stroke::new(1.1, color));
            p.rect_stroke(Rect::from_center_size(center + Vec2::new(1.5, -1.5), Vec2::splat(8.0)), Rounding::same(1.0), Stroke::new(1.1, color));
        }
        MenuIcon::Switch => {
            p.rect_stroke(Rect::from_center_size(center + Vec2::new(-2.0, -2.0), Vec2::new(9.0, 7.0)), Rounding::same(1.0), Stroke::new(1.1, color));
            p.rect_stroke(Rect::from_center_size(center + Vec2::new(2.0, 2.0), Vec2::new(9.0, 7.0)), Rounding::same(1.0), Stroke::new(1.1, color));
        }
        MenuIcon::Search => {
            p.circle_stroke(center + Vec2::new(-1.5, -1.5), 4.5, Stroke::new(1.3, color));
            p.line_segment([center + Vec2::new(1.5, 1.5), center + Vec2::new(5.5, 5.5)], Stroke::new(1.3, color));
        }
        MenuIcon::Desktop => {
            p.rect_stroke(Rect::from_center_size(center, Vec2::new(12.0, 9.0)), Rounding::same(1.5), Stroke::new(1.3, color));
            p.line_segment([center + Vec2::new(-3.0, 5.5), center + Vec2::new(3.0, 5.5)], Stroke::new(1.3, color));
        }
        MenuIcon::Sun => {
            p.circle_filled(center, 3.5, color);
            for i in 0..4 {
                let angle = i as f32 * std::f32::consts::FRAC_PI_2;
                let dir = Vec2::angled(angle);
                p.line_segment([center + dir * 5.0, center + dir * 7.0], Stroke::new(1.2, color));
            }
        }
        MenuIcon::Moon => {
            p.circle_filled(center, 4.5, color);
            p.circle_filled(center + Vec2::new(2.0, -1.0), 3.8, pal().acrylic);
        }
        MenuIcon::AlignCenter => {
            p.line_segment([center + Vec2::new(-5.0, -4.0), center + Vec2::new(5.0, -4.0)], Stroke::new(1.3, color));
            p.line_segment([center + Vec2::new(-3.0, 0.0), center + Vec2::new(3.0, 0.0)], Stroke::new(1.3, color));
            p.line_segment([center + Vec2::new(-5.0, 4.0), center + Vec2::new(5.0, 4.0)], Stroke::new(1.3, color));
        }
        MenuIcon::AlignLeft => {
            p.line_segment([center + Vec2::new(-5.0, -4.0), center + Vec2::new(5.0, -4.0)], Stroke::new(1.3, color));
            p.line_segment([center + Vec2::new(-5.0, 0.0), center + Vec2::new(1.0, 0.0)], Stroke::new(1.3, color));
            p.line_segment([center + Vec2::new(-5.0, 4.0), center + Vec2::new(5.0, 4.0)], Stroke::new(1.3, color));
        }
        MenuIcon::Classic => {
            p.rect_filled(Rect::from_center_size(center, Vec2::new(13.0, 10.0)), Rounding::same(2.0), color);
        }
        MenuIcon::Smooth => {
            p.rect_filled(Rect::from_center_size(center, Vec2::new(13.0, 8.0)), Rounding::same(4.0), color);
        }
        MenuIcon::TaskManager => {
            p.rect_stroke(Rect::from_center_size(center, Vec2::new(12.0, 10.0)), Rounding::same(1.5), Stroke::new(1.3, color));
            p.line_segment([center + Vec2::new(-4.0, 1.0), center + Vec2::new(-1.0, -2.0)], Stroke::new(1.3, accent));
            p.line_segment([center + Vec2::new(-1.0, -2.0), center + Vec2::new(1.0, 3.0)], Stroke::new(1.3, accent));
            p.line_segment([center + Vec2::new(1.0, 3.0), center + Vec2::new(4.0, -2.0)], Stroke::new(1.3, accent));
        }
        MenuIcon::Folder => {
            p.rect_filled(Rect::from_min_max(center + Vec2::new(-6.0, -3.0), center + Vec2::new(6.0, 5.0)), Rounding::same(1.5), color);
            p.rect_filled(Rect::from_min_max(center + Vec2::new(-6.0, -6.0), center + Vec2::new(-1.0, -3.0)), Rounding::same(1.0), color);
        }
        MenuIcon::Bluetooth => {
            p.line_segment([center + Vec2::new(0.0, -7.0), center + Vec2::new(0.0, 7.0)], Stroke::new(1.8, Color32::from_rgb(0x2E, 0x7C, 0xF6)));
            p.line_segment([center + Vec2::new(0.0, -7.0), center + Vec2::new(5.0, -3.0)], Stroke::new(1.8, Color32::from_rgb(0x2E, 0x7C, 0xF6)));
            p.line_segment([center + Vec2::new(5.0, -3.0), center + Vec2::new(0.0, 1.0)], Stroke::new(1.8, Color32::from_rgb(0x2E, 0x7C, 0xF6)));
            p.line_segment([center + Vec2::new(0.0, 7.0), center + Vec2::new(5.0, 3.0)], Stroke::new(1.8, Color32::from_rgb(0x2E, 0x7C, 0xF6)));
            p.line_segment([center + Vec2::new(5.0, 3.0), center + Vec2::new(0.0, -1.0)], Stroke::new(1.8, Color32::from_rgb(0x2E, 0x7C, 0xF6)));
        }
        MenuIcon::Volume => {
            let speaker = vec![
                center + Vec2::new(-7.0, -2.5),
                center + Vec2::new(-3.5, -2.5),
                center + Vec2::new(1.0, -6.0),
                center + Vec2::new(1.0, 6.0),
                center + Vec2::new(-3.5, 2.5),
                center + Vec2::new(-7.0, 2.5),
            ];
            p.add(egui::Shape::convex_polygon(speaker, color, Stroke::NONE));
            p.line_segment([center + Vec2::new(3.5, -3.0), center + Vec2::new(5.5, 0.0)], Stroke::new(1.6, color));
            p.line_segment([center + Vec2::new(5.5, 0.0), center + Vec2::new(3.5, 3.0)], Stroke::new(1.6, color));
            p.line_segment([center + Vec2::new(6.0, -4.5), center + Vec2::new(8.0, 0.0)], Stroke::new(1.6, color));
            p.line_segment([center + Vec2::new(8.0, 0.0), center + Vec2::new(6.0, 4.5)], Stroke::new(1.6, color));
        }
        MenuIcon::VolumeMuted => {
            let speaker = vec![
                center + Vec2::new(-7.0, -2.5),
                center + Vec2::new(-3.5, -2.5),
                center + Vec2::new(1.0, -6.0),
                center + Vec2::new(1.0, 6.0),
                center + Vec2::new(-3.5, 2.5),
                center + Vec2::new(-7.0, 2.5),
            ];
            p.add(egui::Shape::convex_polygon(speaker, color, Stroke::NONE));
            p.line_segment([center + Vec2::new(3.5, -3.5), center + Vec2::new(8.0, 3.5)], Stroke::new(1.8, Color32::from_rgb(0xE5, 0x48, 0x4D)));
            p.line_segment([center + Vec2::new(8.0, -3.5), center + Vec2::new(3.5, 3.5)], Stroke::new(1.8, Color32::from_rgb(0xE5, 0x48, 0x4D)));
        }
    }
}

fn menu_row(
    ui: &mut egui::Ui,
    label: &str,
    icon: MenuIcon,
    checked: Option<bool>,
    toggle: Option<bool>,
    accent: Color32,
) -> bool {
    let pal = pal();
    let row_sz = Vec2::new(ui.available_width(), 34.0);
    let (rect, resp) = ui.allocate_exact_size(row_sz, egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, Rounding::same(7.0), pal.menu_hover);
    }
    let center_y = rect.center().y;
    if icon != MenuIcon::None {
        draw_menu_icon(p, Pos2::new(rect.left() + 20.0, center_y), icon, pal.text, accent);
    }
    p.text(
        Pos2::new(rect.left() + 42.0, center_y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.5),
        pal.text,
    );
    if let Some(on) = toggle {
        let toggle_rect = Rect::from_center_size(Pos2::new(rect.right() - 26.0, center_y), Vec2::new(36.0, 20.0));
        theme::draw_toggle(p, toggle_rect, on, accent, &pal);
    } else if let Some(true) = checked {
        theme::draw_check(p, Pos2::new(rect.right() - 24.0, center_y), accent);
    }
    resp.clicked()
}

fn icon_close_button(ui: &mut egui::Ui) -> bool {
    let pal = pal();
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), egui::Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, Rounding::same(6.0), pal.menu_hover);
    }
    theme::draw_close_x(p, rect.center(), pal.text);
    resp.clicked()
}

// ---------------------------------------------------------------------------
// Taskbar
// ---------------------------------------------------------------------------

/// One taskbar icon: a pinned app or a running app that is not pinned.
#[derive(Clone)]
struct TaskEntry {
    /// Stable key: built-in slug, `desktop:<id>` or `win:<app_id>`.
    key: String,
    /// Key for pin/unpin, empty when the app cannot be pinned.
    pin_key: String,
    name: String,
    builtin: Option<AppId>,
    desktop: Option<DesktopApp>,
    app_id: String,
    windows: Vec<WindowInfo>,
    open: bool,
}

struct TaskbarApp {
    window_list: Option<WindowList>,
    windows: Vec<WindowInfo>,
    net: NetworkSnapshot,
    net_rx: Option<Receiver<NetworkSnapshot>>,
    net_last_scan: Option<Instant>,
    clock: String,
    date: String,
    battery: Option<u32>,
    battery_status: String,
    battery_detail: String,
    prefs: DesktopPrefs,
    last_tick: u64,
    icons: IconSet,
    pinned: Vec<String>,
    desktops: Vec<DesktopApp>,
    desktop_scan: Instant,
    applied_light: bool,
    applied_smooth: bool,
    applied_glass: String,
    volume: Option<apps::VolumeState>,
    drag_key: Option<String>,
    drag_from: usize,
    drag_dx: f32,
}

impl TaskbarApp {
    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let prefs = system::load_prefs();
        let raw_style = system::setting_value("taskbar_style");
        eprintln!("infinity-panel: taskbar style={}, raw={:?}", if prefs.smooth() { "smooth" } else { "classic" }, raw_style);

        if !HEARTBEAT_STARTED.swap(true, Ordering::Relaxed) {
            thread::spawn(|| {
                loop {
                    thread::sleep(Duration::from_secs(1));
                    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                    let last = LAST_PANEL_UPDATE.load(Ordering::Relaxed);
                    if now > 0 && last > 0 && now.saturating_sub(last) <= 20 {
                        let _ = fs::write(
                            format!("{}/infinity-panel.heartbeat", apps::runtime_dir()),
                            format!("{last} {}\n", std::process::id()),
                        );
                    }
                }
            });
        }

        let applied_glass = prefs.taskbar_glass.clone();
        let applied_light = prefs.taskbar_light();
        let applied_smooth = prefs.smooth();
        let (clock, date) = system::clock_strings(&prefs);
        let battery = system::battery_info();
        Self {
            window_list: WindowList::start(),
            windows: Vec::new(),
            net: NetworkSnapshot::default(),
            net_rx: Some(network::spawn_scan(false)),
            net_last_scan: Some(Instant::now()),
            clock,
            date,
            battery: battery.as_ref().and_then(|b| b.percent),
            battery_status: battery
                .as_ref()
                .map(|b| b.status.clone())
                .unwrap_or_else(|| "AC".to_string()),
            battery_detail: battery
                .map(|b| b.detail)
                .unwrap_or_else(|| "Running on AC power".to_string()),
            prefs,
            last_tick: 0,
            icons: IconSet::new(),
            pinned: apps::load_pin_keys(),
            desktops: apps::scan_desktop_apps(),
            desktop_scan: Instant::now(),
            applied_light,
            applied_smooth,
            applied_glass,
            volume: apps::volume_state(),
            drag_key: None,
            drag_from: 0,
            drag_dx: 0.0,
        }
    }

    /// Refresh the pinned keys and the installed-app list (new APT/Flatpak
    /// installs appear within a few seconds).
    fn refresh_apps(&mut self) {
        self.pinned = apps::load_pin_keys();
        if self.desktop_scan.elapsed() > Duration::from_secs(5) {
            self.desktop_scan = Instant::now();
            let new = apps::scan_desktop_apps();
            let sig = |v: &Vec<DesktopApp>| {
                v.iter()
                    .map(|a| format!("{}|{}|{}", a.id, a.icon, a.exec.join(" ")))
                    .collect::<Vec<_>>()
            };
            if sig(&new) != sig(&self.desktops) {
                self.desktops = new;
                self.icons.invalidate();
                // gio/xdg-open/GTK read caches, Start reads files directly:
                // refresh user-writable caches so new apps/mime types work
                // everywhere. System dirs are dpkg-trigger territory.
                std::thread::spawn(|| {
                    let home = system::home_dir();
                    for dir in [
                        format!("{home}/.local/share/applications"),
                        format!(
                            "{home}/.local/share/flatpak/exports/share/applications"
                        ),
                    ] {
                        let _ = std::process::Command::new("update-desktop-database")
                            .arg(&dir)
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .status();
                    }
                    for (cmd, args) in [
                        (
                            "gtk-update-icon-cache",
                            vec![
                                "-f".to_string(),
                                "-t".to_string(),
                                format!("{home}/.local/share/icons/hicolor"),
                            ],
                        ),
                        (
                            "update-mime-database",
                            vec![format!("{home}/.local/share/mime")],
                        ),
                    ] {
                        let _ = std::process::Command::new(cmd)
                            .args(&args)
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .status();
                    }
                });
            }
        }
    }

    /// Build the taskbar icons: pinned apps first, then running windows that
    /// are grouped by application under their own icon.
    fn task_entries(&self) -> Vec<TaskEntry> {
        let mut out: Vec<TaskEntry> = Vec::new();
        for key in &self.pinned {
            if let Some(id) = apps::app_from_slug_any(key) {
                let app = app_entry(id);
                let wins: Vec<WindowInfo> = self
                    .windows
                    .iter()
                    .filter(|w| apps::app_window_matches(id, w))
                    .cloned()
                    .collect();
                out.push(TaskEntry {
                    key: key.clone(),
                    pin_key: key.clone(),
                    name: app.name.to_string(),
                    builtin: Some(id),
                    desktop: None,
                    app_id: String::new(),
                    windows: wins,
                    open: id == AppId::Network && apps::popup_pid("network").is_some(),
                });
            } else if let Some(id) = key.strip_prefix("desktop:") {
                if let Some(d) = self.desktops.iter().find(|d| d.id == id) {
                    let wins: Vec<WindowInfo> = self
                        .windows
                        .iter()
                        .filter(|w| apps::desktop_app_matches(d, w))
                        .cloned()
                        .collect();
                    out.push(TaskEntry {
                        key: key.clone(),
                        pin_key: key.clone(),
                        name: d.name.clone(),
                        builtin: None,
                        desktop: Some(d.clone()),
                        app_id: d.id.clone(),
                        windows: wins,
                        open: false,
                    });
                }
            }
        }
        for w in &self.windows {
            if out.iter().any(|e| e.windows.iter().any(|ew| ew.id == w.id)) {
                continue;
            }
            let key = apps::window_pin_key(w, &self.desktops);
            if let Some(entry) = out.iter_mut().find(|e| e.key == key) {
                entry.windows.push(w.clone());
                continue;
            }
            let (pin_key, name, builtin, desktop) = if let Some(id) = apps::app_from_slug_any(&key) {
                (key.clone(), app_entry(id).name.to_string(), Some(id), None)
            } else if let Some(d) = self
                .desktops
                .iter()
                .find(|d| apps::desktop_app_matches(d, w))
            {
                (key.clone(), d.name.clone(), None, Some(d.clone()))
            } else {
                let name = if !w.app_id.is_empty() {
                    w.app_id.clone()
                } else {
                    w.title.clone()
                };
                (String::new(), name, None, None)
            };
            out.push(TaskEntry {
                key,
                pin_key,
                name,
                builtin,
                desktop,
                app_id: w.app_id.clone(),
                windows: vec![w.clone()],
                open: false,
            });
        }
        // Tray-hidden running apps live only in the ^ overflow popup
        // (pinned apps always stay on the taskbar).
        out.retain(|e| e.pin_key.is_empty() == false && self.pinned.contains(&e.pin_key)
            || !self.prefs.tray_is_hidden(&e.app_id));
        out
    }

    fn tick(&mut self) {
        if let Some(rx) = &self.net_rx {
            if let Ok(snapshot) = rx.try_recv() {
                self.net = snapshot;
                self.net_rx = None;
            }
        }
        // 8s (was 20s) so the tray globe/Wi-Fi glyph and SSID label follow
        // a connect/disconnect in the network panel promptly.
        if self.net_rx.is_none()
            && self
                .net_last_scan
                .map(|t| t.elapsed() > Duration::from_secs(8))
                .unwrap_or(true)
        {
            self.net_last_scan = Some(Instant::now());
            self.net_rx = Some(network::spawn_scan(false));
        }
    }

    fn draw(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let bar = ui.max_rect();
        let p = ui.painter().clone();
        let palette = pal();
        let center_y = bar.center().y;

        let bar_rect = if self.prefs.smooth() {
            let pill = Rect::from_min_max(
                Pos2::new(bar.left() + 16.0, bar.top() + 6.0),
                Pos2::new(bar.right() - 16.0, bar.bottom() - 6.0),
            );
            let radius = pill.height() * 0.5;

            // Soft shadow beneath the pill, clipped within bar bounds
            let shadow_rect1 = Rect::from_min_max(Pos2::new(pill.left() + 2.0, pill.top() + 4.0), Pos2::new(pill.right() - 2.0, pill.bottom() + 4.0)).intersect(bar);
            let shadow_rect2 = Rect::from_min_max(Pos2::new(pill.left() + 2.0, pill.top() + 3.0), Pos2::new(pill.right() - 2.0, pill.bottom() + 3.0)).intersect(bar);
            let shadow_rect3 = Rect::from_min_max(Pos2::new(pill.left() + 2.0, pill.top() + 2.0), Pos2::new(pill.right() - 2.0, pill.bottom() + 2.0)).intersect(bar);
            p.rect_filled(shadow_rect1, Rounding::same(radius), Color32::from_black_alpha(14));
            p.rect_filled(shadow_rect2, Rounding::same(radius), Color32::from_black_alpha(22));
            p.rect_filled(shadow_rect3, Rounding::same(radius), Color32::from_black_alpha(32));

            // Main fill
            p.rect_filled(pill, Rounding::same(radius), palette.panel_acrylic);

            // Gloss overlay on top portion
            let gloss_height = pill.height() * 0.46;
            let gloss_rect = Rect::from_min_max(
                Pos2::new(pill.left() + 1.5, pill.top() + 1.5),
                Pos2::new(pill.right() - 1.5, pill.top() + 1.5 + gloss_height),
            );
            let gloss_color = if palette.light { Color32::from_white_alpha(46) } else { Color32::from_white_alpha(30) };
            p.rect_filled(
                gloss_rect,
                Rounding {
                    nw: radius - 1.0,
                    ne: radius - 1.0,
                    sw: 2.0,
                    se: 2.0,
                },
                gloss_color,
            );

            // Bright top edge line
            let hi_color = Color32::from_white_alpha(90);
            p.line_segment(
                [Pos2::new(pill.left() + radius, pill.top() + 1.0), Pos2::new(pill.right() - radius, pill.top() + 1.0)],
                Stroke::new(1.0, hi_color),
            );

            // Inner stroke border
            p.rect_stroke(pill, Rounding::same(radius), Stroke::new(1.5, palette.border_strong));

            // Faint bottom edge line
            let lo_color = Color32::from_black_alpha(40);
            p.line_segment(
                [Pos2::new(pill.left() + radius, pill.bottom() - 1.0), Pos2::new(pill.right() - radius, pill.bottom() - 1.0)],
                Stroke::new(1.0, lo_color),
            );

            pill
        } else {
            p.rect_filled(bar, Rounding::ZERO, palette.panel_acrylic);
            let gloss_rect = Rect::from_min_max(bar.left_top(), Pos2::new(bar.right(), bar.top() + bar.height() * 0.5));
            p.rect_filled(gloss_rect, Rounding::ZERO, Color32::from_white_alpha(22));
            p.hline(bar.x_range(), bar.top(), Stroke::new(1.0, Color32::from_white_alpha(90)));
            p.hline(bar.x_range(), bar.bottom(), Stroke::new(1.0, palette.border));
            bar
        };

        // Group layout: [Start] [Search] [pinned apps].
        let search_w = if !self.prefs.search_visible {
            0.0
        } else if bar.width() < 1100.0 {
            0.0
        } else if bar.width() < 1300.0 {
            140.0
        } else {
            214.0
        };
        let entries = self.task_entries();
        // Shrink icon slots when many apps are pinned/running so the group
        // never grows into the tray on the right.
        let fixed_w = 40.0 + if search_w > 0.0 { 6.0 + search_w + 12.0 } else { 10.0 };
        let tray_reserve = if self.prefs.tray_overflow { 396.0 } else { 360.0 };
        let avail_w = (bar_rect.width() - tray_reserve - fixed_w).max(120.0);
        let app_slot = if entries.is_empty() {
            42.0
        } else {
            (avail_w / entries.len() as f32).clamp(30.0, 42.0)
        };
        let group_w = 40.0
            + if search_w > 0.0 { 6.0 + search_w + 12.0 } else { 10.0 }
            + entries.len() as f32 * app_slot;
        let left_mode = self.prefs.taskbar_align == "left";
        let group_x = if left_mode {
            bar_rect.left() + 10.0
        } else {
            (bar_rect.center().x - group_w / 2.0).max(bar_rect.left() + 24.0)
        };

        // Start button: dynamic icon rendering based on self.prefs.start_icon
        let start_rect = Rect::from_center_size(Pos2::new(group_x + 20.0, center_y), Vec2::splat(40.0));
        let start_resp = ui.interact(start_rect, egui::Id::new("tb-start"), egui::Sense::click());
        if start_resp.hovered() || apps::popup_pid("start").is_some() {
            p.rect_filled(start_rect, Rounding::same(8.0), pal().elevated);
        }
        let s = start_rect.center();

        match self.prefs.start_icon.as_str() {
            "mac" => {
                let col = pal().text;
                let bg_col = pal().panel_acrylic;
                let mac_center = s + Vec2::new(0.0, 1.0);
                // Apple silhouette: main body circle + bite + leaf
                p.circle_filled(mac_center + Vec2::new(0.0, 2.0), 6.5, col);
                p.circle_filled(mac_center + Vec2::new(0.0, -1.0), 5.5, col);
                // Leaf
                p.circle_filled(mac_center + Vec2::new(2.5, -6.5), 2.0, col);
                // Bite
                p.circle_filled(mac_center + Vec2::new(5.0, 0.0), 3.5, bg_col);
            }
            "custom" if !self.prefs.start_icon_custom.is_empty() => {
                let px = icon_px(ui.ctx(), start_rect);
                if let Some(tex) = self.icons.texture_for_name(ui.ctx(), &self.prefs.start_icon_custom, px) {
                    let img_rect = Rect::from_center_size(s, Vec2::splat(28.0));
                    p.image(tex.id(), img_rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                } else {
                    // fallback to infinity if custom texture fails
                    let inf_col = Color32::from_rgb(0x63, 0xE2, 0xFF);
                    let glow_col = Color32::from_white_alpha(60);
                    for off in [Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, -1.0), Vec2::new(0.0, 1.0)] {
                        p.text(s + off, Align2::CENTER_CENTER, "∞", FontId::proportional(30.0), glow_col);
                    }
                    p.text(s, Align2::CENTER_CENTER, "∞", FontId::proportional(30.0), inf_col);
                }
            }
            "windows11" => {
                let sq = 6.0;
                let gap = 2.0;
                let panes = [
                    (Vec2::new(-(sq + gap), -(sq + gap)), Color32::from_rgb(0x63, 0xE2, 0xFF)),
                    (Vec2::new(gap, -(sq + gap)), Color32::from_rgb(0x7D, 0xC8, 0xFF)),
                    (Vec2::new(-(sq + gap), gap), Color32::from_rgb(0x7A, 0x9C, 0xFF)),
                    (Vec2::new(gap, gap), Color32::from_rgb(0xB4, 0x7E, 0xFF)),
                ];
                for (off, color) in panes {
                    let r = Rect::from_min_size(s + off, Vec2::splat(sq));
                    p.rect_filled(r, Rounding::same(1.5), color);
                }
            }
            _ => {
                // Default / infinity
                let inf_col = Color32::from_rgb(0x63, 0xE2, 0xFF);
                let glow_col = Color32::from_white_alpha(60);
                for off in [Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0), Vec2::new(0.0, -1.0), Vec2::new(0.0, 1.0)] {
                    p.text(s + off, Align2::CENTER_CENTER, "∞", FontId::proportional(30.0), glow_col);
                }
                p.text(s, Align2::CENTER_CENTER, "∞", FontId::proportional(30.0), inf_col);
            }
        }

        if start_resp.clicked() {
            apps::toggle_popup("start", &["--start"]);
        }
        if start_resp.hovered() {
            start_resp.on_hover_text("Start");
        }

        let mut x = start_rect.right() + 6.0;

        // Search pill.
        if search_w > 0.0 {
            let search_rect = Rect::from_min_size(
                Pos2::new(x, center_y - 17.0),
                Vec2::new(search_w, 34.0),
            );
            let search_resp =
                ui.interact(search_rect, egui::Id::new("tb-search"), egui::Sense::click());
            let search_fill = if search_resp.hovered() {
                pal().hover
            } else {
                pal().surface
            };
            p.rect_filled(search_rect, Rounding::same(17.0), search_fill);
            p.rect_stroke(search_rect, Rounding::same(17.0), Stroke::new(1.0, pal().border));
            let mag = Pos2::new(search_rect.left() + 16.0, search_rect.center().y);
            p.circle_stroke(mag, 4.5, Stroke::new(1.4, pal().text_dim));
            p.line_segment(
                [mag + Vec2::new(3.4, 3.4), mag + Vec2::new(7.0, 7.0)],
                Stroke::new(1.4, pal().text_dim),
            );
            p.text(
                Pos2::new(search_rect.left() + 32.0, search_rect.center().y),
                Align2::LEFT_CENTER,
                "Search",
                FontId::proportional(12.5),
                pal().text_dim,
            );
            if search_resp.clicked() {
                apps::toggle_popup("start", &["--start"]);
            }
            x += search_w + 12.0;
        } else {
            x += 4.0;
        }

        // Pinned and running apps, grouped under one icon per application.
        // Click: launch, focus/minimize, or open the window picker for a
        // group. Middle-click: close. Right-click: app menu (pin/unpin,
        // switch, minimize, maximize, close).
        let start_x = group_x + 40.0 + if search_w > 0.0 { 6.0 + search_w + 12.0 } else { 10.0 };
        for (i, entry) in entries.iter().enumerate() {
            let r = Rect::from_center_size(Pos2::new(x + app_slot / 2.0, center_y), Vec2::splat(40.0));
            x += app_slot;
            
            let is_pinned = i < self.pinned.len() && !entry.pin_key.is_empty();
            let is_dragging = self.drag_key.as_ref() == Some(&entry.pin_key);
            let resp = ui.interact(r, egui::Id::new(("tb-app", &entry.key)), if is_pinned { egui::Sense::click_and_drag() } else { egui::Sense::click() });
            
            if resp.drag_started() {
                self.drag_key = Some(entry.pin_key.clone());
                self.drag_from = i;
                self.drag_dx = 0.0;
            }
            if is_dragging {
                self.drag_dx += resp.drag_delta().x;
            }

            let paint_r = if is_dragging { r.translate(Vec2::new(self.drag_dx, 0.0)) } else { r };
            let running = !entry.windows.is_empty();
            let active = entry.windows.iter().any(|w| w.activated && !w.minimized);
            let open = entry.open;
            if resp.hovered() || resp.is_pointer_button_down_on() || open || active || is_dragging {
                p.rect_filled(paint_r, Rounding::same(8.0), pal().elevated);
            }
            if active && !is_dragging {
                p.rect_stroke(paint_r, Rounding::same(8.0), Stroke::new(1.0, pal().border_strong));
            }
            let tile = Rect::from_center_size(paint_r.center(), Vec2::splat(30.0));
            let px = icon_px(ui.ctx(), tile);
            let tex = if let Some(id) = entry.builtin {
                self.icons.texture(ui.ctx(), app_entry(id).icon, px)
            } else if let Some(d) = &entry.desktop {
                self.icons
                    .texture_for_name(ui.ctx(), &d.icon, px)
                    .or_else(|| self.icons.texture_for_window(ui.ctx(), &d.id, &d.name, px))
            } else {
                self.icons
                    .texture_for_window(ui.ctx(), &entry.app_id, &entry.name, px)
            };
            let kind = entry
                .builtin
                .map(|id| app_entry(id).icon)
                .unwrap_or_else(|| match entry.desktop.as_ref().map(|d| d.icon.as_str()) {
                    Some("infinity-clipboard") => IconKind::Clipboard,
                    Some("infinity-terminal") | Some("utilities-terminal") => IconKind::Terminal,
                    Some("infinity-passwords") => IconKind::Passwords,
                    Some("infinity-installer") => IconKind::Installer,
                    Some("infinity-screenshot") => IconKind::Screenshot,
                    _ => IconKind::Generic,
                });
            paint_icon_named(ui, tile, tex.as_ref(), kind, &entry.name);
            // Active window: wide accent pill. Running only: short accent pill.
            if active {
                p.rect_filled(
                    Rect::from_center_size(
                        Pos2::new(paint_r.center().x, paint_r.bottom() - 1.0),
                        Vec2::new(18.0, 3.0),
                    ),
                    Rounding::same(1.5),
                    self.prefs.accent,
                );
            } else if running || open {
                p.rect_filled(
                    Rect::from_center_size(
                        Pos2::new(paint_r.center().x, paint_r.bottom() - 1.0),
                        Vec2::new(8.0, 3.0),
                    ),
                    Rounding::same(1.5),
                    self.prefs.accent.gamma_multiply(0.6),
                );
            }

            let mut drag_finished = false;
            if resp.drag_stopped() && is_dragging {
                let target = (self.drag_from as f32 + self.drag_dx / app_slot).round() as i32;
                let target = target.clamp(0, (self.pinned.len() - 1) as i32) as usize;
                if target != self.drag_from {
                    let key = self.pinned.remove(self.drag_from);
                    self.pinned.insert(target, key);
                    apps::save_pin_keys(&self.pinned);
                }
                drag_finished = true;
            }

            let was_dragging = is_dragging && self.drag_dx.abs() > 6.0;
            if resp.clicked() && !was_dragging {
                // Shift+click opens a new window of the app (Windows 11
                // behaviour) instead of switching to the existing one.
                let shift = ctx.input(|i| i.modifiers.shift);
                if shift && entry.builtin != Some(AppId::Network) {
                    if let Some(id) = entry.builtin {
                        launch_external(id);
                    } else if let Some(d) = &entry.desktop {
                        launch_desktop_app(d);
                    }
                } else if entry.builtin == Some(AppId::Network) {
                    apps::toggle_popup("network", &["--network"]);
                } else if entry.windows.is_empty() {
                    let ok = if let Some(id) = entry.builtin {
                        launch_external(id)
                    } else if let Some(d) = &entry.desktop {
                        launch_desktop_app(d)
                    } else {
                        false
                    };
                    if !ok {
                        apps::open_popup(
                            "toast",
                            &["--toast", &format!("Could not open {}", entry.name)],
                        );
                    }
                } else if entry.windows.len() == 1 {
                    if let Some(list) = &self.window_list {
                        let w = &entry.windows[0];
                        if w.activated && !w.minimized {
                            list.send(w.id, WindowCmd::Minimize);
                        } else {
                            if w.minimized {
                                list.send(w.id, WindowCmd::Unminimize);
                            }
                            list.send(w.id, WindowCmd::Activate);
                        }
                    }
                } else {
                    apps::open_popup("windowpick", &["--windowpick", &entry.key]);
                }
            }
            if resp.middle_clicked() {
                if let Some(list) = &self.window_list {
                    for w in &entry.windows {
                        list.send(w.id, WindowCmd::Close);
                    }
                }
            }
            if resp.secondary_clicked() {
                apps::open_popup(
                    "windowmenu",
                    &[
                        "--windowmenu",
                        &entry.app_id,
                        "",
                        &entry.pin_key,
                        &entry.name,
                    ],
                );
            }
            if drag_finished { self.drag_key = None; }
            if resp.hovered() {
                let mut tip = if entry.windows.len() > 1 {
                    format!("{} — {} windows", entry.name, entry.windows.len())
                } else {
                    entry.name.clone()
                };
                if is_pinned { tip = format!("{} — Drag to reorder", tip); }
                resp.on_hover_text(tip);
            }
        }

        if let Some(_) = &self.drag_key {
            let target = (self.drag_from as f32 + self.drag_dx / app_slot).round() as i32;
            let target = target.clamp(0, (self.pinned.len() - 1) as i32) as usize;
            let line_x = start_x + (target as f32 * app_slot) + (if target > self.drag_from { app_slot } else { 0.0 });
            p.vline(line_x, bar_rect.y_range(), Stroke::new(2.0, self.prefs.accent));
        }

        // System tray on the right.
        let mut right = bar_rect.right() - (if self.prefs.smooth() { 12.0 } else { 14.0 });
        let clock_rect = Rect::from_min_size(
            Pos2::new(right - 92.0, if self.prefs.smooth() { bar_rect.top() + (bar_rect.height() - 40.0) * 0.5 } else { bar.top() + 8.0 }),
            Vec2::new(92.0, 40.0),
        );
        let clock_resp = ui.interact(clock_rect, egui::Id::new("tb-clock"), egui::Sense::click());
        if clock_resp.hovered() || apps::popup_pid("quick").is_some() {
            p.rect_filled(clock_rect, Rounding::same(6.0), pal().elevated);
        }
        p.text(
            Pos2::new(clock_rect.right(), clock_rect.top() + 10.0),
            Align2::RIGHT_CENTER,
            &self.clock,
            FontId::proportional(13.0),
            pal().text,
        );
        p.text(
            Pos2::new(clock_rect.right(), clock_rect.top() + 27.0),
            Align2::RIGHT_CENTER,
            &self.date,
            FontId::proportional(11.0),
            pal().text_dim,
        );
        if clock_resp.clicked() {
            apps::toggle_popup("quick", &["--quick"]);
        }
        // Show-desktop strip at the far right edge (Windows 11): click to
        // minimize every app window, click again to restore them.
        let desk_rect = Rect::from_min_size(
            Pos2::new(bar_rect.right() - 6.0, bar_rect.top()),
            Vec2::new(6.0, bar_rect.height()),
        );
        let desk_resp = ui.interact(desk_rect, egui::Id::new("tb-show-desktop"), egui::Sense::click());
        if desk_resp.hovered() {
            p.rect_filled(desk_rect, Rounding::same(2.0), pal().elevated);
            desk_resp.clone().on_hover_text("Show desktop (Win+D)");
        }
        if desk_resp.clicked() {
            let _ = Command::new("infinity-panel").arg("--show-desktop").spawn();
        }
        right = clock_rect.left() - 8.0;

        // Battery / AC.
        let battery_text = match self.battery {
            Some(pct) => format!("{pct}%"),
            None => "AC".to_string(),
        };
        let battery_rect =
            Rect::from_min_size(Pos2::new(right - 64.0, center_y - 16.0), Vec2::new(64.0, 32.0));
        let battery_resp =
            ui.interact(battery_rect, egui::Id::new("tb-battery"), egui::Sense::click());
        let bx = battery_rect.left() + 15.0;
        p.rect_stroke(
            Rect::from_center_size(Pos2::new(bx, center_y), Vec2::new(20.0, 11.0)),
            Rounding::same(2.5),
            Stroke::new(1.2, pal().text_dim),
        );
        p.rect_filled(
            Rect::from_center_size(Pos2::new(bx + 12.0, center_y), Vec2::new(2.0, 5.0)),
            Rounding::same(1.0),
            pal().text_dim,
        );
        let fill_w = 12.0 * (self.battery.unwrap_or(100).min(100) as f32 / 100.0).max(0.15);
        let battery_color = if self.battery.map(|p| p <= 20).unwrap_or(false) {
            Color32::from_rgb(0xF8, 0x71, 0x71)
        } else if self.battery_status.eq_ignore_ascii_case("Charging") {
            self.prefs.accent
        } else {
            Color32::from_rgb(0x86, 0xEF, 0xAC)
        };
        p.rect_filled(
            Rect::from_min_size(Pos2::new(bx - 8.0, center_y - 3.5), Vec2::new(fill_w, 7.0)),
            Rounding::same(1.5),
            battery_color,
        );
        p.text(
            Pos2::new(battery_rect.left() + 33.0, center_y),
            Align2::LEFT_CENTER,
            battery_text,
            FontId::proportional(11.5),
            pal().text,
        );
        if battery_resp.clicked() {
            apps::toggle_popup("quick", &["--quick"]);
        }
        if battery_resp.hovered() {
            battery_resp.on_hover_text(&self.battery_detail);
        }
        right = battery_rect.left() - 4.0;

        // Volume glyph.
        let vol_rect = Rect::from_center_size(Pos2::new(right - 16.0, center_y), Vec2::splat(32.0));
        let vol_resp = ui.interact(vol_rect, egui::Id::new("tb-volume"), egui::Sense::click());
        let vol_hovered = vol_resp.hovered();
        let vol_popup_open = apps::popup_pid("quick").is_some();
        if vol_hovered || vol_popup_open {
            p.rect_filled(vol_rect, Rounding::same(6.0), pal().elevated);
        }
        let vc = vol_rect.center();
        let (vol_muted, vol_percent) = match self.volume {
            Some(v) => (v.muted, v.percent),
            None => (false, 0),
        };
        let speaker_color = if vol_muted { pal().text_dim.linear_multiply(0.5) } else { pal().text_dim };
        for seg in [
            (Vec2::new(-9.0, -2.0), Vec2::new(-5.0, -2.0)),
            (Vec2::new(-5.0, -2.0), Vec2::new(-1.0, -6.0)),
            (Vec2::new(-1.0, -6.0), Vec2::new(-1.0, 6.0)),
            (Vec2::new(-1.0, 6.0), Vec2::new(-5.0, 2.0)),
            (Vec2::new(-5.0, 2.0), Vec2::new(-9.0, 2.0)),
            (Vec2::new(-9.0, 2.0), Vec2::new(-9.0, -2.0)),
        ] {
            p.line_segment([vc + seg.0, vc + seg.1], Stroke::new(1.3, speaker_color));
        }
        if !vol_muted && vol_percent > 0 {
            let arcs = if vol_percent < 50 { 1 } else { 2 };
            let arc_radii = [4.5, 7.5];
            for i in 0..arcs {
                let r = arc_radii[i];
                let mut pts = Vec::new();
                let steps = 6;
                for s in 0..=steps {
                    let angle = -std::f32::consts::FRAC_PI_4 + (s as f32 / steps as f32) * (std::f32::consts::FRAC_PI_2);
                    pts.push(vc + Vec2::new(1.0 + angle.cos() * r, angle.sin() * r));
                }
                for w in pts.windows(2) {
                    p.line_segment([w[0], w[1]], Stroke::new(1.2, pal().text_dim));
                }
            }
        }
        if vol_muted {
            p.line_segment([vc + Vec2::new(-6.0, -6.0), vc + Vec2::new(6.0, 6.0)], Stroke::new(1.3, Color32::from_rgb(220, 100, 100)));
        }
        vol_resp.clone().on_hover_ui(|ui| {
            ui.horizontal(|ui| {
                let tip = match self.volume {
                    Some(v) if v.muted => "Muted".to_string(),
                    Some(v) => format!("Volume {}%", v.percent),
                    None => "Volume".to_string(),
                };
                ui.label(tip);
            });
        });
        if vol_resp.clicked() {
            apps::toggle_popup("quick", &["--quick"]);
        }
        right = vol_rect.left() - 4.0;

        // Wi-Fi button + connected SSID / Tray Network.
        let wifi_label = if bar.width() >= 1280.0 {
            if self.net.connected_wired.is_some() && self.net.connected_ssid.is_none() {
                Some("Ethernet".to_string())
            } else {
                self.net.connected_ssid.as_deref().map(|s| s.chars().take(16).collect::<String>())
            }
        } else {
            None
        };
        let wifi_w =
            36.0 + wifi_label.as_ref().map(|s| s.chars().count() as f32 * 6.4 + 6.0).unwrap_or(0.0);
        let wifi_rect =
            Rect::from_min_size(Pos2::new(right - wifi_w, center_y - 17.0), Vec2::new(wifi_w, 34.0));
        let wifi_resp = ui.interact(wifi_rect, egui::Id::new("tb-wifi"), egui::Sense::click());
        if wifi_resp.hovered() || apps::popup_pid("network").is_some() {
            p.rect_filled(wifi_rect, Rounding::same(6.0), palette.elevated);
        }
        let has_wifi = self.net.connected_ssid.is_some();
        let has_wired = self.net.connected_wired.is_some();
        let net_color = if has_wifi || has_wired {
            self.prefs.accent
        } else {
            palette.text_dim
        };
        let wifi_center = Pos2::new(wifi_rect.left() + 18.0, wifi_rect.center().y + 2.0);
        if has_wifi {
            draw_wifi_glyph(&p, wifi_center, net_color);
        } else {
            theme::draw_globe(&p, wifi_center, 7.0, net_color);
        }
        if let Some(label) = &wifi_label {
            p.text(
                Pos2::new(wifi_rect.left() + 33.0, wifi_rect.center().y),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(11.5),
                palette.text,
            );
        }
        if wifi_resp.clicked() {
            apps::toggle_popup("network", &["--network"]);
        }
        if wifi_resp.hovered() {
            let tip = if let Some(ssid) = &self.net.connected_ssid {
                format!("Connected to {}\nNetwork & Wi-Fi", ssid)
            } else if has_wired {
                format!("Wired Ethernet Connected\nNetwork & Wi-Fi")
            } else {
                format!("Not connected — Network & Wi-Fi")
            };
            wifi_resp.on_hover_text(tip);
        }

        if self.prefs.tray_overflow {
            let chevron_rect = Rect::from_center_size(Pos2::new(wifi_rect.left() - 18.0, center_y), Vec2::new(28.0, 32.0));
            let chevron_resp = ui.interact(chevron_rect, egui::Id::new("tb-tray-overflow"), egui::Sense::click());
            let chevron_open = apps::popup_pid("tray").is_some();
            if chevron_resp.hovered() || chevron_open {
                p.rect_filled(chevron_rect, Rounding::same(6.0), pal().elevated);
            }
            let cc = chevron_rect.center();
            p.line_segment([cc + Vec2::new(-4.0, 2.0), cc + Vec2::new(0.0, -2.0)], Stroke::new(1.3, pal().text_dim));
            p.line_segment([cc + Vec2::new(0.0, -2.0), cc + Vec2::new(4.0, 2.0)], Stroke::new(1.3, pal().text_dim));
            chevron_resp.clone().on_hover_text("Show hidden icons");
            if chevron_resp.clicked() {
                apps::toggle_popup("tray", &["--tray"]);
            }
        }

        // Right-click on empty taskbar opens taskbar options menu.
        let secondary = ctx.input(|i| {
            i.pointer
                .button_pressed(egui::PointerButton::Secondary)
                .then(|| i.pointer.interact_pos())
                .flatten()
        });
        if let Some(pos) = secondary {
            let in_group = pos.x >= group_x && pos.x <= x;
            if bar_rect.contains(pos) && !in_group {
                apps::open_popup("windowmenu", &["--taskbarmenu"]);
            }
        }
        let _ = ctx;
    }
}

impl eframe::App for TaskbarApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] { [0.0, 0.0, 0.0, 0.0] }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if let Some(list) = &self.window_list {
            if let Ok(guard) = list.list.lock() {
                if *guard != self.windows {
                    self.windows = guard.clone();
                }
            }
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if now != self.last_tick {
            self.last_tick = now;
            self.prefs = system::load_prefs();
            let cur_light = self.prefs.taskbar_light();
            let cur_smooth = self.prefs.smooth();
            if cur_light != self.applied_light || cur_smooth != self.applied_smooth
                || self.prefs.taskbar_glass != self.applied_glass {
                self.applied_light = cur_light;
                self.applied_smooth = cur_smooth;
                self.applied_glass = self.prefs.taskbar_glass.clone();
                eprintln!("[InfinityTaskbar] style changed: light={} smooth={} glass={}", cur_light, cur_smooth, self.applied_glass);
                let base_pal = if cur_smooth { theme::smooth_palette(cur_light) } else { theme::palette(cur_light) };
                theme::apply_palette(ctx, &theme::glass_palette(base_pal, &self.applied_glass));
                ctx.request_repaint();
            }
            if now % 2 == 0 {
                self.volume = apps::volume_state();
            }
            let (clock, date) = system::clock_strings(&self.prefs);
            self.clock = clock;
            self.date = date;
            if let Some(info) = system::battery_info() {
                self.battery = info.percent;
                self.battery_status = info.status;
                self.battery_detail = info.detail;
            } else {
                self.battery = None;
                self.battery_status = "AC".to_string();
                self.battery_detail = "Running on AC power".to_string();
            }
        }
        LAST_PANEL_UPDATE.store(now, Ordering::Relaxed);
        self.tick();
        self.refresh_apps();
        ctx.request_repaint_after(Duration::from_secs(1));
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                self.draw(ui, ctx);
            });
    }
}

// ---------------------------------------------------------------------------
// Start menu
// ---------------------------------------------------------------------------

fn load_avatar_texture(ctx: &egui::Context, path: &std::path::Path) -> Option<egui::TextureHandle> {
    let meta = std::fs::metadata(path).ok()?;
    if !(1..=(10 * 1024 * 1024)).contains(&meta.len()) {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    if img.width() > 8192 || img.height() > 8192 {
        return None;
    }
    let side = img.width().min(img.height());
    let x = (img.width() - side) / 2;
    let y = (img.height() - side) / 2;
    let cropped = img.crop_imm(x, y, side, side);
    let resized = cropped.resize_exact(96, 96, image::imageops::FilterType::Triangle);
    let mut rgba = resized.to_rgba8();
    let radius = 48.0_f32;
    for py in 0..96_u32 {
        for px in 0..96_u32 {
            let dx = (px as f32 + 0.5) - radius;
            let dy = (py as f32 + 0.5) - radius;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist >= radius {
                rgba.get_pixel_mut(px, py).0[3] = 0;
            } else if dist > radius - 1.0 {
                let alpha_scale = (radius - dist).clamp(0.0, 1.0);
                let px_mut = rgba.get_pixel_mut(px, py);
                px_mut.0[3] = ((px_mut.0[3] as f32) * alpha_scale).round() as u8;
            }
        }
    }
    let color_img = egui::ColorImage::from_rgba_unmultiplied([96, 96], rgba.as_raw());
    Some(ctx.load_texture("start-avatar", color_img, egui::TextureOptions::LINEAR))
}

struct StartApp {
    search: String,
    focus_search: bool,
    icons: IconSet,
    close: PopupClose,
    prefs: DesktopPrefs,
    /// Installed `.desktop` apps scanned when the Start menu opens.
    desktops: Vec<DesktopApp>,
    pinned: Vec<String>,
    expanded: bool,
    identity: system::UserIdentity,
    avatar_tex: Option<egui::TextureHandle>,
}

impl StartApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let identity = system::user_identity();
        let avatar_tex = identity
            .avatar_path
            .as_deref()
            .and_then(|p| load_avatar_texture(&cc.egui_ctx, p));
        Self {
            search: String::new(),
            focus_search: true,
            icons: IconSet::new(),
            close: PopupClose::new(),
            prefs: system::load_prefs(),
            desktops: apps::scan_desktop_apps(),
            pinned: apps::load_pin_keys(),
            expanded: system::load_prefs().start_menu_expanded,
            identity,
            avatar_tex,
        }
    }
}

impl eframe::App for StartApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] { [0.0, 0.0, 0.0, 0.0] }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.close.check(ctx) {
            close_self(ctx);
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(200));
        let query = self.search.to_lowercase();
        let mut launch: Option<AppId> = None;
        let mut launch_desktop: Option<DesktopApp> = None;
        let mut pin_toggle: Option<String> = None;
        let mut do_power_off = false;
        let mut do_restart = false;
        let mut do_lock = false;
        let mut toggle_expanded = false;
        let columns = if self.expanded { 6 } else { 4 };
        let start_px = (44.0 * ctx.pixels_per_point()).round().max(16.0) as u32;
        let icons_tex: Vec<(AppId, Option<egui::TextureHandle>)> = APPS
            .iter()
            .map(|app| (app.id, self.icons.texture(ctx, app.icon, start_px)))
            .collect();
        let accent = self.prefs.accent;
        let desktops = self.desktops.clone();
        let pinned = self.pinned.clone();
        let identity_name = self.identity.display_name.clone();
        let identity_user = self.identity.username.clone();
        let avatar_tex = self.avatar_tex.clone();
        let matches = |name: &str, subtitle: &str| {
            query.is_empty()
                || name.to_lowercase().contains(&query)
                || subtitle.to_lowercase().contains(&query)
        };

        // The Start window is always the expanded size with a transparent
        // clear colour; the menu card is drawn bottom-centre inside it, so
        // Expand/Collapse works instantly without a compositor resize
        // (labwc fixedPosition rules can refuse client resize requests).
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                let card_size = if self.expanded {
                    Vec2::new(760.0, 640.0)
                } else {
                    Vec2::new(536.0, 486.0)
                }
                .min(ui.max_rect().size());
                let card = Rect::from_min_size(
                    Pos2::new(
                        ui.max_rect().center().x - card_size.x / 2.0,
                        ui.max_rect().bottom() - card_size.y,
                    ),
                    card_size,
                );
                ui.allocate_ui_at_rect(card, |ui| {
                    menu_popup_frame().show(ui, |ui| {
                let search_resp = ui.add(
                    egui::TextEdit::singleline(&mut self.search)
                        .hint_text("Search apps and files")
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(12.0, 8.0)),
                );
                if self.focus_search {
                    search_resp.request_focus();
                    self.focus_search = false;
                }
                ui.add_space(8.0);
                egui::ScrollArea::vertical()
                    .id_salt("start-scroll")
                    .max_height(if self.expanded { 424.0 } else { 290.0 })
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new("Pinned")
                                .color(pal().text_dim)
                                .size(11.0)
                                .strong(),
                        );
                        ui.add_space(2.0);
                        egui::Grid::new("start-pinned-grid")
                            .num_columns(columns)
                            .spacing([6.0, 6.0])
                            .show(ui, |ui| {
                                let mut col = 0;
                                for app in APPS {
                                    if !matches(app.name, app.subtitle) {
                                        continue;
                                    }
                                    let (tile, resp) = ui.allocate_exact_size(
                                        Vec2::new(110.0, 96.0),
                                        egui::Sense::click(),
                                    );
                                    if resp.hovered() {
                                        ui.painter().rect_filled(
                                            tile,
                                            Rounding::same(10.0),
                                            pal().menu_hover,
                                        );
                                    }
                                    let icon_rect = Rect::from_center_size(
                                        Pos2::new(tile.center().x, tile.top() + 35.0),
                                        Vec2::splat(44.0),
                                    );
                                    let tex = icons_tex
                                        .iter()
                                        .find(|(id, _)| *id == app.id)
                                        .and_then(|(_, t)| t.as_ref());
                                    paint_icon_named(ui, icon_rect, tex, app.icon, app.name);
                                    ui.painter().text(
                                        Pos2::new(tile.center().x, tile.bottom() - 15.0),
                                        Align2::CENTER_CENTER,
                                        app.name,
                                        FontId::proportional(11.5),
                                        pal().text,
                                    );
                                    if resp.clicked() {
                                        launch = Some(app.id);
                                    }
                                    let key = apps::app_slug(app.id).to_string();
                                    resp.context_menu(|ui| {
                                        let is_pinned = pinned.iter().any(|k| k == &key);
                                        let label = if is_pinned { "Unpin from taskbar" } else { "Pin to taskbar" };
                                        if menu_row(ui, label, if is_pinned { MenuIcon::Unpin } else { MenuIcon::Pin }, Some(is_pinned), None, accent) {
                                            pin_toggle = Some(key.clone());
                                            ui.close_menu();
                                        }
                                    });
                                    if resp.hovered() {
                                        resp.on_hover_text(app.subtitle);
                                    }
                                    col += 1;
                                    if col == columns {
                                        col = 0;
                                        ui.end_row();
                                    }
                                }
                                if col != 0 {
                                    ui.end_row();
                                }
                            });
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new("Installed apps")
                                .color(pal().text_dim)
                                .size(11.0)
                                .strong(),
                        );
                        ui.add_space(2.0);
                        // Applications discovered from `.desktop` files in
                        // /usr/share/applications, ~/.local/share/applications
                        // and the Flatpak export directories.
                        egui::Grid::new("start-installed-grid")
                            .num_columns(columns)
                            .spacing([6.0, 6.0])
                            .show(ui, |ui| {
                                let mut col = 0;
                                let mut any = false;
                                for app in &desktops {
                                    if !matches(&app.name, &app.comment) {
                                        continue;
                                    }
                                    any = true;
                                    let (tile, resp) = ui.allocate_exact_size(
                                        Vec2::new(110.0, 96.0),
                                        egui::Sense::click(),
                                    );
                                    if resp.hovered() {
                                        ui.painter().rect_filled(
                                            tile,
                                            Rounding::same(10.0),
                                            pal().menu_hover,
                                        );
                                    }
                                    let icon_rect = Rect::from_center_size(
                                        Pos2::new(tile.center().x, tile.top() + 35.0),
                                        Vec2::splat(44.0),
                                    );
                                    let tex = self
                                        .icons
                                        .texture_for_name(ui.ctx(), &app.icon, start_px)
                                        .or_else(|| {
                                            self.icons.texture_for_window(
                                                ui.ctx(),
                                                &app.id,
                                                &app.name,
                                                start_px,
                                            )
                                        });
                                    let kind = match app.icon.as_str() {
                                        "infinity-clipboard" => IconKind::Clipboard,
                                        "infinity-terminal" | "utilities-terminal" => IconKind::Terminal,
                                        "infinity-passwords" => IconKind::Passwords,
                                        "infinity-installer" => IconKind::Installer,
                                        "infinity-screenshot" => IconKind::Screenshot,
                                        _ => IconKind::Generic,
                                    };
                                    paint_icon_named(ui, icon_rect, tex.as_ref(), kind, &app.name);
                                    let shown: String = if app.name.chars().count() > 16 {
                                        let mut t: String =
                                            app.name.chars().take(15).collect();
                                        t.push('…');
                                        t
                                    } else {
                                        app.name.clone()
                                    };
                                    ui.painter().text(
                                        Pos2::new(tile.center().x, tile.bottom() - 15.0),
                                        Align2::CENTER_CENTER,
                                        shown,
                                        FontId::proportional(11.5),
                                        pal().text,
                                    );
                                    if resp.clicked() {
                                        launch_desktop = Some(app.clone());
                                    }
                                    let key = format!("desktop:{}", app.id);
                                    resp.context_menu(|ui| {
                                        let is_pinned = pinned.iter().any(|k| k == &key);
                                        let label = if is_pinned { "Unpin from taskbar" } else { "Pin to taskbar" };
                                        if menu_row(ui, label, if is_pinned { MenuIcon::Unpin } else { MenuIcon::Pin }, Some(is_pinned), None, accent) {
                                            pin_toggle = Some(key.clone());
                                            ui.close_menu();
                                        }
                                    });
                                    if resp.hovered() {
                                        resp.on_hover_text(if app.comment.is_empty() {
                                            app.name.clone()
                                        } else {
                                            app.comment.clone()
                                        });
                                    }
                                    col += 1;
                                    if col == columns {
                                        col = 0;
                                        ui.end_row();
                                    }
                                }
                                if !any {
                                    ui.label(
                                        RichText::new(if query.is_empty() {
                                            "No installed applications found"
                                        } else {
                                            "No matching installed apps"
                                        })
                                        .color(pal().text_dim)
                                        .size(11.5),
                                    );
                                }
                                if col != 0 {
                                    ui.end_row();
                                }
                            });
                    });
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if let Some(tex) = avatar_tex.as_ref() {
                        ui.add(egui::Image::new(tex).fit_to_exact_size(Vec2::new(36.0, 36.0)));
                    } else {
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(36.0, 36.0), egui::Sense::hover());
                        ui.painter().circle_filled(rect.center(), 18.0, accent);
                        let initial = identity_name
                            .chars()
                            .next()
                            .unwrap_or('?')
                            .to_uppercase()
                            .to_string();
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            initial,
                            FontId::proportional(15.0),
                            Color32::WHITE,
                        );
                    }
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        let truncated_name = if identity_name.chars().count() > 28 {
                            let mut s: String = identity_name.chars().take(28).collect();
                            s.push('…');
                            s
                        } else {
                            identity_name.clone()
                        };
                        ui.label(
                            RichText::new(truncated_name)
                                .strong()
                                .size(13.0)
                                .color(pal().text),
                        );
                        ui.label(
                            RichText::new(format!("@{identity_user}"))
                                .size(11.0)
                                .color(pal().text_dim),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new("Infinity Linux 1.0 Beta")
                                .color(accent)
                                .size(11.0),
                        );
                    });
                });
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let btn_size = Vec2::new(86.0, 28.0);
                    
                    let (r1, resp1) = ui.allocate_exact_size(btn_size, egui::Sense::click());
                    if resp1.hovered() {
                        ui.painter().rect_filled(r1, Rounding::same(8.0), pal().menu_hover);
                    }
                    draw_menu_icon(ui.painter(), Pos2::new(r1.left() + 14.0, r1.center().y), MenuIcon::Power, pal().text, accent);
                    ui.painter().text(Pos2::new(r1.left() + 28.0, r1.center().y), Align2::LEFT_CENTER, "Power off", FontId::proportional(12.5), pal().text);
                    if resp1.clicked() { do_power_off = true; }

                    let (r2, resp2) = ui.allocate_exact_size(btn_size, egui::Sense::click());
                    if resp2.hovered() {
                        ui.painter().rect_filled(r2, Rounding::same(8.0), pal().menu_hover);
                    }
                    draw_menu_icon(ui.painter(), Pos2::new(r2.left() + 14.0, r2.center().y), MenuIcon::Restart, pal().text, accent);
                    ui.painter().text(Pos2::new(r2.left() + 28.0, r2.center().y), Align2::LEFT_CENTER, "Restart", FontId::proportional(12.5), pal().text);
                    if resp2.clicked() { do_restart = true; }

                    let (r3, resp3) = ui.allocate_exact_size(btn_size, egui::Sense::click());
                    if resp3.hovered() {
                        ui.painter().rect_filled(r3, Rounding::same(8.0), pal().menu_hover);
                    }
                    draw_menu_icon(ui.painter(), Pos2::new(r3.left() + 14.0, r3.center().y), MenuIcon::Lock, pal().text, accent);
                    ui.painter().text(Pos2::new(r3.left() + 28.0, r3.center().y), Align2::LEFT_CENTER, "Lock", FontId::proportional(12.5), pal().text);
                    if resp3.clicked() { do_lock = true; }

                    let (r4, resp4) = ui.allocate_exact_size(btn_size, egui::Sense::click());
                    if resp4.hovered() {
                        ui.painter().rect_filled(r4, Rounding::same(8.0), pal().menu_hover);
                    }
                    ui.painter().text(r4.center(), Align2::CENTER_CENTER, if self.expanded { "Collapse" } else { "Expand" }, FontId::proportional(12.5), pal().text);
                    if resp4.clicked() { toggle_expanded = true; }
                });
                    });
                });
            });

        if let Some(key) = pin_toggle {
            apps::toggle_pin_key(&key);
            self.pinned = apps::load_pin_keys();
        }
        if let Some(app) = launch_desktop {
            if !launch_desktop_app(&app) {
                apps::open_popup(
                    "toast",
                    &["--toast", &format!("Could not open {}", app.name)],
                );
            }
            close_self(ctx);
        }
        if let Some(id) = launch {
            if id == AppId::Network {
                apps::open_popup("network", &["--network"]);
            } else {
                launch_external(id);
            }
            close_self(ctx);
        }
        if do_power_off {
            apps::power_off();
        }
        if do_restart {
            apps::restart();
        }
        if do_lock {
            apps::lock_screen();
            close_self(ctx);
        }
        if toggle_expanded {
            self.expanded = !self.expanded;
            system::set_setting("start_menu_expanded", if self.expanded { "true" } else { "false" });
        }
    }
}

// ---------------------------------------------------------------------------
// Quick settings
// ---------------------------------------------------------------------------

struct QuickApp {
    net: NetworkSnapshot,
    net_rx: Option<Receiver<NetworkSnapshot>>,
    net_action_rx: Option<Receiver<Result<String, String>>>,
    net_last_scan: Option<Instant>,
    net_message: Option<String>,
    net_busy: bool,
    bluetooth: Option<bool>,
    muted: Option<bool>,
    volume: Option<apps::VolumeState>,
    volume_dragging: bool,
    clock: String,
    date: String,
    battery: Option<u32>,
    battery_status: String,
    battery_detail: String,
    notifications: Vec<NotificationRecord>,
    prefs: DesktopPrefs,
    last_tick: u64,
    close: PopupClose,
}

impl QuickApp {
    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let prefs = system::load_prefs();
        let (clock, date) = system::clock_strings(&prefs);
        let battery = system::battery_info();
        Self {
            net: NetworkSnapshot::default(),
            net_rx: Some(network::spawn_scan(false)),
            net_action_rx: None,
            net_last_scan: Some(Instant::now()),
            net_message: None,
            net_busy: false,
            bluetooth: apps::bluetooth_enabled(),
            muted: apps::volume_muted(),
            volume: apps::volume_state(),
            volume_dragging: false,
            clock,
            date,
            battery: battery.as_ref().and_then(|b| b.percent),
            battery_status: battery
                .as_ref()
                .map(|b| b.status.clone())
                .unwrap_or_else(|| "AC".to_string()),
            battery_detail: battery
                .map(|b| b.detail)
                .unwrap_or_else(|| "Running on AC power".to_string()),
            notifications: notify::recent(3),
            prefs,
            last_tick: 0,
            close: PopupClose::new(),
        }
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.net_rx {
            if let Ok(snapshot) = rx.try_recv() {
                self.net = snapshot;
                self.net_rx = None;
            }
        }
        if let Some(rx) = &self.net_action_rx {
            if let Ok(result) = rx.try_recv() {
                self.net_action_rx = None;
                self.net_busy = false;
                match result {
                    Ok(msg) => self.net_message = Some(msg),
                    Err(err) => self.net_message = Some(err),
                }
                self.net_last_scan = None;
            }
        }
        if self.net_rx.is_none()
            && !self.net_busy
            && self
                .net_last_scan
                .map(|t| t.elapsed() > Duration::from_secs(20))
                .unwrap_or(true)
        {
            self.net_last_scan = Some(Instant::now());
            self.net_rx = Some(network::spawn_scan(false));
        }
    }
}

impl eframe::App for QuickApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] { [0.0, 0.0, 0.0, 0.0] }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.close.check(ctx) {
            close_self(ctx);
            return;
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if now != self.last_tick {
            self.last_tick = now;
            self.prefs = system::load_prefs();
            self.bluetooth = apps::bluetooth_enabled();
            self.muted = apps::volume_muted();
            if !self.volume_dragging {
                self.volume = apps::volume_state();
            }
            let (clock, date) = system::clock_strings(&self.prefs);
            self.clock = clock;
            self.date = date;
            self.notifications = notify::recent(3);
            if let Some(info) = system::battery_info() {
                self.battery = info.percent;
                self.battery_status = info.status;
                self.battery_detail = info.detail;
            } else {
                self.battery = None;
                self.battery_status = "AC".to_string();
                self.battery_detail = "Running on AC power".to_string();
            }
        }
        self.poll();
        ctx.request_repaint_after(Duration::from_millis(300));

        let mut open_network = false;
        let mut toggle_wifi: Option<bool> = None;
        let mut toggle_bt: Option<bool> = None;
        let mut toggle_mute: Option<bool> = None;
        let mut volume_apply: Option<u32> = None;
        let mut toggle_theme: Option<bool> = None;
        let mut toggle_smooth: Option<bool> = None;
        let mut open_settings = false;
        let mut open_task_manager = false;
        let mut take_screenshot = false;
        let mut do_power_off = false;
        let mut do_restart = false;
        let mut do_lock = false;
        let mut clear_notifications = false;
        let notifications = self.notifications.clone();
        let snapshot = self.net.clone();
        let battery_text = match self.battery {
            Some(p) => format!("{p}% · {}", self.battery_status),
            None => "AC power".to_string(),
        };
        let display = system::screen_mode();
        let clock = self.clock.clone();
        let date = self.date.clone();
        let accent = self.prefs.accent;
        let message = self.net_message.clone();
        let busy = self.net_busy;
        let battery_detail = self.battery_detail.clone();

        egui::CentralPanel::default()
            .frame(menu_popup_frame())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Quick settings").size(15.0).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_close_button(ui) {
                            close_self(ctx);
                        }
                    });
                });
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .id_salt("quick-scroll")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .show(ui, |ui| {
                let wifi_status = if let Some(ssid) = &snapshot.connected_ssid {
                    format!("Connected to {ssid}")
                } else if let Some(wired) = &snapshot.connected_wired {
                    format!("Ethernet: {wired}")
                } else if !snapshot.available {
                    "NetworkManager is starting…".to_string()
                } else if !snapshot.has_wifi {
                    "No Wi-Fi adapter found".to_string()
                } else if !snapshot.wifi_enabled {
                    "Wi-Fi is turned off".to_string()
                } else {
                    "Not connected".to_string()
                };

                let wifi_icon = if snapshot.connected_ssid.is_some() { MenuIcon::Wifi } else { MenuIcon::Globe };

                let wifi_label = format!("Wi-Fi · {wifi_status}");
                if menu_row(ui, &wifi_label, wifi_icon, None, Some(snapshot.wifi_enabled), accent) {
                    if !busy {
                        toggle_wifi = Some(!snapshot.wifi_enabled);
                    }
                }

                if let Some(bt) = self.bluetooth {
                    if menu_row(ui, "Bluetooth", MenuIcon::Bluetooth, None, Some(bt), accent) {
                        toggle_bt = Some(!bt);
                    }
                }

                let p = pal();
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Sound").strong().color(p.text));
                    if let Some(vol) = self.volume {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(format!("{}%", vol.percent)).color(p.text_dim));
                        });
                    }
                });
                ui.add_space(2.0);
                if let Some(vol) = self.volume {
                    let mut pct = vol.percent;
                    let muted = vol.muted;
                    ui.horizontal(|ui| {
                        let mute_label = if muted { "Unmute" } else { "Mute" };
                        if ui.button(mute_label).clicked() {
                            toggle_mute = Some(!muted);
                        }
                        let old_width = ui.spacing_mut().slider_width;
                        ui.spacing_mut().slider_width = 170.0;
                        let slider = egui::Slider::new(&mut pct, 0..=100).show_value(false);
                        let response = ui.add(slider);
                        ui.spacing_mut().slider_width = old_width;

                        if response.drag_started() {
                            self.volume_dragging = true;
                        }
                        if response.changed() {
                            if pct > 0 && muted {
                                toggle_mute = Some(false);
                            }
                            self.volume = Some(apps::VolumeState { percent: pct, muted: if pct > 0 { false } else { muted } });
                            if !self.volume_dragging {
                                volume_apply = Some(pct);
                            }
                        }
                        if response.drag_stopped() {
                            self.volume_dragging = false;
                            volume_apply = Some(pct);
                        }
                    });
                } else {
                    ui.label(RichText::new("No audio device or tool found (wpctl/pactl/amixer)").color(p.text_dim).size(11.0));
                }

                if menu_row(ui, "Dark theme", MenuIcon::Moon, None, Some(!self.prefs.light()), accent) {
                    toggle_theme = Some(!self.prefs.light());
                }

                if menu_row(ui, "Smooth taskbar", MenuIcon::Smooth, None, Some(self.prefs.smooth()), accent) {
                    toggle_smooth = Some(!self.prefs.smooth());
                }

                if let Some(msg) = &message {
                    ui.add_space(4.0);
                    ui.label(RichText::new(msg).size(11.5).color(pal().text_dim));
                }
                ui.add_space(8.0);
                theme::menu_separator(ui, &pal());
                ui.add_space(6.0);

                ui.label(RichText::new("Power").size(11.0).color(pal().text_dim).strong());
                ui.label(RichText::new(&battery_text).size(13.0));
                ui.label(RichText::new(&battery_detail).size(11.0).color(pal().text_dim));
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Display").size(11.0).color(pal().text_dim).strong());
                        ui.label(RichText::new(&display).size(13.0));
                    });
                    ui.add_space(18.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("Date & time").size(11.0).color(pal().text_dim).strong());
                        ui.label(RichText::new(format!("{clock} · {date}")).size(13.0));
                    });
                });
                ui.add_space(8.0);
                theme::menu_separator(ui, &pal());
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    ui.label(RichText::new("Notifications").size(11.0).color(pal().text_dim).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !notifications.is_empty() && ui.small_button("Clear").clicked() {
                            clear_notifications = true;
                        }
                    });
                });
                if notifications.is_empty() {
                    ui.label(RichText::new("No notifications").size(11.0).color(pal().text_dim));
                } else {
                    for n in &notifications {
                        let title = if n.app_name.is_empty() {
                            n.summary.clone()
                        } else if n.summary.is_empty() {
                            n.app_name.clone()
                        } else {
                            format!("{} · {}", n.app_name, n.summary)
                        };
                        ui.label(RichText::new(notify::truncate(&title, 42)).size(12.0));
                        if !n.body.is_empty() {
                            ui.label(
                                RichText::new(notify::truncate(&n.body, 64))
                                    .size(10.5)
                                    .color(pal().text_dim),
                            );
                        }
                    }
                }
                ui.add_space(8.0);
                theme::menu_separator(ui, &pal());
                ui.add_space(6.0);

                ui.horizontal_wrapped(|ui| {
                    if ui.button("Network & Wi-Fi").clicked() {
                        open_network = true;
                    }
                    if ui.button("All settings").clicked() {
                        open_settings = true;
                    }
                    if ui.button("Task Manager").clicked() {
                        open_task_manager = true;
                    }
                    if ui.button("Screenshot").clicked() {
                        take_screenshot = true;
                    }
                });
                ui.add_space(8.0);
                theme::menu_separator(ui, &pal());
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    let power_btn = egui::Button::new(RichText::new("").size(1.0))
                        .fill(pal().elevated)
                        .min_size(egui::vec2(28.0, 28.0));
                    let power_resp = ui.add(power_btn);
                    if power_resp.clicked() {
                        do_power_off = true;
                    }
                    draw_menu_icon(ui.painter(), power_resp.rect.center(), MenuIcon::Power, pal().text, accent);

                    let restart_btn = egui::Button::new(RichText::new("").size(1.0))
                        .fill(pal().elevated)
                        .min_size(egui::vec2(28.0, 28.0));
                    let restart_resp = ui.add(restart_btn);
                    if restart_resp.clicked() {
                        do_restart = true;
                    }
                    draw_menu_icon(ui.painter(), restart_resp.rect.center(), MenuIcon::Restart, pal().text, accent);

                    let lock_btn = egui::Button::new(RichText::new("").size(1.0))
                        .fill(pal().elevated)
                        .min_size(egui::vec2(28.0, 28.0));
                    let lock_resp = ui.add(lock_btn);
                    if lock_resp.clicked() {
                        do_lock = true;
                    }
                    draw_menu_icon(ui.painter(), lock_resp.rect.center(), MenuIcon::Lock, pal().text, accent);

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new("Infinity OS").color(accent).size(11.0));
                    });
                });
                    });
            });

        if clear_notifications {
            notify::clear();
            self.notifications.clear();
        }
        if open_network {
            apps::open_popup("network", &["--network"]);
            close_self(ctx);
        }
        if let Some(target) = toggle_wifi {
            if self.net_action_rx.is_none() {
                self.net_busy = true;
                self.net_message = Some(if target { "Turning Wi-Fi on…".to_string() } else { "Turning Wi-Fi off…".to_string() });
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(network::set_wifi_enabled(target));
                });
                self.net_action_rx = Some(rx);
            }
        }
        if let Some(target) = toggle_bt {
            self.bluetooth = Some(target);
            std::thread::spawn(move || {
                apps::set_bluetooth(target);
            });
        }
        if let Some(target) = toggle_mute {
            self.muted = Some(target);
            if let Some(v) = &mut self.volume {
                v.muted = target;
            }
            std::thread::spawn(move || {
                apps::set_volume_muted(target);
            });
        }
        if let Some(pct) = volume_apply {
            std::thread::spawn(move || {
                apps::set_volume(pct);
            });
        }
        if let Some(dark) = toggle_theme {
            let mode = if dark { "dark" } else { "light" };
            system::set_setting("theme_mode", mode);
            if let Ok(mut r) = std::process::Command::new("gsettings")
                .args(["set", "org.gnome.desktop.interface", "color-scheme", if dark { "prefer-dark" } else { "default" }])
                .spawn()
            {
                let _ = r.wait();
            }
            self.prefs = system::load_prefs();
        }
        if let Some(smooth) = toggle_smooth {
            system::set_setting("taskbar_style", if smooth { "smooth" } else { "classic" });
            system::set_setting("taskbar_style_migrated", "1");
            self.prefs = system::load_prefs();
        }
        if open_settings {
            launch_external(AppId::Settings);
            close_self(ctx);
        }
        if open_task_manager {
            launch_external(AppId::Monitor);
            close_self(ctx);
        }
        if take_screenshot {
            launch_external(AppId::Screenshot);
            close_self(ctx);
        }
        if do_power_off {
            apps::power_off();
        }
        if do_restart {
            apps::restart();
        }
        if do_lock {
            apps::lock_screen();
            close_self(ctx);
        }
    }
}

// System tray overflow popup. NOTE: StatusNotifierItem host is not
// implemented (no watcher exists in this shell yet); this overflow is
// window-list based: running/background apps, hide/show per app.
struct GroupInfo {
    app_id: String,
    name: String,
    icon_name: Option<String>,
    window_count: usize,
    all_minimized: bool,
    first_window_id: u64,
    first_window_minimized: bool,
    is_hidden: bool,
}

struct TrayApp {
    list: Option<WindowList>,
    windows: Vec<WindowInfo>,
    desktops: Vec<DesktopApp>,
    icons: IconSet,
    prefs: DesktopPrefs,
    close: PopupClose,
    last_sec: u64,
}

impl TrayApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let list = WindowList::start();
        let windows = if let Some(ref l) = list {
            if let Ok(guard) = l.list.lock() {
                guard.clone()
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        let desktops = apps::scan_desktop_apps();
        let icons = IconSet::new();
        let prefs = system::load_prefs();
        let close = PopupClose::new();

        Self {
            list,
            windows,
            desktops,
            icons,
            prefs,
            close,
            last_sec: 0,
        }
    }
}

impl eframe::App for TrayApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] { [0.0, 0.0, 0.0, 0.0] }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.close.check(ctx) {
            close_self(ctx);
        }

        if let Some(ref l) = self.list {
            if let Ok(guard) = l.list.lock() {
                self.windows = guard.clone();
            }
        }

        let now_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        if now_sec != self.last_sec {
            self.last_sec = now_sec;
            self.prefs = system::load_prefs();
        }

        ctx.request_repaint_after(Duration::from_millis(300));

        let mut hidden_groups: Vec<GroupInfo> = Vec::new();
        let mut bg_groups: Vec<GroupInfo> = Vec::new();

        let mut app_windows: std::collections::HashMap<String, Vec<&WindowInfo>> = std::collections::HashMap::new();

        for w in &self.windows {
            let aid = w.app_id.to_lowercase();
            if aid == "infinity-taskbar"
                || aid.starts_with("infinity-start")
                || aid.starts_with("infinity-quick")
                || aid.starts_with("infinity-tray")
                || aid.starts_with("infinity-network")
                || aid.starts_with("infinity-windowmenu")
            {
                continue;
            }
            app_windows.entry(w.app_id.clone()).or_default().push(w);
        }

        for (app_id, wins) in app_windows {
            if wins.is_empty() {
                continue;
            }
            let first = wins[0];
            let matching_app = self.desktops.iter().find(|d| apps::desktop_app_matches(d, first));
            let name = matching_app
                .map(|d| d.name.clone())
                .unwrap_or_else(|| if first.app_id.is_empty() { first.title.clone() } else { first.app_id.clone() });
            let icon_name = matching_app.map(|d| d.icon.clone());

            let window_count = wins.len();
            let all_minimized = wins.iter().all(|w| w.minimized);
            let first_window_id = first.id;
            let first_window_minimized = first.minimized;
            let is_hidden = self.prefs.tray_is_hidden(&app_id);

            let group = GroupInfo {
                app_id,
                name,
                icon_name,
                window_count,
                all_minimized,
                first_window_id,
                first_window_minimized,
                is_hidden,
            };

            if is_hidden {
                hidden_groups.push(group);
            } else {
                bg_groups.push(group);
            }
        }

        let mut action_toggle: Option<String> = None;
        let mut action_focus: Option<(u64, bool)> = None;

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                let max_rect = ui.max_rect();
                let width = 344.0_f32.min(max_rect.width());
                let height = 460.0_f32.min(max_rect.height());
                let x = max_rect.max.x - width;
                let y = max_rect.max.y - height;
                let card = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, height));

                ui.allocate_ui_at_rect(card, |ui| {
                    menu_popup_frame().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Hidden icons").strong().font(FontId::proportional(15.0)));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if icon_close_button(ui) {
                                    close_self(ctx);
                                }
                            });
                        });

                        ui.add_space(4.0);
                        ui.label(
                            RichText::new("Background and hidden apps. Click to open; Show/Hide toggles taskbar visibility.")
                                .color(pal().text_dim)
                                .font(FontId::proportional(11.0)),
                        );
                        ui.add_space(8.0);

                        egui::ScrollArea::vertical()
                            .id_salt("tray-scroll")
                            .max_height(340.0)
                            .show(ui, |ui| {
                                let p = pal();
                                let px = icon_px(ctx, Rect::from_min_size(Pos2::ZERO, Vec2::splat(28.0)));

                                ui.label(RichText::new("Hidden from taskbar").strong().font(FontId::proportional(12.0)));
                                ui.add_space(4.0);

                                if hidden_groups.is_empty() {
                                    ui.label(RichText::new("Nothing hidden").color(p.text_dim).font(FontId::proportional(11.0)));
                                } else {
                                    for g in &hidden_groups {
                                        let tex = if let Some(ref iname) = g.icon_name {
                                            self.icons.texture_for_name(ctx, iname, px)
                                        } else {
                                            self.icons.texture_for_window(ctx, &g.app_id, &g.name, px)
                                        };

                                        let sub = if g.window_count > 1 {
                                            if g.all_minimized {
                                                format!("{} windows · minimized", g.window_count)
                                            } else {
                                                format!("{} windows · running", g.window_count)
                                            }
                                        } else if g.all_minimized {
                                            "1 window · minimized".to_string()
                                        } else {
                                            "running".to_string()
                                        };

                                        let resp = ui.allocate_response(Vec2::new(ui.available_width(), 44.0), egui::Sense::click());
                                        if resp.hovered() {
                                            ui.painter().rect_filled(resp.rect, Rounding::same(10.0), p.menu_hover);
                                        }

                                        let icon_rect = Rect::from_min_size(resp.rect.min + Vec2::new(8.0, 8.0), Vec2::new(28.0, 28.0));
                                        paint_icon_named(ui, icon_rect, tex.as_ref(), IconKind::Generic, &g.name);

                                        let text_rect = Rect::from_min_max(
                                            resp.rect.min + Vec2::new(44.0, 6.0),
                                            resp.rect.max - Vec2::new(60.0, 6.0),
                                        );
                                        ui.allocate_ui_at_rect(text_rect, |ui| {
                                            ui.vertical(|ui| {
                                                ui.label(RichText::new(&g.name).color(p.text).font(FontId::proportional(13.0)));
                                                ui.label(RichText::new(sub).color(p.text_dim).font(FontId::proportional(11.0)));
                                            });
                                        });

                                        let btn_rect = Rect::from_min_size(
                                            Pos2::new(resp.rect.max.x - 56.0, resp.rect.top() + 10.0),
                                            Vec2::new(48.0, 24.0),
                                        );
                                        let btn_resp = ui.allocate_ui_at_rect(btn_rect, |ui| {
                                            ui.button(RichText::new("Show").font(FontId::proportional(11.0)))
                                        }).inner;

                                        if btn_resp.clicked() {
                                            action_toggle = Some(g.app_id.clone());
                                        } else if resp.clicked() {
                                            action_focus = Some((g.first_window_id, g.first_window_minimized));
                                        }
                                    }
                                }

                                ui.add_space(8.0);
                                ui.label(RichText::new("Running in background").strong().font(FontId::proportional(12.0)));
                                ui.add_space(4.0);

                                if bg_groups.is_empty() {
                                    ui.label(RichText::new("No background apps running").color(p.text_dim).font(FontId::proportional(11.0)));
                                } else {
                                    for g in &bg_groups {
                                        let tex = if let Some(ref iname) = g.icon_name {
                                            self.icons.texture_for_name(ctx, iname, px)
                                        } else {
                                            self.icons.texture_for_window(ctx, &g.app_id, &g.name, px)
                                        };

                                        let sub = if g.window_count > 1 {
                                            if g.all_minimized {
                                                format!("{} windows · minimized", g.window_count)
                                            } else {
                                                format!("{} windows · running", g.window_count)
                                            }
                                        } else if g.all_minimized {
                                            "1 window · minimized".to_string()
                                        } else {
                                            "running".to_string()
                                        };

                                        let resp = ui.allocate_response(Vec2::new(ui.available_width(), 44.0), egui::Sense::click());
                                        if resp.hovered() {
                                            ui.painter().rect_filled(resp.rect, Rounding::same(10.0), p.menu_hover);
                                        }

                                        let icon_rect = Rect::from_min_size(resp.rect.min + Vec2::new(8.0, 8.0), Vec2::new(28.0, 28.0));
                                        paint_icon_named(ui, icon_rect, tex.as_ref(), IconKind::Generic, &g.name);

                                        let text_rect = Rect::from_min_max(
                                            resp.rect.min + Vec2::new(44.0, 6.0),
                                            resp.rect.max - Vec2::new(60.0, 6.0),
                                        );
                                        ui.allocate_ui_at_rect(text_rect, |ui| {
                                            ui.vertical(|ui| {
                                                ui.label(RichText::new(&g.name).color(p.text).font(FontId::proportional(13.0)));
                                                ui.label(RichText::new(sub).color(p.text_dim).font(FontId::proportional(11.0)));
                                            });
                                        });

                                        let btn_rect = Rect::from_min_size(
                                            Pos2::new(resp.rect.max.x - 56.0, resp.rect.top() + 10.0),
                                            Vec2::new(48.0, 24.0),
                                        );
                                        let btn_resp = ui.allocate_ui_at_rect(btn_rect, |ui| {
                                            ui.button(RichText::new("Hide").font(FontId::proportional(11.0)))
                                        }).inner;

                                        if btn_resp.clicked() {
                                            action_toggle = Some(g.app_id.clone());
                                        } else if resp.clicked() {
                                            action_focus = Some((g.first_window_id, g.first_window_minimized));
                                        }
                                    }
                                }
                            });
                    });
                });
            });

        if let Some(app_id) = action_toggle {
            let mut hidden_list = self.prefs.tray_hidden.clone();
            if hidden_list.contains(&app_id) {
                hidden_list.retain(|x| x != &app_id);
            } else {
                hidden_list.push(app_id);
            }
            let joined = hidden_list.join(",");
            system::set_setting("tray_hidden", &joined);
            self.prefs = system::load_prefs();
        }

        if let Some((id, minimized)) = action_focus {
            if let Some(ref l) = self.list {
                if minimized {
                    l.send(id, WindowCmd::Unminimize);
                }
                l.send(id, WindowCmd::Activate);
            }
            close_self(ctx);
        }
    }
}

// ---------------------------------------------------------------------------
// Network & Wi-Fi panel
// ---------------------------------------------------------------------------

struct NetworkApp {
    net: NetworkSnapshot,
    net_rx: Option<Receiver<NetworkSnapshot>>,
    net_action_rx: Option<Receiver<Result<String, String>>>,
    net_last_scan: Option<Instant>,
    net_rescanned_at: Instant,
    net_selected: Option<WifiNetwork>,
    net_password: String,
    net_identity: String,
    net_show_password: bool,
    net_focus_password: bool,
    net_message: Option<(String, bool)>,
    net_busy: bool,
    prefs: DesktopPrefs,
    close: PopupClose,
}

impl NetworkApp {
    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        Self {
            net: NetworkSnapshot::default(),
            net_rx: Some(network::spawn_scan(true)),
            net_action_rx: None,
            net_last_scan: Some(Instant::now()),
            net_rescanned_at: Instant::now(),
            net_selected: None,
            net_password: String::new(),
            net_identity: String::new(),
            net_show_password: false,
            net_focus_password: false,
            net_message: None,
            net_busy: false,
            prefs: system::load_prefs(),
            close: PopupClose::new(),
        }
    }

    fn start_scan(&mut self, force: bool) {
        if self.net_busy || self.net_rx.is_some() {
            return;
        }
        self.net_last_scan = Some(Instant::now());
        if force {
            self.net_rescanned_at = Instant::now();
            self.net_message = None;
        }
        self.net_rx = Some(network::spawn_scan(force));
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.net_rx {
            if let Ok(snapshot) = rx.try_recv() {
                self.net = snapshot;
                if let Some(ref selected) = self.net_selected {
                    if let Some(fresh) = self.net.networks.iter().find(|n| n.ssid == selected.ssid) {
                        self.net_selected = Some(fresh.clone());
                    }
                }
                self.net_rx = None;
            }
        }
        if let Some(rx) = &self.net_action_rx {
            if let Ok(result) = rx.try_recv() {
                self.net_action_rx = None;
                self.net_busy = false;
                match result {
                    Ok(msg) => {
                        self.net_message = Some((msg, false));
                        self.net_selected = None;
                        self.net_password.clear();
                        self.net_identity.clear();
                        self.net_focus_password = false;
                    }
                    Err(err) => {
                        self.net_message = Some((err, true));
                        self.net_focus_password = true;
                    }
                }
                self.net_last_scan = None;
                self.net_rescanned_at = Instant::now() - Duration::from_secs(28);
            }
        }
        if self.net_rx.is_none()
            && !self.net_busy
            && self.net_selected.is_none()
            && self
                .net_last_scan
                .map(|t| t.elapsed() > Duration::from_secs(8))
                .unwrap_or(true)
        {
            let force = self.net_rescanned_at.elapsed() > Duration::from_secs(25);
            self.start_scan(force);
        }
    }
}

impl eframe::App for NetworkApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] { [0.0, 0.0, 0.0, 0.0] }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.close.check(ctx) {
            close_self(ctx);
            return;
        }
        self.poll();
        ctx.request_repaint_after(Duration::from_millis(250));

        let mut refresh = false;
        let mut enable_wifi = false;
        let mut select: Option<WifiNetwork> = None;
        let mut deselect = false;
        let mut connect: Option<(String, Option<String>, Option<String>)> = None;
        let mut disconnect_device: Option<String> = None;
        let mut forget_ssid: Option<String> = None;
        let mut cancel = false;
        let mut close = false;
        let mut focus_consumed = false;
        let mut submit = false;

        let snapshot = self.net.clone();
        let selected = self.net_selected.clone();
        let message = self.net_message.clone();
        let busy = self.net_busy;
        let accent = self.prefs.accent;
        let mut password = self.net_password.clone();
        let mut identity = self.net_identity.clone();
        let mut show_password = self.net_show_password;
        let mut focus_password = self.net_focus_password;
        let scanning = self.net_rx.is_some();

        // Reserve the selected-network footer (title, password, Show
        // password, Connect/Cancel, message) plus fixed header/status/
        // toggle/refresh rows, so Connect is never clipped below the
        // popup bottom even when labwc shrinks the window on small
        // displays. The list scrolls instead.
        let footer_reserved = match selected.as_ref() {
            None => 40.0,
            Some(sel) => {
                if snapshot.connected_ssid.as_deref() == Some(&sel.ssid) || sel.is_open() {
                    130.0
                } else if sel.is_enterprise() {
                    225.0
                } else {
                    190.0
                }
            }
        };
        let list_max_height =
            (ctx.screen_rect().height() - 215.0 - footer_reserved).clamp(48.0, 260.0);

        egui::CentralPanel::default()
            .frame(menu_popup_frame())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let header_icon = if snapshot.connected_ssid.is_some() {
                        MenuIcon::Wifi
                    } else {
                        MenuIcon::Globe
                    };
                    draw_menu_icon(ui.painter(), ui.cursor().min + Vec2::new(8.0, 10.0), header_icon, pal().text, accent);
                    ui.add_space(20.0);
                    ui.label(RichText::new("Network & Wi-Fi").size(15.0).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_close_button(ui) {
                            close = true;
                        }
                    });
                });
                ui.add_space(4.0);
                theme::menu_separator(ui, &pal());
                ui.add_space(4.0);

                let status = if let Some(ssid) = &snapshot.connected_ssid {
                    format!("Connected to {ssid}")
                } else if snapshot.connected_wired.is_some() {
                    if let Some(ref dev) = snapshot.connected_wired_device {
                        format!("Ethernet connected: {dev}")
                    } else {
                        "Ethernet connected".to_string()
                    }
                } else if snapshot.available {
                    if snapshot.wifi_enabled {
                        "Not connected to Wi-Fi".to_string()
                    } else {
                        "Wi-Fi is turned off".to_string()
                    }
                } else {
                    "NetworkManager is starting...".to_string()
                };
                let connected = snapshot.connected_ssid.is_some() || snapshot.connected_wired.is_some();
                ui.label(
                    RichText::new(status).color(if connected { accent } else { pal().text_dim }),
                );

                if snapshot.available && !snapshot.has_wifi {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("No Wi-Fi adapter was detected. Check the adapter and restart.")
                            .color(pal().text_dim)
                            .size(11.0),
                    );
                }

                if snapshot.available && snapshot.has_wifi {
                    ui.add_space(2.0);
                    let wifi_label = if snapshot.wifi_enabled { "Wi-Fi Enabled" } else { "Wi-Fi Disabled" };
                    if menu_row(ui, wifi_label, MenuIcon::Wifi, None, Some(snapshot.wifi_enabled), accent) {
                        enable_wifi = true;
                    }
                    theme::menu_separator(ui, &pal());
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if snapshot.connected_wired.is_some() {
                        if let Some(device) = &snapshot.connected_wired_device {
                            if ui.add_enabled(!busy, egui::Button::new("Disconnect Ethernet")).clicked() {
                                disconnect_device = Some(device.clone());
                            }
                        }
                    }
                    ui.add_space(8.0);
                    if ui.add_enabled(!busy && !scanning, egui::Button::new("Refresh networks")).clicked() {
                        refresh = true;
                    }
                    if scanning {
                        ui.label(RichText::new("Scanning...").color(pal().text_dim).size(11.0));
                    }
                });

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);
                ui.label(
                    RichText::new("Available networks")
                        .size(11.0)
                        .color(pal().text_dim)
                        .strong(),
                );
                ui.add_space(2.0);

                egui::ScrollArea::vertical()
                    .id_salt("network-list-scroll")
                    .max_height(list_max_height)
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .show(ui, |ui| {
                        if snapshot.networks.is_empty() {
                            ui.add_space(12.0);
                            let empty = if !snapshot.available {
                                "NetworkManager is starting..."
                            } else if !snapshot.has_wifi {
                                "No Wi-Fi hardware found. Ethernet works automatically."
                            } else if !snapshot.wifi_enabled {
                                "Wi-Fi is turned off. Use Turn Wi-Fi on above."
                            } else {
                                "No Wi-Fi networks found. Move closer and click Refresh."
                            };
                            ui.label(RichText::new(empty).color(pal().text_dim).size(12.0));
                        }
                        for net in &snapshot.networks {
                            let row_height = 40.0;
                            let row = Rect::from_min_size(
                                Pos2::new(ui.cursor().min.x, ui.cursor().min.y),
                                Vec2::new(ui.available_width(), row_height),
                            );
                            let is_selected = selected.as_ref().map_or(false, |s| s.ssid == net.ssid);
                            let is_connected = snapshot.connected_ssid.as_deref() == Some(&net.ssid);
                            let resp = ui.interact(
                                row,
                                egui::Id::new(("wifi-row", &net.ssid)),
                                egui::Sense::click(),
                            );
                            if resp.hovered() {
                                ui.painter().rect_filled(row, Rounding::same(6.0), pal().elevated);
                            }
                            if is_selected {
                                ui.painter().rect_stroke(
                                    row,
                                    Rounding::same(6.0),
                                    Stroke::new(1.5, accent),
                                );
                            }
                            if resp.has_focus() {
                                ui.painter().rect_stroke(
                                    row,
                                    Rounding::same(6.0),
                                    Stroke::new(1.5, pal().text),
                                );
                            }

                            draw_wifi_bars(
                                ui.painter(),
                                Pos2::new(row.left() + 14.0, row.center().y),
                                net.signal,
                                accent,
                            );

                            let label = if is_connected {
                                format!("{}  (connected)", net.ssid)
                            } else {
                                net.ssid.clone()
                            };
                            let label_pos = Pos2::new(row.left() + 36.0, row.center().y - 8.0);
                            let truncated_label = if label.len() > 36 {
                                format!("{}...", &label[..33])
                            } else {
                                label
                            };
                            ui.painter().text(
                                label_pos,
                                Align2::LEFT_CENTER,
                                truncated_label,
                                FontId::proportional(12.5),
                                pal().text,
                            );

                            let mut detail = String::new();
                            detail.push_str(&net.security_label());
                            detail.push_str(" · ");
                            detail.push_str(&format!("{}%", net.signal));
                            if snapshot.is_saved(&net.ssid) {
                                detail.push_str(" · Saved");
                            }
                            if is_connected {
                                detail.push_str(" · Connected");
                            }
                            ui.painter().text(
                                Pos2::new(row.left() + 36.0, row.center().y + 9.0),
                                Align2::LEFT_CENTER,
                                detail,
                                FontId::proportional(10.0),
                                pal().text_dim,
                            );

                            if net.secured() {
                                theme::draw_lock(ui.painter(), Pos2::new(row.right() - 18.0, row.center().y), pal().text_dim);
                            }
                            if is_connected {
                                theme::draw_check(ui.painter(), Pos2::new(row.right() - (if net.secured() { 36.0 } else { 18.0 }), row.center().y), accent);
                            }

                            if resp.clicked() && !busy {
                                if is_selected && !is_connected {
                                    deselect = true;
                                } else {
                                    select = Some(net.clone());
                                }
                            }
                            ui.allocate_space(Vec2::new(row.width(), row_height));
                        }
                    });

                if let Some(sel) = &selected {
                    ui.add_space(6.0);
                    let is_connected = snapshot.connected_ssid.as_deref() == Some(&sel.ssid);
                    let is_saved = snapshot.is_saved(&sel.ssid);
                    let title = if sel.secured() {
                        format!("{} ({})", sel.ssid, sel.security_label())
                    } else {
                        sel.ssid.clone()
                    };
                    ui.label(RichText::new(title).size(13.0).strong());

                    if is_connected {
                        ui.add_space(4.0);
                        ui.label(RichText::new("Connected").color(accent).size(12.0));
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.add_enabled(!busy, egui::Button::new("Disconnect")).clicked() {
                                disconnect_device = snapshot.connected_device.clone();
                            }
                            if is_saved && ui.add_enabled(!busy, egui::Button::new("Forget")).clicked() {
                                forget_ssid = Some(sel.ssid.clone());
                            }
                        });
                        if focus_password {
                            focus_password = false;
                        }
                    } else {
                        let mut submit_enter = false;
                        if sel.is_open() {
                            ui.add_space(4.0);
                            ui.label(RichText::new("Open network - no password").color(pal().text_dim).size(11.0));
                            if focus_password {
                                focus_password = false;
                            }
                        } else if sel.is_enterprise() {
                            ui.add_space(4.0);
                            let ident_resp = ui.add(
                                egui::TextEdit::singleline(&mut identity)
                                    .hint_text("Username / identity")
                                    .desired_width(f32::INFINITY)
                                    .id_salt("wifi-identity"),
                            );
                            if focus_password && !focus_consumed {
                                ident_resp.request_focus();
                                focus_consumed = true;
                            }
                            if ident_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                submit_enter = true;
                            }
                            ui.add_space(4.0);
                            let pw_resp = ui.add(
                                egui::TextEdit::singleline(&mut password)
                                    .password(!show_password)
                                    .hint_text("Password")
                                    .desired_width(f32::INFINITY)
                                    .id_salt("wifi-password"),
                            );
                            if focus_password && !focus_consumed {
                                pw_resp.request_focus();
                                focus_consumed = true;
                            }
                            if pw_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                submit_enter = true;
                            }
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                ui.add(egui::Checkbox::new(&mut show_password, "Show password"));
                            });
                            if !password.is_empty() {
                                if let Err(e) = network::validate_password(&sel.security, &password) {
                                    ui.add_space(2.0);
                                    ui.label(RichText::new(e).color(Color32::from_rgb(0xE5, 0x53, 0x4B)).size(11.0));
                                }
                            }
                        } else if sel.secured() {
                            ui.add_space(4.0);
                            let hint = if is_saved { "Password (leave empty to use saved)" } else { "Password" };
                            let pw_resp = ui.add(
                                egui::TextEdit::singleline(&mut password)
                                    .password(!show_password)
                                    .hint_text(hint)
                                    .desired_width(f32::INFINITY)
                                    .id_salt("wifi-password"),
                            );
                            if focus_password && !focus_consumed {
                                pw_resp.request_focus();
                                focus_consumed = true;
                            }
                            if pw_resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                submit_enter = true;
                            }
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                ui.add(egui::Checkbox::new(&mut show_password, "Show password"));
                            });
                            if !password.is_empty() {
                                if let Err(e) = network::validate_password(&sel.security, &password) {
                                    ui.add_space(2.0);
                                    ui.label(RichText::new(e).color(Color32::from_rgb(0xE5, 0x53, 0x4B)).size(11.0));
                                }
                            }
                        }

                        let can_connect = !busy && (sel.is_open() ||
                            (sel.is_enterprise() && !identity.trim().is_empty() && network::validate_password(&sel.security, &password).is_ok()) ||
                            (sel.secured() && ((is_saved && password.is_empty()) || network::validate_password(&sel.security, &password).is_ok())));
                        let pw_opt = if password.is_empty() { None } else { Some(password.clone()) };
                        let ident_opt = if sel.is_enterprise() { Some(identity.clone()) } else { None };
                        let connect_tuple = (sel.ssid.clone(), pw_opt, ident_opt);

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            let button_text = if busy { "Connecting..." } else { "Connect" };
                            if ui.add_enabled(can_connect, egui::Button::new(RichText::new(button_text).strong()).fill(accent).min_size(Vec2::new(100.0, 30.0))).clicked() {
                                connect = Some(connect_tuple.clone());
                            }
                            if ui.add_enabled(!busy, egui::Button::new("Cancel")).clicked() {
                                cancel = true;
                            }
                        });
                        submit = submit_enter && can_connect;
                        if submit {
                            connect = Some(connect_tuple);
                        }
                    }
                }

                if let Some((msg, is_error)) = &message {
                    ui.add_space(4.0);
                    ui.label(RichText::new(msg).color(if *is_error { Color32::from_rgb(0xE5, 0x53, 0x4B) } else { accent }).size(11.5));
                }
            });

        if cancel || deselect {
            self.net_selected = None;
            password.clear();
            identity.clear();
            focus_password = false;
        } else if let Some(net) = select {
            if selected.as_ref().map_or(true, |s| s.ssid != net.ssid) {
                password.clear();
                identity.clear();
                self.net_message = None;
            }
            focus_password = net.secured();
            self.net_selected = Some(net);
        } else {
            self.net_selected = selected;
        }
        self.net_password = password;
        self.net_identity = identity;
        self.net_show_password = show_password;
        self.net_focus_password = focus_password;

        if close {
            close_self(ctx);
        }
        if refresh {
            self.net_last_scan = None;
            self.start_scan(true);
        }
        if enable_wifi {
            if self.net_action_rx.is_none() {
                self.net_busy = true;
                let target_state = !snapshot.wifi_enabled;
                self.net_message = Some((if target_state { "Turning Wi-Fi on..." } else { "Turning Wi-Fi off..." }.to_string(), false));
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(network::set_wifi_enabled(target_state));
                });
                self.net_action_rx = Some(rx);
            }
        }
        if let Some((ssid, pw_opt, ident_opt)) = connect {
            if self.net_action_rx.is_none() {
                self.net_busy = true;
                self.net_message = Some((format!("Connecting to {}...", ssid), false));
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let result = if let Some(identity) = ident_opt {
                        network::connect_enterprise(&ssid, &identity, pw_opt.as_deref().unwrap_or(""))
                    } else {
                        network::connect(&ssid, pw_opt.as_deref())
                    };
                    let _ = tx.send(result);
                });
                self.net_action_rx = Some(rx);
            }
        }
        if let Some(device) = disconnect_device {
            if self.net_action_rx.is_none() {
                self.net_busy = true;
                self.net_message = Some(("Disconnecting...".to_string(), false));
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let result = network::disconnect(&device).map(|_| "Disconnected".to_string());
                    let _ = tx.send(result);
                });
                self.net_action_rx = Some(rx);
            }
        }
        if let Some(ssid) = forget_ssid {
            if self.net_action_rx.is_none() {
                self.net_busy = true;
                self.net_message = Some(("Forgetting network...".to_string(), false));
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let result = network::forget(&ssid).map(|_| format!("Forgot {}", ssid));
                    let _ = tx.send(result);
                });
                self.net_action_rx = Some(rx);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Window menu
// ---------------------------------------------------------------------------

struct WindowMenuApp {
    list: Option<WindowList>,
    target_app: String,
    target_title: String,
    /// Taskbar pin key of the app (built-in slug or `desktop:<id>`), or empty
    /// when the app cannot be pinned.
    pin_key: String,
    app_name: String,
    desktops: Vec<DesktopApp>,
    found: Option<WindowInfo>,
    deadline: Instant,
    prefs: DesktopPrefs,
    close: PopupClose,
}

impl WindowMenuApp {
    fn new(
        _cc: &eframe::CreationContext<'_>,
        app_id: String,
        title: String,
        pin_key: String,
        app_name: String,
    ) -> Self {
        Self {
            list: WindowList::start(),
            target_app: app_id,
            target_title: title,
            pin_key,
            app_name,
            desktops: apps::scan_desktop_apps(),
            found: None,
            deadline: Instant::now() + Duration::from_millis(1500),
            prefs: system::load_prefs(),
            close: PopupClose::new(),
        }
    }
}

impl eframe::App for WindowMenuApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] { [0.0, 0.0, 0.0, 0.0] }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.close.check(ctx) {
            close_self(ctx);
            return;
        }
        // No window title = app menu for a taskbar icon (pin/unpin and
        // commands that apply to all windows of the app).
        let app_menu = self.target_title.is_empty();
        let mut group: Vec<WindowInfo> = Vec::new();
        if app_menu {
            if let Some(list) = &self.list {
                if let Ok(guard) = list.list.lock() {
                    group = guard
                        .iter()
                        .filter(|w| {
                            apps::key_matches_window(&self.pin_key, w, &self.desktops)
                        })
                        .cloned()
                        .collect();
                }
            }
        } else if self.found.is_none() {
            if let Some(list) = &self.list {
                if let Ok(guard) = list.list.lock() {
                    let exact = guard.iter().find(|w| {
                        w.title == self.target_title
                            && (self.target_app.is_empty()
                                || w.app_id.eq_ignore_ascii_case(&self.target_app))
                    });
                    let loose = guard
                        .iter()
                        .find(|w| w.title == self.target_title)
                        .or_else(|| {
                            guard
                                .iter()
                                .find(|w| !self.target_app.is_empty()
                                    && w.app_id.eq_ignore_ascii_case(&self.target_app))
                        });
                    if let Some(w) = exact.or(loose) {
                        self.found = Some(w.clone());
                    }
                }
            }
            if self.found.is_none() {
                if Instant::now() > self.deadline {
                    close_self(ctx);
                    return;
                }
                ctx.request_repaint_after(Duration::from_millis(80));
            }
        }
        // (command, window id; None = every window in the group)
        let mut cmd: Option<(WindowCmd, Option<u64>)> = None;
        let mut toggle_pin = false;
        let accent = self.prefs.accent;
        let pinnable = !self.pin_key.is_empty()
            && (apps::app_from_slug_any(&self.pin_key).is_some()
                || self.pin_key.starts_with("desktop:"));
        let pinned = apps::load_pin_keys().iter().any(|k| k == &self.pin_key);
        let heading = if app_menu {
            self.app_name.clone()
        } else {
            self.found
                .as_ref()
                .map(|w| w.title.chars().take(28).collect::<String>())
                .unwrap_or_default()
        };
        egui::CentralPanel::default()
            .frame(menu_popup_frame())
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("windowmenu-scroll")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .show(ui, |ui| {
                        if !heading.is_empty() {
                            ui.label(
                                RichText::new(&heading)
                                    .size(11.0)
                                    .color(accent)
                                    .strong(),
                            );
                            ui.add_space(2.0);
                        }
                        let p = pal();
                        if app_menu {
                            if group.is_empty() {
                                ui.label(
                                    RichText::new("No open windows")
                                        .size(11.5)
                                        .color(pal().text_dim),
                                );
                            } else {
                                let next = group
                                    .iter()
                                    .find(|w| !w.activated || w.minimized)
                                    .unwrap_or(&group[0])
                                    .id;
                                let (switch_label, switch_icon) = if group.len() > 1 {
                                    ("Switch to next window", MenuIcon::Switch)
                                } else if group[0].minimized {
                                    ("Restore window", MenuIcon::Restore)
                                } else {
                                    ("Switch to window", MenuIcon::Switch)
                                };
                                if menu_row(ui, switch_label, switch_icon, None, None, accent) {
                                    let minimized =
                                        group.iter().any(|w| w.id == next && w.minimized);
                                    cmd = Some((
                                        if minimized {
                                            WindowCmd::Unminimize
                                        } else {
                                            WindowCmd::Activate
                                        },
                                        Some(next),
                                    ));
                                }
                                if menu_row(ui, "Minimize", MenuIcon::Minimize, None, None, accent) {
                                    cmd = Some((WindowCmd::Minimize, None));
                                }
                                let (max_label, max_icon) = if group.iter().all(|w| w.maximized) {
                                    ("Restore size", MenuIcon::Restore)
                                } else {
                                    ("Maximize", MenuIcon::Maximize)
                                };
                                if menu_row(ui, max_label, max_icon, None, None, accent) {
                                    cmd = Some((
                                        if group.iter().all(|w| w.maximized) {
                                            WindowCmd::Unmaximize
                                        } else {
                                            WindowCmd::Maximize
                                        },
                                        None,
                                    ));
                                }
                                if menu_row(ui, "Close", MenuIcon::Close, None, None, accent) {
                                    cmd = Some((WindowCmd::Close, None));
                                }
                            }
                        } else if let Some(win) = &self.found {
                            let (win_label, win_icon) = if win.minimized {
                                ("Restore window", MenuIcon::Restore)
                            } else {
                                ("Switch to window", MenuIcon::Switch)
                            };
                            if menu_row(ui, win_label, win_icon, None, None, accent) {
                                cmd = Some((
                                    if win.minimized {
                                        WindowCmd::Unminimize
                                    } else {
                                        WindowCmd::Activate
                                    },
                                    Some(win.id),
                                ));
                            }
                            if menu_row(ui, "Minimize", MenuIcon::Minimize, None, None, accent) {
                                cmd = Some((WindowCmd::Minimize, Some(win.id)));
                            }
                            let (win_max_lbl, win_max_ic) = if win.maximized {
                                ("Restore size", MenuIcon::Restore)
                            } else {
                                ("Maximize", MenuIcon::Maximize)
                            };
                            if menu_row(ui, win_max_lbl, win_max_ic, None, None, accent) {
                                cmd = Some((
                                    if win.maximized {
                                        WindowCmd::Unmaximize
                                    } else {
                                        WindowCmd::Maximize
                                    },
                                    Some(win.id),
                                ));
                            }
                            if menu_row(ui, "Close", MenuIcon::Close, None, None, accent) {
                                cmd = Some((WindowCmd::Close, Some(win.id)));
                            }
                        } else {
                            ui.label(RichText::new("…").color(p.text_dim));
                        }
                        if pinnable {
                            theme::menu_separator(ui, &p);
                            let pin_label = if pinned {
                                "Unpin from taskbar"
                            } else {
                                "Pin to taskbar"
                            };
                            if menu_row(ui, pin_label, MenuIcon::Pin, Some(pinned), None, accent) {
                                toggle_pin = true;
                            }
                        }
                    });
            });
        if toggle_pin {
            apps::toggle_pin_key(&self.pin_key);
            close_self(ctx);
            return;
        }
        if let Some((c, id)) = cmd {
            if let Some(list) = &self.list {
                match id {
                    Some(id) => {
                        list.send(id, c);
                        if matches!(c, WindowCmd::Unminimize) {
                            list.send(id, WindowCmd::Activate);
                        }
                    }
                    None => {
                        for w in &group {
                            list.send(w.id, c);
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            close_self(ctx);
        }
    }
}


// ---------------------------------------------------------------------------
// Taskbar options menu (right-click on empty taskbar)
// ---------------------------------------------------------------------------

struct TaskbarMenuApp {
    prefs: DesktopPrefs,
    list: Option<WindowList>,
    close: PopupClose,
}

impl eframe::App for TaskbarMenuApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] { [0.0, 0.0, 0.0, 0.0] }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.close.check(ctx) {
            close_self(ctx);
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(200));
        self.prefs = system::load_prefs();
        let pal = pal();
        let light = self.prefs.light();
        let left = self.prefs.taskbar_align == "left";
        let smooth = self.prefs.smooth();
        let search = self.prefs.search_visible;
        let pinned = apps::load_pin_keys();
        let mut action: Option<String> = None;

        egui::CentralPanel::default()
            .frame(menu_popup_frame())
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("taskbarmenu-scroll")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .show(ui, |ui| {
                        if menu_row(ui, "Task Manager", MenuIcon::TaskManager, None, None, self.prefs.accent) {
                            action = Some("taskmanager".into());
                        }
                        if menu_row(ui, "Taskbar settings", MenuIcon::Settings, None, None, self.prefs.accent) {
                            action = Some("settings".into());
                        }
                        theme::menu_separator(ui, &pal);

                        if menu_row(ui, "Search", MenuIcon::Search, None, Some(search), self.prefs.accent) {
                            action = Some(if search { "search_off" } else { "search_on" }.into());
                        }
                        if menu_row(ui, "Centered alignment", MenuIcon::AlignCenter, Some(!left), None, self.prefs.accent) {
                            action = Some("center".into());
                        }
                        if menu_row(ui, "Left alignment", MenuIcon::AlignLeft, Some(left), None, self.prefs.accent) {
                            action = Some("left".into());
                        }
                        theme::menu_separator(ui, &pal);

                        if menu_row(ui, "Light theme", MenuIcon::Sun, Some(light), None, self.prefs.accent) {
                            action = Some("light".into());
                        }
                        if menu_row(ui, "Dark theme", MenuIcon::Moon, Some(!light), None, self.prefs.accent) {
                            action = Some("dark".into());
                        }
                        if menu_row(ui, "Classic taskbar", MenuIcon::Classic, Some(!smooth), None, self.prefs.accent) {
                            action = Some("classic".into());
                        }
                        if menu_row(ui, "Smooth taskbar", MenuIcon::Smooth, Some(smooth), None, self.prefs.accent) {
                            action = Some("smooth".into());
                        }
                        theme::menu_separator(ui, &pal);

                        if menu_row(ui, "Show desktop", MenuIcon::Desktop, None, None, self.prefs.accent) {
                            action = Some("desktop".into());
                        }
                        theme::menu_separator(ui, &pal);

                        ui.add(egui::Label::new(RichText::new("Pin / unpin apps").size(11.0).color(pal.text_dim)));
                        ui.add_space(2.0);

                        for app in APPS {
                            let slug = apps::app_slug(app.id);
                            let is_pinned = pinned.iter().any(|k| k == slug);
                            if menu_row(ui, app.name, if is_pinned { MenuIcon::Unpin } else { MenuIcon::Pin }, Some(is_pinned), None, self.prefs.accent) {
                                action = Some(format!("pin:{slug}"));
                            }
                        }
                    });
            });

        if let Some(action) = action {
            match action.as_str() {
                "taskmanager" => {
                    apps::launch_external(AppId::Monitor);
                }
                "settings" => {
                    apps::launch_settings_page("--personalization");
                }
                "search_on" => {
                    system::set_setting("search_visible", "true");
                }
                "search_off" => {
                    system::set_setting("search_visible", "false");
                }
                "center" => {
                    system::set_setting("taskbar_align", "center");
                }
                "left" => {
                    system::set_setting("taskbar_align", "left");
                }
                "light" | "dark" => {
                    let mode = action.as_str();
                    system::set_setting("theme_mode", mode);
                    let scheme = if mode == "light" { "default" } else { "prefer-dark" };
                    let _ = Command::new("gsettings").args(["set", "org.gnome.desktop.interface", "color-scheme", scheme]).status();
                }
                "classic" => {
                    system::set_setting("taskbar_style", "classic");
                    system::set_setting("taskbar_style_migrated", "1");
                }
                "smooth" => {
                    system::set_setting("taskbar_style", "smooth");
                    system::set_setting("taskbar_style_migrated", "1");
                }
                "desktop" => {
                    if let Some(list) = &self.list {
                        let ids: Vec<u64> = list.list.lock().map(|g| g.iter().map(|w| w.id).collect()).unwrap_or_default();
                        for id in ids {
                            list.send(id, WindowCmd::Minimize);
                        }
                    }
                }
                other => {
                    if let Some(slug) = other.strip_prefix("pin:") {
                        apps::toggle_pin_key(slug);
                    }
                }
            }
            close_self(ctx);
        }
    }
}

// ---------------------------------------------------------------------------
// Task View (Win+Tab): overview of every open window, click to switch.
// Alt+Tab thumbnails come from labwc's windowSwitcher; this is the
// persistent overview. Cards show title, app and state (the foreign
// toplevel protocol does not provide window thumbnails).
// ---------------------------------------------------------------------------

/// Shell-owned windows that are not user applications.
const SHELL_APP_IDS: &[&str] = &[
    "infinity-desktop",
    "infinity-taskbar",
    "infinity-start",
    "infinity-quick",
    "infinity-network",
    "infinity-windowmenu",
    "infinity-windowpick",
    "infinity-taskview",
    "infinity-toast",
    "infinity-drives",
    "infinity-lock",
];

fn is_shell_window(w: &WindowInfo) -> bool {
    SHELL_APP_IDS.contains(&w.app_id.as_str())
}

struct TaskViewApp {
    list: Option<WindowList>,
    prefs: DesktopPrefs,
    close: PopupClose,
}

impl TaskViewApp {
    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        Self {
            list: WindowList::start(),
            prefs: system::load_prefs(),
            close: PopupClose::new(),
        }
    }
}

impl eframe::App for TaskViewApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.close.check(ctx) {
            close_self(ctx);
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(150));
        let mut wins: Vec<WindowInfo> = Vec::new();
        if let Some(list) = &self.list {
            if let Ok(guard) = list.list.lock() {
                wins = guard
                    .iter()
                    .filter(|w| !is_shell_window(w))
                    .cloned()
                    .collect();
            }
        }
        let mut cmd: Option<(u64, WindowCmd)> = None;
        let mut close_popup = false;
        let accent = self.prefs.accent;
        egui::CentralPanel::default()
            .frame(menu_popup_frame())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Task View").size(16.0).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_close_button(ui) {
                            close_popup = true;
                        }
                    });
                });
                ui.label(
                    RichText::new(format!(
                        "{} open windows · click a card to switch · Win+Tab",
                        wins.len()
                    ))
                    .size(11.0)
                    .color(pal().text_dim),
                );
                ui.add_space(6.0);
                if wins.is_empty() {
                    ui.label(
                        RichText::new("No open windows")
                            .size(12.0)
                            .color(pal().text_dim),
                    );
                }
                let list_h = (ui.available_height() - 4.0).max(120.0);
                egui::ScrollArea::vertical()
                    .id_salt("taskview-scroll")
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .show(ui, |ui| {
                        // Three cards per row.
                        for row in wins.chunks(3) {
                            ui.columns(3, |cols| {
                                for (i, w) in row.iter().enumerate() {
                                    let ui = &mut cols[i];
                                    egui::Frame::none()
                                        .fill(if w.activated {
                                            pal().acrylic
                                        } else {
                                            Color32::from_rgba_unmultiplied(
                                                pal().surface.r(),
                                                pal().surface.g(),
                                                pal().surface.b(),
                                                190,
                                            )
                                        })
                                        .rounding(Rounding::same(14.0))
                                        .inner_margin(Margin::same(12.0))
                                        .stroke(Stroke::new(
                                            if w.activated { 1.5 } else { 1.0 },
                                            if w.activated { accent } else { pal().border },
                                        ))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.set_min_height(104.0);
                                            ui.horizontal(|ui| {
                                                let (avatar_rect, _) = ui.allocate_exact_size(
                                                    egui::vec2(28.0, 28.0),
                                                    egui::Sense::hover(),
                                                );
                                                ui.painter().rect_filled(
                                                    avatar_rect,
                                                    Rounding::same(8.0),
                                                    Color32::from_rgba_unmultiplied(
                                                        accent.r(),
                                                        accent.g(),
                                                        accent.b(),
                                                        200,
                                                    ),
                                                );
                                                let initial: String = if !w.app_id.is_empty() {
                                                    w.app_id
                                                        .chars()
                                                        .next()
                                                        .unwrap()
                                                        .to_uppercase()
                                                        .collect()
                                                } else if !w.title.is_empty() {
                                                    w.title
                                                        .chars()
                                                        .next()
                                                        .unwrap()
                                                        .to_uppercase()
                                                        .collect()
                                                } else {
                                                    "?".to_string()
                                                };
                                                ui.painter().text(
                                                    avatar_rect.center(),
                                                    Align2::CENTER_CENTER,
                                                    initial,
                                                    FontId::proportional(13.0),
                                                    Color32::WHITE,
                                                );
                                                let label: String =
                                                    if w.title.chars().count() > 26 {
                                                        let mut t: String =
                                                            w.title.chars().take(25).collect();
                                                        t.push('…');
                                                        t
                                                    } else {
                                                        w.title.clone()
                                                    };
                                                ui.label(RichText::new(label).size(13.0).strong());
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        if icon_close_button(ui) {
                                                            cmd = Some((w.id, WindowCmd::Close));
                                                        }
                                                    },
                                                );
                                            });
                                            ui.label(
                                                RichText::new(&w.app_id)
                                                    .size(11.0)
                                                    .color(pal().text_dim),
                                            );
                                            ui.add_space(6.0);
                                            ui.horizontal(|ui| {
                                                if w.activated {
                                                    egui::Frame::none()
                                                        .fill(Color32::from_rgba_unmultiplied(
                                                            accent.r(),
                                                            accent.g(),
                                                            accent.b(),
                                                            36,
                                                        ))
                                                        .rounding(Rounding::same(8.0))
                                                        .inner_margin(Margin::symmetric(7.0, 2.0))
                                                        .show(ui, |ui| {
                                                            ui.label(
                                                                RichText::new("Focused")
                                                                    .size(10.5)
                                                                    .color(accent),
                                                            );
                                                        });
                                                }
                                                if w.minimized {
                                                    egui::Frame::none()
                                                        .fill(Color32::from_rgba_unmultiplied(
                                                            pal().hover.r(),
                                                            pal().hover.g(),
                                                            pal().hover.b(),
                                                            120,
                                                        ))
                                                        .rounding(Rounding::same(8.0))
                                                        .inner_margin(Margin::symmetric(7.0, 2.0))
                                                        .show(ui, |ui| {
                                                            ui.label(
                                                                RichText::new("Minimized")
                                                                    .size(10.5)
                                                                    .color(pal().text_dim),
                                                            );
                                                        });
                                                }
                                                if w.maximized {
                                                    egui::Frame::none()
                                                        .fill(Color32::from_rgba_unmultiplied(
                                                            pal().hover.r(),
                                                            pal().hover.g(),
                                                            pal().hover.b(),
                                                            120,
                                                        ))
                                                        .rounding(Rounding::same(8.0))
                                                        .inner_margin(Margin::symmetric(7.0, 2.0))
                                                        .show(ui, |ui| {
                                                            ui.label(
                                                                RichText::new("Maximized")
                                                                    .size(10.5)
                                                                    .color(pal().text_dim),
                                                            );
                                                        });
                                                }
                                            });
                                            ui.add_space(6.0);
                                            if ui
                                                .add_sized(
                                                    [ui.available_width(), 26.0],
                                                    egui::Button::new(
                                                        RichText::new("Switch").size(12.0),
                                                    )
                                                    .rounding(Rounding::same(6.0)),
                                                )
                                                .clicked()
                                            {
                                                cmd = Some((w.id, WindowCmd::Activate));
                                            }
                                        });
                                }
                            });
                            ui.add_space(8.0);
                        }
                    });
            });
        if let Some((id, c)) = cmd {
            if let Some(list) = &self.list {
                if matches!(c, WindowCmd::Activate) {
                    list.send(id, WindowCmd::Unminimize);
                }
                list.send(id, c);
                std::thread::sleep(Duration::from_millis(80));
            }
            if !matches!(c, WindowCmd::Close) {
                close_self(ctx);
            }
        }
        if close_popup {
            close_self(ctx);
        }
    }
}

/// Show desktop (Win+D / taskbar edge): minimize every app window, or
/// restore the windows the previous show-desktop minimized. labwc 0.9.3
/// has no ToggleShowDesktop action, so this uses the foreign toplevel
/// protocol. Saved windows are matched by app_id + title because
/// protocol ids differ between connections.
fn show_desktop_toggle() {
    let Some(list) = WindowList::start() else {
        return;
    };
    // Let the window list populate.
    std::thread::sleep(Duration::from_millis(600));
    let wins: Vec<WindowInfo> = match list.list.lock() {
        Ok(guard) => guard
            .iter()
            .filter(|w| !is_shell_window(w))
            .cloned()
            .collect(),
        Err(_) => return,
    };
    let home = std::env::var("HOME").unwrap_or_default();
    let state = std::path::PathBuf::from(&home).join(".cache/infinity-os/show-desktop.txt");
    let visible: Vec<&WindowInfo> = wins.iter().filter(|w| !w.minimized).collect();
    if !visible.is_empty() {
        if let Some(parent) = state.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut saved = String::new();
        for w in &visible {
            saved.push_str(&format!("{}\t{}\n", w.app_id, w.title));
            list.send(w.id, WindowCmd::Minimize);
        }
        let _ = fs::write(&state, saved);
    } else {
        let saved: Vec<(String, String)> = fs::read_to_string(&state)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let mut parts = l.splitn(2, '\t');
                Some((parts.next()?.to_string(), parts.next()?.to_string()))
            })
            .collect();
        let mut last: Option<u64> = None;
        for w in wins.iter().filter(|w| w.minimized) {
            if saved.is_empty()
                || saved
                    .iter()
                    .any(|(app, title)| app == &w.app_id && title == &w.title)
            {
                list.send(w.id, WindowCmd::Unminimize);
                last = Some(w.id);
            }
        }
        if let Some(id) = last {
            list.send(id, WindowCmd::Activate);
        }
        let _ = fs::remove_file(&state);
    }
    // Let the commands flush before this one-shot process exits.
    std::thread::sleep(Duration::from_millis(250));
}

// ---------------------------------------------------------------------------
// Window picker: all windows of one taskbar group
// ---------------------------------------------------------------------------

struct WindowPickApp {
    list: Option<WindowList>,
    key: String,
    title: String,
    desktops: Vec<DesktopApp>,
    prefs: DesktopPrefs,
    close: PopupClose,
}

impl WindowPickApp {
    fn new(_cc: &eframe::CreationContext<'_>, key: String) -> Self {
        let desktops = apps::scan_desktop_apps();
        let title = if let Some(id) = apps::app_from_slug_any(&key) {
            app_entry(id).name.to_string()
        } else if let Some(id) = key.strip_prefix("desktop:") {
            desktops
                .iter()
                .find(|d| d.id == id)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| id.to_string())
        } else if let Some(rest) = key.strip_prefix("win:") {
            rest.strip_prefix("title:").unwrap_or(rest).to_string()
        } else {
            "Windows".to_string()
        };
        Self {
            list: WindowList::start(),
            key,
            title,
            desktops,
            prefs: system::load_prefs(),
            close: PopupClose::new(),
        }
    }
}

impl eframe::App for WindowPickApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] { [0.0, 0.0, 0.0, 0.0] }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.close.check(ctx) {
            close_self(ctx);
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(150));
        let mut wins: Vec<WindowInfo> = Vec::new();
        if let Some(list) = &self.list {
            if let Ok(guard) = list.list.lock() {
                wins = guard
                    .iter()
                    .filter(|w| apps::key_matches_window(&self.key, w, &self.desktops))
                    .cloned()
                    .collect();
            }
        }
        let mut cmd: Option<(u64, WindowCmd)> = None;
        let mut close_popup = false;
        let accent = self.prefs.accent;
        let title = self.title.clone();
        egui::CentralPanel::default()
            .frame(menu_popup_frame())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&title).size(15.0).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_close_button(ui) {
                            close_popup = true;
                        }
                    });
                });
                ui.label(
                    RichText::new(format!(
                        "{} open windows · click to switch",
                        wins.len()
                    ))
                    .size(11.0)
                    .color(pal().text_dim),
                );
                ui.add_space(4.0);
                let list_h = (ui.available_height() - 4.0).max(120.0);
                egui::ScrollArea::vertical()
                    .id_salt("windowpick-scroll")
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .show(ui, |ui| {
                        if wins.is_empty() {
                            ui.label(
                                RichText::new("No open windows")
                                    .size(12.0)
                                    .color(pal().text_dim),
                            );
                        }
                        for w in &wins {
                            egui::Frame::none()
                                .fill(if w.activated {
                                    pal().elevated
                                } else {
                                    pal().surface
                                })
                                .rounding(Rounding::same(8.0))
                                .inner_margin(Margin::same(6.0))
                                .stroke(Stroke::new(
                                    1.0,
                                    if w.activated { accent } else { pal().border },
                                ))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let label: String = if w.title.chars().count() > 30 {
                                            let mut t: String =
                                                w.title.chars().take(29).collect();
                                            t.push('…');
                                            t
                                        } else {
                                            w.title.clone()
                                        };
                                        let btn = ui.add_sized(
                                            [ui.available_width() - 32.0, 26.0],
                                            egui::Button::new(
                                                RichText::new(label).size(12.5),
                                            )
                                            .fill(Color32::TRANSPARENT)
                                            .rounding(Rounding::same(6.0)),
                                        );
                                        if btn.clicked() {
                                            cmd = Some((w.id, WindowCmd::Activate));
                                        }
                                        if btn.hovered() {
                                            btn.clone().on_hover_text(format!(
                                                "{}  ({})",
                                                w.title, w.app_id
                                            ));
                                        }
                                        btn.context_menu(|ui| {
                                            if menu_row(ui, "Switch to window", MenuIcon::Switch, None, None, accent) {
                                                cmd = Some((w.id, WindowCmd::Activate));
                                                ui.close_menu();
                                            }
                                            if menu_row(ui, "Minimize", MenuIcon::Minimize, None, None, accent) {
                                                cmd = Some((w.id, WindowCmd::Minimize));
                                                ui.close_menu();
                                            }
                                            if menu_row(
                                                ui,
                                                if w.maximized { "Restore size" } else { "Maximize" },
                                                if w.maximized { MenuIcon::Restore } else { MenuIcon::Maximize },
                                                None,
                                                None,
                                                accent,
                                            ) {
                                                cmd = Some((
                                                    w.id,
                                                    if w.maximized {
                                                        WindowCmd::Unmaximize
                                                    } else {
                                                        WindowCmd::Maximize
                                                    },
                                                ));
                                                ui.close_menu();
                                            }
                                            theme::menu_separator(ui, &pal());
                                            if menu_row(ui, "Close", MenuIcon::Close, None, None, accent) {
                                                cmd = Some((w.id, WindowCmd::Close));
                                                ui.close_menu();
                                            }
                                        });
                                        if icon_close_button(ui) {
                                            cmd = Some((w.id, WindowCmd::Close));
                                        }
                                    });
                                });
                            ui.add_space(5.0);
                        }
                    });
            });
        if let Some((id, c)) = cmd {
            if let Some(list) = &self.list {
                list.send(id, c);
                std::thread::sleep(Duration::from_millis(80));
            }
            // Closing one window keeps the picker open; switching closes it.
            if !matches!(c, WindowCmd::Close) {
                close_self(ctx);
            }
        }
        if close_popup {
            close_self(ctx);
        }
    }
}

// ---------------------------------------------------------------------------
// Toast
// ---------------------------------------------------------------------------

struct ToastApp {
    msg: String,
    born: Instant,
    accent: Color32,
}

impl eframe::App for ToastApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] { [0.0, 0.0, 0.0, 0.0] }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.born.elapsed() > Duration::from_secs(4)
            || ctx.input(|i| i.key_pressed(egui::Key::Escape))
        {
            close_self(ctx);
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(120));
        let p = pal();
        let border_col = if p.light {
            Color32::from_black_alpha(48)
        } else {
            Color32::from_white_alpha(64)
        };
        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(p.acrylic)
                    .rounding(Rounding::same(18.0))
                    .stroke(Stroke::new(1.0, border_col))
                    .shadow(egui::Shadow {
                        offset: egui::Vec2::new(0.0, 8.0),
                        blur: 24.0,
                        spread: 0.0,
                        color: Color32::from_black_alpha(110),
                    })
                    .inner_margin(egui::Margin::symmetric(16.0, 10.0)),
            )
            .show(ctx, |ui| {
                ui.centered_and_justified(|ui| {
                    ui.horizontal(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(egui::Vec2::splat(8.0), egui::Sense::hover());
                        ui.painter().circle_filled(rect.center(), 4.0, self.accent);
                        ui.label(RichText::new(&self.msg).size(12.5).color(p.text));
                    });
                });
            });
    }
}

// ---------------------------------------------------------------------------
// This PC: disks and partitions
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct DriveInfo {
    kname: String,
    name: String,
    size: String,
    fstype: String,
    label: String,
    mountpoint: String,
    model: String,
    used_bytes: u64,
    total_bytes: u64,
}

fn drive_usage(mountpoint: &str) -> (u64, u64) {
    if mountpoint.is_empty() { return (0, 0); }
    let Ok(out) = Command::new("df").args(["-P", "-B1", mountpoint]).output() else { return (0,0) };
    let text = String::from_utf8_lossy(&out.stdout);
    if let Some(line) = text.lines().nth(1) {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() >= 3 {
            return (f[2].parse().unwrap_or(0), f[1].parse().unwrap_or(0));
        }
    }
    (0, 0)
}

fn fmt_bytes(n: u64) -> String {
    const U: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64; let mut i = 0;
    while v >= 1024.0 && i < 4 { v /= 1024.0; i += 1; }
    format!("{v:.1} {}", U[i])
}

fn parse_lsblk_line(line: &str) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i] == b' ' {
            i += 1;
        }
        let key_start = i;
        while i < bytes.len() && bytes[i] != b'=' {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key = line[key_start..i].to_string();
        i += 1;
        if i >= bytes.len() || bytes[i] != b'"' {
            continue;
        }
        i += 1;
        let mut value_bytes: Vec<u8> = Vec::new();
        while i < bytes.len() && bytes[i] != b'"' {
            if bytes[i] == b'\\' && i + 1 < bytes.len() {
                i += 1;
                match bytes[i] {
                    b'n' => value_bytes.push(b'\n'),
                    b't' => value_bytes.push(b'\t'),
                    other => value_bytes.push(other),
                }
            } else {
                value_bytes.push(bytes[i]);
            }
            i += 1;
        }
        i += 1;
        map.insert(key, String::from_utf8_lossy(&value_bytes).into_owned());
    }
    map
}

fn load_drives() -> Vec<DriveInfo> {
    let output = Command::new("lsblk")
        .args([
            "-P",
            "-o",
            "KNAME,NAME,TYPE,SIZE,FSTYPE,LABEL,MOUNTPOINT,MODEL",
        ])
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let mut drives = Vec::new();
    for line in text.lines() {
        let map = parse_lsblk_line(line);
        let kname = map.get("KNAME").cloned().unwrap_or_default();
        let kind = map.get("TYPE").cloned().unwrap_or_default();
        let fstype = map.get("FSTYPE").cloned().unwrap_or_default();
        let mountpoint = map.get("MOUNTPOINT").cloned().unwrap_or_default();
        if kname.is_empty() || kname.starts_with("loop") || kname.starts_with("zram") {
            continue;
        }
        if kname.starts_with("sr") || kname.starts_with("ram") {
            continue;
        }
        // Partitions are listed even when the filesystem is not recognised yet
        // (lsblk/udev can report an empty FSTYPE for a fresh USB or NTFS/exFAT
        // partition), so the user gets a clear error from udisksctl instead of
        // a silent "not found". Whole disks need a filesystem (superfloppy).
        if !(kind == "part" || (kind == "disk" && !fstype.is_empty())) {
            continue;
        }
        if matches!(
            fstype.as_str(),
            "squashfs"
                | "iso9660"
                | "udf"
                | "crypto_LUKS"
                | "swap"
                | "LVM2_member"
                | "linux_raid_member"
        ) {
            continue;
        }
        // udisks2 mounts removable media at /run/media/$USER/<label>; only
        // drop non-media /run paths. Root is kept as the System drive.
        if mountpoint.starts_with("/mnt/live")
            || (mountpoint.starts_with("/run") && !mountpoint.starts_with("/run/media/"))
            || mountpoint.starts_with("/sys")
            || mountpoint.starts_with("/proc")
        {
            continue;
        }
        let (used_bytes, total_bytes) = drive_usage(&mountpoint);
        drives.push(DriveInfo {
            used_bytes,
            total_bytes,
            kname,
            name: map.get("NAME").cloned().unwrap_or_default(),
            size: map.get("SIZE").cloned().unwrap_or_default(),
            fstype,
            label: map.get("LABEL").cloned().unwrap_or_default(),
            mountpoint,
            model: map.get("MODEL").cloned().unwrap_or_default().trim().to_string(),
        });
    }
    drives
}

/// Turn `udisksctl` stderr into a short, clear message for common failures.
fn udisks_error_message(action: &str, stderr: &str, stdout: &str) -> String {
    let raw = if stderr.trim().is_empty() {
        stdout.trim()
    } else {
        stderr.trim()
    };
    let low = raw.to_lowercase();
    if low.contains("busy") {
        return "The drive is busy. Close files and windows that use it, then try again."
            .to_string();
    }
    if low.contains("not authorized")
        || low.contains("permission denied")
        || low.contains("authentication")
    {
        return "Permission denied. The disk needs authorization (polkit) to mount."
            .to_string();
    }
    if low.contains("hibernat") || low.contains("fast startup") || low.contains("unsafe state") || low.contains("windows is hibernated") {
        return "This NTFS volume is in a Windows hibernation/fast-startup state. Shut Windows down fully (not hibernate), then try again.".to_string();
    }
    if low.contains("unknown filesystem")
        || low.contains("unsupported")
        || low.contains("not supported")
        || (low.contains("exfat") && low.contains("not"))
        || (low.contains("ntfs") && low.contains("not"))
    {
        return "Unsupported filesystem. NTFS needs ntfs-3g and exFAT needs exfatprogs."
            .to_string();
    }
    if low.contains("no such device") || low.contains("not found") {
        return "The partition is no longer connected. Press Refresh and try again.".to_string();
    }
    let first = raw.lines().next().unwrap_or("").trim();
    if first.is_empty() {
        format!("udisksctl {action} failed")
    } else {
        first.to_string()
    }
}

struct DrivesApp {
    drives: Vec<DriveInfo>,
    rx: Option<Receiver<Vec<DriveInfo>>>,
    action_rx: Option<Receiver<Result<String, String>>>,
    pending_open: bool,
    last_action: &'static str,
    message: Option<String>,
    close: PopupClose,
}

impl DrivesApp {
    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(load_drives());
        });
        Self {
            drives: Vec::new(),
            rx: Some(rx),
            action_rx: None,
            pending_open: false,
            last_action: "mount",
            message: None,
            close: PopupClose::new(),
        }
    }

    fn refresh(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(load_drives());
        });
        self.rx = Some(rx);
    }

    fn run_udisks(&mut self, action: &'static str, kname: &str, open_after: bool) {
        let device = if kname.starts_with("/dev/") {
            kname.to_string()
        } else {
            format!("/dev/{kname}")
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let attempt = || -> (Result<String, String>, String) {
                let output = Command::new("timeout")
                    .args(["25", "udisksctl", action, "-b", &device])
                    .env("LC_ALL", "C")
                    .output();
                match output {
                    Ok(out) => {
                        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                        let raw_combined = format!("{} {}", stdout, stderr);
                        if out.status.success() {
                            if action == "mount" {
                                let mountpoint = stdout
                                    .rsplit(" at ")
                                    .nth(1)
                                    .map(|s| s.trim_end_matches('.').to_string())
                                    .unwrap_or_default();
                                (Ok(mountpoint), raw_combined)
                            } else {
                                (Ok(String::new()), raw_combined)
                            }
                        } else if out.status.code() == Some(124) {
                            (Err("The drive did not respond in time. Try again.".to_string()), raw_combined)
                        } else {
                            (Err(udisks_error_message(action, &stderr, &stdout)), raw_combined)
                        }
                    }
                    Err(e) => (Err(format!("cannot run udisksctl: {e}")), String::new()),
                }
            };

            let mut result = attempt();

            // One retry for transient D-Bus/service errors.
            // Treat "already mounted" as success for mount action.
            if result.0.is_err() {
                let raw = &result.1;
                let raw_lower = raw.to_lowercase();
                let is_already_mounted = action == "mount"
                    && (raw_lower.contains("already mounted"));
                if is_already_mounted {
                    // Parse mountpoint from raw stdout (case-sensitive path).
                    let mountpoint = raw
                        .rsplit(" at ")
                        .nth(1)
                        .map(|s| s.trim_end_matches('.').to_string())
                        .unwrap_or_default();
                    result = (Ok(mountpoint), raw.clone());
                } else {
                    let is_transient = raw_lower.contains("not authorized")
                        || raw_lower.contains("permission denied")
                        || raw_lower.contains("service unknown")
                        || raw_lower.contains("name is not activatable")
                        || raw_lower.contains("timed out")
                        || raw_lower.contains("authentication");
                    if is_transient {
                        std::thread::sleep(std::time::Duration::from_secs(2));
                        result = attempt();
                    }
                }
            }

            let _ = tx.send(result.0);
        });
        self.action_rx = Some(rx);
        self.pending_open = open_after;
        self.last_action = action;
        self.message = Some(if action == "mount" {
            "Mounting…".to_string()
        } else {
            "Unmounting…".to_string()
        });
    }
}

impl eframe::App for DrivesApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] { [0.0, 0.0, 0.0, 0.0] }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.close.check(ctx) {
            close_self(ctx);
            return;
        }
        if let Some(rx) = &self.rx {
            if let Ok(list) = rx.try_recv() {
                self.drives = list;
                self.rx = None;
            }
        }
        if let Some(rx) = &self.action_rx {
            if let Ok(result) = rx.try_recv() {
                self.action_rx = None;
                match result {
                    Ok(mountpoint) => {
                        if self.last_action == "mount" && self.pending_open && !mountpoint.is_empty() {
                            apps::launch_files(&mountpoint);
                            close_self(ctx);
                            return;
                        }
                        self.message = Some(match (self.last_action, mountpoint.is_empty()) {
                            ("mount", false) => format!("Mounted at {mountpoint}"),
                            ("mount", true) => "Mounted".to_string(),
                            _ => "Unmounted".to_string(),
                        });
                        self.refresh();
                    }
                    Err(err) => {
                        self.message = Some(err);
                        self.refresh();
                    }
                }
                self.pending_open = false;
            }
        }
        ctx.request_repaint_after(Duration::from_millis(200));

        let mut mount: Option<(String, bool)> = None;
        let mut unmount: Option<String> = None;
        let mut open: Option<String> = None;
        let mut refresh = false;
        let mut close = false;

        egui::CentralPanel::default()
            .frame(menu_popup_frame())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("This PC").size(16.0).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_close_button(ui) {
                            close = true;
                        }
                    });
                });
                ui.label(
                    RichText::new("Disks and partitions on this computer")
                        .size(11.5)
                        .color(pal().text_dim),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Home folder").clicked() {
                        open = Some(system::home_dir());
                    }
                    if ui.button("Refresh").clicked() {
                        refresh = true;
                    }
                });
                if let Some(msg) = &self.message {
                    ui.label(RichText::new(msg).size(11.5).color(pal().text_dim));
                }
                ui.separator();
                let list_h = (ui.available_height() - 4.0).max(140.0);
                egui::ScrollArea::vertical()
                    .id_salt("drives-scroll")
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .show(ui, |ui| {
                        if self.drives.is_empty() {
                            ui.add_space(10.0);
                            ui.label(
                                RichText::new(if self.rx.is_some() {
                                    "Looking for disks…"
                                } else {
                                    "No other disks were found."
                                })
                                .color(pal().text_dim)
                                .size(12.0),
                            );
                        }
                        let busy = self.action_rx.is_some();
                        for d in &self.drives {
                            let title = if !d.label.is_empty() {
                                d.label.clone()
                            } else if !d.model.is_empty() {
                                d.model.clone()
                            } else {
                                d.name.clone()
                            };
                            egui::Frame::none()
                                .fill(pal().surface)
                                .rounding(Rounding::same(8.0))
                                .inner_margin(Margin::same(10.0))
                                .stroke(Stroke::new(1.0, pal().border))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(&title).strong().size(13.0));
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(&d.size)
                                                        .size(11.5)
                                                        .color(pal().text_dim),
                                                );
                                            },
                                        );
                                    });
                                    ui.label(
                                        RichText::new(format!(
                                            "/dev/{}  ·  {}",
                                            d.kname.trim_start_matches("/dev/"),
                                            if d.fstype.is_empty() {
                                                "unknown filesystem"
                                            } else {
                                                d.fstype.as_str()
                                            }
                                        ))
                                        .size(11.0)
                                        .color(pal().text_dim),
                                    );
                                    let mounted = !d.mountpoint.is_empty();
                                    ui.label(
                                        RichText::new(if mounted {
                                            format!("Mounted at {}", d.mountpoint)
                                        } else {
                                            "Not mounted".to_string()
                                        })
                                        .size(11.5)
                                        .color(if mounted {
                                            theme::ACCENT_CYAN
                                        } else {
                                            pal().text_dim
                                        }),
                                    );
                                    if d.total_bytes > 0 {
                                        let frac = d.used_bytes as f32 / d.total_bytes as f32;
                                        ui.add(egui::ProgressBar::new(frac.clamp(0.0, 1.0)).desired_height(8.0));
                                        ui.label(RichText::new(format!("{} free of {}", fmt_bytes(d.total_bytes.saturating_sub(d.used_bytes)), fmt_bytes(d.total_bytes))).size(11.0).color(pal().text_dim));
                                    }
                                    ui.horizontal(|ui| {
                                        if mounted {
                                            if ui.button("Open").clicked() {
                                                open = Some(d.mountpoint.clone());
                                            }
                                            if d.mountpoint != "/"
                                                && ui
                                                .add_enabled(!busy, egui::Button::new("Unmount"))
                                                .clicked()
                                            {
                                                unmount = Some(d.kname.clone());
                                            }
                                        } else {
                                            if ui
                                                .add_enabled(!busy, egui::Button::new("Mount"))
                                                .clicked()
                                            {
                                                mount = Some((d.kname.clone(), false));
                                            }
                                            if ui
                                                .add_enabled(
                                                    !busy,
                                                    egui::Button::new("Mount & Open"),
                                                )
                                                .clicked()
                                            {
                                                mount = Some((d.kname.clone(), true));
                                            }
                                        }
                                    });
                                });
                            ui.add_space(6.0);
                        }
                    });
            });

        if close {
            close_self(ctx);
        }
        if refresh {
            self.message = None;
            self.refresh();
        }
        if let Some(path) = open {
            apps::launch_files(&path);
            close_self(ctx);
        }
        if let Some(kname) = unmount {
            if self.action_rx.is_none() {
                self.run_udisks("unmount", &kname, false);
            }
        }
        if let Some((kname, open_after)) = mount {
            if self.action_rx.is_none() {
                self.run_udisks("mount", &kname, open_after);
            }
        }
    }
}

// ---------------------------------------------------------------------------

fn main() -> eframe::Result<()> {
    init_env();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().map(String::as_str).unwrap_or("");
    match mode {
        "" => {
            mark_taskbar();
            let res = run_window(
                "Infinity Taskbar",
                "infinity-taskbar",
                [1366.0, TASKBAR_H],
                None,
                TaskbarApp::new,
            );
            eprintln!("infinity-panel: taskbar exited: {res:?}");
            res
        }
        "--start" => {
            // Always the expanded size; the card inside is drawn smaller
            // when collapsed (see StartApp::update).
            let size = [760.0, 640.0];
            run_window(
                "Start",
                "infinity-start",
                size,
                Some("start"),
                StartApp::new,
            )
        },
        // Windows / Super key tap and W-space: open the Start menu, or close
        // it when it is already open.
        "--toggle-start" => {
            apps::toggle_popup("start", &["--start"]);
            Ok(())
        }
        "--quick" => run_window(
            "Quick settings",
            "infinity-quick",
            [344.0, 570.0],
            Some("quick"),
            QuickApp::new,
        ),
        "--tray" => run_window(
            "Hidden icons",
            "infinity-tray",
            [344.0, 570.0],
            Some("tray"),
            TrayApp::new,
        ),
        "--network" => run_window(
            "Network & Wi-Fi",
            "infinity-network",
            [356.0, 560.0],
            Some("network"),
            NetworkApp::new,
        ),
        "--windowmenu" => {
            let app_id = args.get(1).cloned().unwrap_or_default();
            let title = args.get(2).cloned().unwrap_or_default();
            let pin_key = args.get(3).cloned().unwrap_or_default();
            let app_name = args.get(4).cloned().unwrap_or_default();
            run_window(
                "Window",
                "infinity-windowmenu",
                [288.0, 520.0],
                Some("windowmenu"),
                move |cc| WindowMenuApp::new(cc, app_id, title, pin_key, app_name),
            )
        }
        "--taskbarmenu" => run_window(
            "Taskbar",
            "infinity-windowmenu",
            [288.0, 520.0],
            Some("windowmenu"),
            |_cc| TaskbarMenuApp {
                prefs: system::load_prefs(),
                list: WindowList::start(),
                close: PopupClose::new(),
            },
        ),
        "--windowpick" => {
            let key = args.get(1).cloned().unwrap_or_default();
            run_window(
                "Windows",
                "infinity-windowpick",
                [360.0, 340.0],
                Some("windowpick"),
                move |cc| WindowPickApp::new(cc, key),
            )
        }
        "--taskview" => run_window(
            "Task View",
            "infinity-taskview",
            [760.0, 520.0],
            Some("taskview"),
            TaskViewApp::new,
        ),
        // Win+Tab: open Task View, or close it when already open.
        "--toggle-taskview" => {
            apps::toggle_popup("taskview", &["--taskview"]);
            Ok(())
        }
        // Win+D: minimize all app windows / restore them.
        "--show-desktop" => {
            show_desktop_toggle();
            Ok(())
        }
        "--toast" => {
            let msg = args.get(1..).map(|a| a.join(" ")).unwrap_or_default();
            let prefs = system::load_prefs();
            let accent = prefs.accent;
            run_window(
                "Infinity",
                "infinity-toast",
                [360.0, 54.0],
                None,
                move |_cc| ToastApp {
                    msg,
                    born: Instant::now(),
                    accent,
                },
            )
        }
        "--drives" => run_window(
            "This PC",
            "infinity-drives",
            [440.0, 460.0],
            Some("drives"),
            DrivesApp::new,
        ),
        other => {
            eprintln!("infinity-panel: unknown option {other}");
            Ok(())
        }
    }
}
