// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Infinity OS Contributors
//! Infinity Terminal: an integrated, tabbed terminal emulator.
//!
//! Built on `egui_term` (egui 0.29) with a custom Windows 11 style window
//! frame, pill tabs and toolbar. Each tab owns a real PTY running the user's
//! login shell with `TERM=xterm-256color`. Truecolor (COLORTERM), OSC 52 clipboard and OSC 133 shell integration are supported for AI-agent/CLI tools.
#![allow(float_literal_f32_fallback)]

use std::env;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Rounding, Stroke, Vec2,
};
use egui_term::{
    BackendCommand, BackendSettings, ColorPalette, FontSettings, PtyEvent, TerminalBackend,
    TerminalFont, TerminalTheme, TerminalView,
};

use crate::theme;

const HEADER_H: f32 = 38.0;
const SETTINGS_PANEL_W: f32 = 300.0;
const TOOLBAR_H: f32 = 44.0;

const DEFAULT_FONT_SIZE: f32 = 14.0;
const DEFAULT_FG: &str = "#4DFF7C";
const DEFAULT_BG: &str = "#05120A";

const TEXT_COLORS: [(&str, &str); 4] = [
    ("Green", "#4DFF7C"),
    ("Red", "#FF6B6B"),
    ("White", "#E8F0EA"),
    ("Cyan", "#63E2FF"),
];

const BG_COLORS: [(&str, &str); 4] = [
    ("Forest", "#05120A"),
    ("Black", "#0B0B0D"),
    ("Navy", "#0B1220"),
    ("Plum", "#140B1E"),
];

/// Terminal look persisted in `settings.conf` (`terminal_font_size`,
/// `terminal_fg`, `terminal_bg`).
#[derive(Clone)]
struct TerminalPrefs {
    font_size: f32,
    fg: String,
    bg: String,
}

impl Default for TerminalPrefs {
    fn default() -> Self {
        Self {
            font_size: DEFAULT_FONT_SIZE,
            fg: DEFAULT_FG.to_string(),
            bg: DEFAULT_BG.to_string(),
        }
    }
}

fn parse_hex_color(text: &str) -> Option<Color32> {
    let hex = text.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

/// Clean an OSC window title into a short tab label, or None to keep the current one.
fn sanitize_tab_title(raw: &str) -> Option<String> {
    let mut cleaned = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                while let Some(&n) = chars.peek() {
                    chars.next();
                    if ('@'..='~').contains(&n) {
                        break;
                    }
                }
            } else if chars.peek() == Some(&']') {
                chars.next();
                while let Some(n) = chars.next() {
                    if n == '\x07' {
                        break;
                    }
                    if n == '\x1b' && chars.peek() == Some(&'\\') {
                        chars.next();
                        break;
                    }
                }
            }
            continue;
        }
        if c.is_control() {
            cleaned.push(' ');
        } else {
            cleaned.push(c);
        }
    }

    let collapsed: String = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed.trim();
    if trimmed.is_empty() {
        return None;
    }

    let candidate = if let Some(at_pos) = trimmed.find('@') {
        if let Some(rel_colon) = trimmed[at_pos..].find(':') {
            trimmed[at_pos + rel_colon + 1..].trim()
        } else {
            trimmed
        }
    } else {
        trimmed
    };

    let candidate = if candidate == "/" {
        "Terminal"
    } else if candidate == "~" {
        "~"
    } else if candidate.starts_with("~/") || candidate.starts_with('/') {
        let stripped_trailing = candidate.trim_end_matches('/');
        if stripped_trailing.is_empty() {
            "Terminal"
        } else if candidate.starts_with("~/") && !stripped_trailing[2..].contains('/') {
            let sub = stripped_trailing[2..].trim();
            if sub.is_empty() { "~" } else { sub }
        } else {
            stripped_trailing
                .rsplit('/')
                .next()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Terminal")
        }
    } else {
        candidate
    };

    let stripped = candidate
        .trim_start_matches(|c: char| !c.is_alphanumeric() && c != '~')
        .trim();
    let final_str = if stripped.starts_with('~') {
        stripped
    } else {
        stripped.trim_start_matches(|c: char| !c.is_alphanumeric()).trim()
    };

    let alnum_count = final_str.chars().filter(|c| c.is_alphanumeric()).count();
    if alnum_count < 2 {
        return None;
    }

    let capped: String = final_str.chars().take(28).collect();
    if capped.is_empty() {
        None
    } else {
        Some(capped)
    }
}

/// Whether the terminal should use a light theme
fn terminal_light() -> bool { match crate::system::setting_value("theme_terminal").as_deref() { Some("light")=>true, Some("dark")=>false, _=>crate::system::setting_value("theme_mode").as_deref()==Some("light") } }

fn load_terminal_prefs() -> TerminalPrefs {
    let mut prefs = TerminalPrefs::default();
    if let Ok(text) = fs::read_to_string(crate::system::config_file()) {
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim() {
                "terminal_font_size" => {
                    if let Ok(size) = value.parse::<f32>() {
                        prefs.font_size = size.clamp(9.0, 32.0);
                    }
                }
                "terminal_fg" if parse_hex_color(value).is_some() => {
                    prefs.fg = value.to_string();
                }
                "terminal_bg" if parse_hex_color(value).is_some() => {
                    prefs.bg = value.to_string();
                }
                _ => {}
            }
        }
    }
    prefs
}

fn save_terminal_prefs(prefs: &TerminalPrefs) {
    let path = crate::system::config_file();
    let existing = fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = existing
        .lines()
        .filter(|line| {
            let key = line.split_once('=').map(|(k, _)| k.trim()).unwrap_or("");
            !matches!(key, "terminal_font_size" | "terminal_fg" | "terminal_bg")
        })
        .map(str::to_string)
        .collect();
    lines.push(format!("terminal_font_size={:.0}", prefs.font_size));
    lines.push(format!("terminal_fg={}", prefs.fg));
    lines.push(format!("terminal_bg={}", prefs.bg));
    let mut out = lines.join("\n");
    out.push('\n');
    if let Some(parent) = Path::new(&path).parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = format!("{path}.tmp");
    if fs::write(&tmp, out).is_ok() {
        let _ = fs::rename(&tmp, &path);
    }
    crate::log(&format!(
        "terminal settings saved: font={:.0} fg={} bg={}",
        prefs.font_size, prefs.fg, prefs.bg
    ));
}

struct Tab {
    id: u64,
    title: String,
    backend: Option<TerminalBackend>,
}

pub struct InfinityTerminal {
    open: bool,
    minimized: bool,
    maximized: bool,
    /// True when the terminal is its own Wayland window (labwc draws the
    /// titlebar and handles snap/maximize/Alt+Tab). False for the old embedded
    /// floating-window mode used inside the desktop shell.
    native: bool,
    settings_open: bool,
    search_open: bool,
    search_query: String,
    search_status: String,
    rect: Rect,
    tabs: Vec<Tab>,
    active: usize,
    next_id: u64,
    tx: Sender<(u64, PtyEvent)>,
    rx: Receiver<(u64, PtyEvent)>,
    prefs: TerminalPrefs,
    theme_light: bool,
    theme_checked: Option<std::time::Instant>,
}

fn ensure_terminal_env() {
    let term = env::var("TERM").unwrap_or_default();
    if term.is_empty() || term == "dumb" || term == "linux" || term == "vt100" {
        env::set_var("TERM", "xterm-256color");
    }
    env::set_var("COLORTERM", "truecolor");
    env::set_var("TERM_PROGRAM", "InfinityTerminal");
    env::set_var("INFINITY_TERMINAL", "1");

    let lang_unset = env::var("LANG").unwrap_or_default().is_empty();
    let lc_all_unset = env::var("LC_ALL").unwrap_or_default().is_empty();
    let lc_ctype_unset = env::var("LC_CTYPE").unwrap_or_default().is_empty();
    if lang_unset && lc_all_unset && lc_ctype_unset {
        env::set_var("LANG", "C.UTF-8");
    }
}

impl InfinityTerminal {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            open: false,
            minimized: false,
            maximized: false,
            native: false,
            settings_open: false,
            search_open: false,
            search_query: String::new(),
            search_status: String::new(),
            rect: Rect::from_min_size(Pos2::new(210.0, 96.0), Vec2::new(960.0, 600.0)),
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            tx,
            rx,
            prefs: load_terminal_prefs(),
            theme_light: terminal_light(),
            theme_checked: None,
        }
    }

    /// Create a terminal that fills its own compositor-managed window.
    pub fn new_native() -> Self {
        let mut term = Self::new();
        term.native = true;
        term.maximized = true;
        term
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open_window(&mut self, ctx: &egui::Context) {
        self.open = true;
        self.minimized = false;
        if self.tabs.is_empty() {
            self.add_tab(ctx);
        }
    }

    pub fn taskbar_click(&mut self, ctx: &egui::Context) {
        if self.open && !self.minimized {
            self.minimized = true;
        } else {
            self.open_window(ctx);
        }
    }

    pub fn add_tab(&mut self, ctx: &egui::Context) {
        ensure_terminal_env();
        let id = self.next_id;
        self.next_id += 1;
        // Terminal=true desktop apps: first tab runs their argv directly
        // (no shell string). Consumed once so "+" opens a normal shell.
        let argv = terminal_argv();
        let (shell, shell_args) = if argv.is_empty() {
            (default_shell(), Vec::new())
        } else {
            std::env::remove_var("INFINITY_TERMINAL_ARGV");
            (argv[0].clone(), argv[1..].to_vec())
        };
        let working_directory = terminal_cwd();
        let title = if self.tabs.is_empty() {
            "Infinity Terminal".to_string()
        } else {
            format!("Terminal {}", self.tabs.len() + 1)
        };
        let backend = match TerminalBackend::new(
            id,
            ctx.clone(),
            self.tx.clone(),
            BackendSettings {
                shell: shell.clone(),
                shell_args,
                working_directory,
            },
        ) {
            Ok(backend) => {
                crate::log(&format!("terminal tab {id} started {shell}"));
                Some(backend)
            }
            Err(err) => {
                crate::log(&format!("terminal failed to start {shell}: {err}"));
                None
            }
        };
        self.tabs.push(Tab {
            id,
            title,
            backend,
        });
        self.active = self.tabs.len() - 1;
        self.open = true;
        self.minimized = false;
    }

    pub fn poll(&mut self) {
        while let Ok((id, event)) = self.rx.try_recv() {
            match event {
                PtyEvent::Exit => self.remove_tab_by_id(id),
                PtyEvent::Title(title) => {
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                        if let Some(clean) = sanitize_tab_title(&title) {
                            tab.title = clean;
                        }
                    }
                }
                PtyEvent::ClipboardStore(_, text) => {
                    if !text.is_empty() && text.len() <= 1_048_576 {
                        write_clipboard(&text);
                    }
                }
                PtyEvent::ClipboardLoad(_, formatter) => {
                    let clip = read_clipboard().unwrap_or_default();
                    let reply = formatter(&clip);
                    if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
                        if let Some(backend) = tab.backend.as_mut() {
                            backend.process_command(BackendCommand::Write(reply.into_bytes()));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub fn handle_hotkeys(&mut self, ctx: &egui::Context) {
        let new_tab = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, egui::Key::T)
        });
        let close_tab = ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, egui::Key::W)
        });
        let clear = if self.open {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, egui::Key::K))
        } else { false };
        let search_toggle = if self.open {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, egui::Key::F))
        } else { false };
        let page_up = if self.open {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::PageUp))
        } else { false };
        let page_down = if self.open {
            ctx.input_mut(|i| i.consume_key(egui::Modifiers::SHIFT, egui::Key::PageDown))
        } else { false };

        if new_tab {
            self.open_window(ctx);
            self.add_tab(ctx);
        }
        if close_tab && self.open {
            self.close_active_tab();
        }
        if clear && self.open {
            if let Some(tab) = self.tabs.get_mut(self.active) {
                if let Some(backend) = tab.backend.as_mut() {
                    backend.process_command(BackendCommand::ClearScrollback);
                }
            }
        }
        if search_toggle && self.open {
            self.search_open = !self.search_open;
        }
        if page_up && self.open {
            if let Some(tab) = self.tabs.get_mut(self.active) {
                if let Some(backend) = tab.backend.as_mut() {
                    backend.process_command(BackendCommand::ScrollPage(1));
                }
            }
        }
        if page_down && self.open {
            if let Some(tab) = self.tabs.get_mut(self.active) {
                if let Some(backend) = tab.backend.as_mut() {
                    backend.process_command(BackendCommand::ScrollPage(-1));
                }
            }
        }
    }

    fn close_active_tab(&mut self) {
        if self.tabs.is_empty() {
            return;
        }
        let active = self.active.min(self.tabs.len() - 1);
        self.close_tab(active, true);
    }

    fn close_tab(&mut self, index: usize, request_exit: bool) {
        if index >= self.tabs.len() {
            return;
        }
        if request_exit {
            if let Some(backend) = self.tabs[index].backend.as_mut() {
                backend.process_command(BackendCommand::Write(b"exit\n".to_vec()));
            }
        }
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.active = 0;
            self.open = false;
            self.minimized = false;
            self.settings_open = false;
        } else if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        } else if self.active > index {
            self.active -= 1;
        }
    }

    fn remove_tab_by_id(&mut self, id: u64) {
        if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
            self.close_tab(index, false);
        }
    }

    pub fn shutdown(&mut self) {
        for tab in &mut self.tabs {
            if let Some(backend) = tab.backend.as_mut() {
                backend.process_command(BackendCommand::Write(b"exit\n".to_vec()));
            }
        }
        self.tabs.clear();
        self.open = false;
        self.minimized = false;
        self.settings_open = false;
    }

    /// Close the whole terminal app (all tabs), e.g. first click on the
    /// window close X. Idempotent; on_exit may call shutdown again.
    pub fn close_all(&mut self) {
        self.shutdown();
    }

    pub fn draw(&mut self, ctx: &egui::Context, screen: Rect, focus: bool) {
        // Native window: last tab ended (exit command, Ctrl+D, last tab
        // closed) -> close the whole window now. This check must come
        // before the !open early return, or the blank window stays open.
        if self.native && (!self.open || self.tabs.is_empty()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if !self.open || self.minimized {
            return;
        }
        self.pending_cleanup();

        let native = self.native;
        let work = if native {
            screen
        } else {
            Rect::from_min_max(
                Pos2::new(10.0, 10.0),
                Pos2::new(screen.right() - 10.0, screen.bottom() - 66.0),
            )
        };
        let normal = if native { screen } else { clamp_rect(self.rect, work) };
        let shown = if native {
            screen
        } else if self.maximized {
            work
        } else {
            normal
        };

        let mut new_tab = false;
        let mut close_tab: Option<usize> = None;
        let mut switch_tab: Option<usize> = None;
        let mut minimize_clicked = false;
        let mut maximize_clicked = false;
        let mut close_clicked = false;
        let mut toggle_settings = false;
        let mut drag_delta = Vec2::ZERO;
        let mut copied = false;
        let mut pasted = false;
        let mut copied_all = false;
        let mut clear_scrollback = false;
        let mut search_requested: Option<String> = None;
        let mut restore_from_max = false;
        let mut new_prefs = self.prefs.clone();
        let mut save_prefs = false;
        if self.theme_checked.map(|t| t.elapsed().as_secs() >= 1).unwrap_or(true) {
            self.theme_light = terminal_light();
            self.theme_checked = Some(std::time::Instant::now());
        }
        // theme_terminal light only overrides the untouched default colours;
        // explicit terminal_fg/terminal_bg choices always win.
        let (effective_fg, effective_bg) = if self.theme_light
            && self.prefs.fg == DEFAULT_FG
            && self.prefs.bg == DEFAULT_BG
        {
            ("#1B2230".to_string(), "#F7F8FC".to_string())
        } else {
            (self.prefs.fg.clone(), self.prefs.bg.clone())
        };
        let viewport_bg = parse_hex_color(&effective_bg).unwrap_or(theme::TERMINAL_BG);

        let tabs = &mut self.tabs;
        let self_font_size = self.prefs.font_size;
        let self_fg = effective_fg;
        let self_bg = effective_bg;
        let active = self.active;
        let maximized = self.maximized;
        let theme_light = self.theme_light;
        let settings_open = self.settings_open;
        let search_open = self.search_open;
        let mut search_query = self.search_query.clone();
        let search_status = self.search_status.clone();

        egui::Area::new(egui::Id::new("infinity-terminal-window"))
            .order(egui::Order::Foreground)
            .fixed_pos(shown.min)
            .show(ctx, |ui| {
                let frame = egui::Frame::none().fill(theme::SURFACE);
                let frame = if native {
                    frame
                } else {
                    frame
                        .rounding(Rounding::same(10.0))
                        .stroke(Stroke::new(1.0, theme::BORDER))
                        .shadow(theme::window_shadow())
                };
                frame.show(ui, |ui| {
                        let width = shown.width();
                        let height = shown.height();

                        // ----- Custom header bar (36-38 px) -----
                        let (header_rect, header_resp) =
                            ui.allocate_exact_size(Vec2::new(width, HEADER_H), egui::Sense::click_and_drag());
                        let header_painter = ui.painter().clone();
                        let top_round = if native {
                            Rounding::ZERO
                        } else {
                            Rounding {
                                nw: 10.0,
                                ne: 10.0,
                                sw: 0.0,
                                se: 0.0,
                            }
                        };
                        header_painter.rect_filled(header_rect, top_round, theme::SURFACE);
                        header_painter.hline(
                            header_rect.x_range(),
                            header_rect.bottom(),
                            Stroke::new(1.0, theme::BORDER),
                        );

                        if !native && header_resp.dragged() && !maximized {
                            drag_delta = ctx.input(|i| i.pointer.delta());
                        }
                        if !native && header_resp.double_clicked() {
                            maximize_clicked = true;
                        }

                        let tabs_left = if native {
                            header_rect.left() + 12.0
                        } else {
                            let icon_size = 20.0;
                            let icon_y = header_rect.top() + (HEADER_H - icon_size) * 0.5;
                            let icon_rect = Rect::from_min_size(
                                Pos2::new(header_rect.left() + 10.0, icon_y),
                                Vec2::splat(icon_size),
                            );
                            crate::apps::paint_icon(
                                ui,
                                icon_rect.intersect(header_rect),
                                None,
                                crate::icons::IconKind::Terminal,
                            );
                            header_rect.left() + 40.0
                        };

                        // In native mode labwc draws the titlebar buttons.
                        let tabs_right = if native {
                            header_rect.right() - 8.0
                        } else {
                            // Window control buttons on the right.
                            let control_w = 44.0;
                            let close_rect = Rect::from_min_size(
                                Pos2::new(header_rect.right() - control_w, header_rect.top()),
                                Vec2::new(control_w, HEADER_H),
                            );
                            let max_rect = close_rect.translate(Vec2::new(-control_w, 0.0));
                            let min_rect = max_rect.translate(Vec2::new(-control_w, 0.0));

                            let min_resp = ui.interact(
                                min_rect,
                                egui::Id::new("term-min-btn"),
                                egui::Sense::click(),
                            );
                            let max_resp = ui.interact(
                                max_rect,
                                egui::Id::new("term-max-btn"),
                                egui::Sense::click(),
                            );
                            let close_resp = ui.interact(
                                close_rect,
                                egui::Id::new("term-close-btn"),
                                egui::Sense::click(),
                            );
                            if min_resp.hovered() {
                                header_painter.rect_filled(min_rect, Rounding::ZERO, theme::HOVER);
                            }
                            if max_resp.hovered() {
                                header_painter.rect_filled(max_rect, Rounding::ZERO, theme::HOVER);
                            }
                            if close_resp.hovered() {
                                header_painter.rect_filled(
                                    close_rect,
                                    Rounding {
                                        nw: 0.0,
                                        ne: 10.0,
                                        sw: 0.0,
                                        se: 0.0,
                                    },
                                    Color32::from_rgb(0xC4, 0x2B, 0x1C),
                                );
                            }
                            // Minimize glyph.
                            let mc = min_rect.center();
                            header_painter.hline(
                                mc.x - 5.0..=mc.x + 5.0,
                                mc.y + 0.5,
                                Stroke::new(1.4, theme::TEXT),
                            );
                            // Maximize / restore glyph.
                            let xc = max_rect.center();
                            if maximized {
                                header_painter.rect_stroke(
                                    Rect::from_center_size(xc + Vec2::new(-1.5, 1.5), Vec2::new(9.0, 9.0)),
                                    Rounding::same(1.5),
                                    Stroke::new(1.3, theme::TEXT),
                                );
                                header_painter.rect_stroke(
                                    Rect::from_center_size(xc + Vec2::new(1.5, -1.5), Vec2::new(9.0, 9.0)),
                                    Rounding::same(1.5),
                                    Stroke::new(1.3, theme::TEXT),
                                );
                            } else {
                                header_painter.rect_stroke(
                                    Rect::from_center_size(xc, Vec2::new(10.0, 10.0)),
                                    Rounding::same(1.5),
                                    Stroke::new(1.3, theme::TEXT),
                                );
                            }
                            // Close glyph.
                            let cc = close_rect.center();
                            let close_color = if close_resp.hovered() {
                                Color32::WHITE
                            } else {
                                theme::TEXT
                            };
                            header_painter.line_segment(
                                [cc + Vec2::new(-5.0, -5.0), cc + Vec2::new(5.0, 5.0)],
                                Stroke::new(1.4, close_color),
                            );
                            header_painter.line_segment(
                                [cc + Vec2::new(5.0, -5.0), cc + Vec2::new(-5.0, 5.0)],
                                Stroke::new(1.4, close_color),
                            );

                            if min_resp.clicked() {
                                minimize_clicked = true;
                            }
                            if max_resp.clicked() {
                                maximize_clicked = true;
                            }
                            if close_resp.clicked() {
                                close_clicked = true;
                            }

                            min_rect.left() - 8.0
                        };

                        // Pill tabs.
                        let plus_size = 28.0;
                        let available = (tabs_right - tabs_left - plus_size - 6.0).max(0.0);
                        let tab_count = tabs.len().max(1) as f32;
                        let tab_gap = 6.0;
                        let tab_w = ((available - tab_gap * (tab_count - 1.0)) / tab_count)
                            .clamp(78.0, 168.0);
                        let mut tab_x = tabs_left;
                        let tab_top = header_rect.top() + (HEADER_H - 28.0) / 2.0;
                        for (index, tab) in tabs.iter().enumerate() {
                            let tab_rect = Rect::from_min_size(
                                Pos2::new(tab_x, tab_top),
                                Vec2::new(tab_w, 28.0),
                            );
                            tab_x += tab_w + tab_gap;
                            let selected = index == active;
                            let resp = ui.interact(
                                tab_rect,
                                egui::Id::new(("term-tab", tab.id)),
                                egui::Sense::click(),
                            );
                            let fill = if selected {
                                theme::ELEVATED
                            } else if resp.hovered() {
                                theme::HOVER
                            } else {
                                Color32::TRANSPARENT
                            };
                            header_painter.rect_filled(tab_rect, Rounding::same(6.0), fill);
                            if selected {
                                header_painter.rect_stroke(
                                    tab_rect,
                                    Rounding::same(6.0),
                                    Stroke::new(1.0, theme::BORDER_STRONG),
                                );
                            }
                            header_painter.circle_filled(
                                Pos2::new(tab_rect.left() + 13.0, tab_rect.center().y),
                                2.6,
                                if selected {
                                    Color32::from_rgb(0x4A, 0xDE, 0x80)
                                } else {
                                    theme::TEXT_DIM
                                },
                            );
                            let max_chars = (((tab_w - 52.0) / 6.8).floor() as usize).max(1);
                            let total_chars = tab.title.chars().count();
                            let label: String = if total_chars > max_chars {
                                let mut s: String = tab.title.chars().take(max_chars).collect();
                                s.push('…');
                                s
                            } else {
                                tab.title.clone()
                            };
                            let label_clip = Rect::from_min_max(
                                Pos2::new(tab_rect.left(), tab_rect.top()),
                                Pos2::new((tab_rect.right() - 24.0).max(tab_rect.left()), tab_rect.bottom()),
                            );
                            let label_painter = header_painter.with_clip_rect(label_clip);
                            label_painter.text(
                                Pos2::new(tab_rect.left() + 22.0, tab_rect.center().y),
                                Align2::LEFT_CENTER,
                                label,
                                FontId::proportional(12.5),
                                if selected { theme::TEXT } else { theme::TEXT_DIM },
                            );
                            // Small close cross on the tab.
                            let x_center = Pos2::new(tab_rect.right() - 14.0, tab_rect.center().y);
                            let x_hover = Rect::from_center_size(x_center, Vec2::splat(18.0));
                            let x_resp = ui.interact(
                                x_hover,
                                egui::Id::new(("term-tab-close", tab.id)),
                                egui::Sense::click(),
                            );
                            if x_resp.hovered() {
                                header_painter.rect_filled(
                                    x_hover,
                                    Rounding::same(4.0),
                                    Color32::from_white_alpha(24),
                                );
                            }
                            let x_color = if x_resp.hovered() {
                                Color32::WHITE
                            } else {
                                theme::TEXT_DIM
                            };
                            header_painter.line_segment(
                                [
                                    x_center + Vec2::new(-3.5, -3.5),
                                    x_center + Vec2::new(3.5, 3.5),
                                ],
                                Stroke::new(1.2, x_color),
                            );
                            header_painter.line_segment(
                                [
                                    x_center + Vec2::new(3.5, -3.5),
                                    x_center + Vec2::new(-3.5, 3.5),
                                ],
                                Stroke::new(1.2, x_color),
                            );
                            if x_resp.clicked() {
                                close_tab = Some(index);
                            } else if resp.clicked() {
                                switch_tab = Some(index);
                            }
                        }

                        // "+" new-tab button.
                        let plus_x = (tab_x + 2.0).min(tabs_right - plus_size - 6.0);
                        let plus_rect = Rect::from_min_size(
                            Pos2::new(plus_x, tab_top),
                            Vec2::splat(plus_size),
                        );
                        let plus_resp = ui.interact(
                            plus_rect,
                            egui::Id::new("term-new-tab"),
                            egui::Sense::click(),
                        );
                        if plus_resp.hovered() {
                            header_painter.rect_filled(plus_rect, Rounding::same(6.0), theme::HOVER);
                        }
                        let pc = plus_rect.center();
                        header_painter.line_segment(
                            [pc + Vec2::new(-5.0, 0.0), pc + Vec2::new(5.0, 0.0)],
                            Stroke::new(1.4, theme::TEXT),
                        );
                        header_painter.line_segment(
                            [pc + Vec2::new(0.0, -5.0), pc + Vec2::new(0.0, 5.0)],
                            Stroke::new(1.4, theme::TEXT),
                        );
                        if plus_resp.clicked() {
                            new_tab = true;
                        }

                        // ----- Toolbar -----
                        let (toolbar_rect, _) =
                            ui.allocate_exact_size(Vec2::new(width, TOOLBAR_H), egui::Sense::hover());
                        let tp = ui.painter().clone();
                        tp.rect_filled(toolbar_rect, Rounding::ZERO, theme::SURFACE);
                        tp.hline(
                            toolbar_rect.x_range(),
                            toolbar_rect.bottom(),
                            Stroke::new(1.0, theme::BORDER),
                        );

                        // Decorative navigation arrows.
                        let nav_y = toolbar_rect.center().y;
                        let back_c = Pos2::new(toolbar_rect.left() + 22.0, nav_y);
                        tp.line_segment(
                            [back_c + Vec2::new(3.0, -4.0), back_c + Vec2::new(-2.0, 0.0)],
                            Stroke::new(1.4, theme::TEXT_DIM),
                        );
                        tp.line_segment(
                            [back_c + Vec2::new(-2.0, 0.0), back_c + Vec2::new(3.0, 4.0)],
                            Stroke::new(1.4, theme::TEXT_DIM),
                        );
                        let fwd_c = Pos2::new(toolbar_rect.left() + 48.0, nav_y);
                        tp.line_segment(
                            [fwd_c + Vec2::new(-3.0, -4.0), fwd_c + Vec2::new(2.0, 0.0)],
                            Stroke::new(1.4, Color32::from_white_alpha(70)),
                        );
                        tp.line_segment(
                            [fwd_c + Vec2::new(2.0, 0.0), fwd_c + Vec2::new(-3.0, 4.0)],
                            Stroke::new(1.4, Color32::from_white_alpha(70)),
                        );
                        let reload_c = Pos2::new(toolbar_rect.left() + 74.0, nav_y);
                        tp.circle_stroke(reload_c, 5.0, Stroke::new(1.3, theme::TEXT_DIM));
                        tp.line_segment(
                            [reload_c + Vec2::new(3.5, -5.0), reload_c + Vec2::new(6.0, -1.5)],
                            Stroke::new(1.3, theme::TEXT_DIM),
                        );

                        // Search pill (decorative, does not steal terminal focus).
                        let search_rect = Rect::from_min_size(
                            Pos2::new(toolbar_rect.left() + 96.0, toolbar_rect.top() + 8.0),
                            Vec2::new(if search_open { 320.0 } else { 210.0 }, 28.0),
                        );
                        tp.rect_filled(search_rect, Rounding::same(6.0), theme::CANVAS);
                        tp.rect_stroke(
                            search_rect,
                            Rounding::same(6.0),
                            Stroke::new(1.0, theme::BORDER),
                        );
                        let mag_c = Pos2::new(search_rect.left() + 14.0, search_rect.center().y);
                        tp.circle_stroke(mag_c, 4.0, Stroke::new(1.3, theme::TEXT_DIM));
                        tp.line_segment(
                            [mag_c + Vec2::new(3.0, 3.0), mag_c + Vec2::new(6.0, 6.0)],
                            Stroke::new(1.3, theme::TEXT_DIM),
                        );
                        tp.text(
                            Pos2::new(search_rect.left() + 28.0, search_rect.center().y),
                            Align2::LEFT_CENTER,
                            if search_open { "" } else { "Search  Ctrl+Shift+F" },
                            FontId::proportional(12.5),
                            theme::TEXT_DIM,
                        );

                        if search_open {
                            let mut search_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(search_rect.shrink2(Vec2::new(24.0, 3.0)))
                                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                            );
                            let resp = search_ui.add(
                                egui::TextEdit::singleline(&mut search_query)
                                    .hint_text("Search scrollback, Enter")
                                    .desired_width(240.0),
                            );
                            resp.request_focus();
                            if resp.lost_focus()
                                && search_ui.input(|i| i.key_pressed(egui::Key::Enter))
                            {
                                search_requested = Some(search_query.clone());
                            }
                            if search_ui.button("Go").clicked() {
                                search_requested = Some(search_query.clone());
                            }
                        }

                        if !search_status.is_empty() {
                            tp.text(
                                Pos2::new(search_rect.right() + 10.0, search_rect.center().y),
                                Align2::LEFT_CENTER,
                                search_status.clone(),
                                FontId::proportional(11.5),
                                theme::TEXT_DIM,
                            );
                        }

                        // Right-side quick actions.
                        let action_w = 74.0;
                        let mut action_x = toolbar_rect.right() - 12.0;
                        let paste_rect = Rect::from_min_size(
                            Pos2::new(action_x - action_w, toolbar_rect.top() + 8.0),
                            Vec2::new(action_w, 28.0),
                        );
                        action_x -= action_w + 4.0;
                        let copy_rect = Rect::from_min_size(
                            Pos2::new(action_x - action_w, toolbar_rect.top() + 8.0),
                            Vec2::new(action_w, 28.0),
                        );
                        action_x -= action_w + 4.0;
                        let settings_rect = Rect::from_min_size(
                            Pos2::new(action_x - action_w, toolbar_rect.top() + 8.0),
                            Vec2::new(action_w, 28.0),
                        );
                        action_x -= action_w + 4.0;
                        let split_rect = Rect::from_min_size(
                            Pos2::new(action_x - action_w, toolbar_rect.top() + 8.0),
                            Vec2::new(action_w, 28.0),
                        );

                        let paste_resp = ui.interact(
                            paste_rect,
                            egui::Id::new("term-paste"),
                            egui::Sense::click(),
                        );
                        let copy_resp = ui.interact(
                            copy_rect,
                            egui::Id::new("term-copy"),
                            egui::Sense::click(),
                        );
                        let settings_resp = ui.interact(
                            settings_rect,
                            egui::Id::new("term-settings"),
                            egui::Sense::click(),
                        );
                        let split_resp = ui.interact(
                            split_rect,
                            egui::Id::new("term-split"),
                            egui::Sense::click(),
                        );

                        let draw_action = |rect: Rect,
                                           label: &str,
                                           hovered: bool,
                                           active_btn: bool,
                                           enabled: bool,
                                           badge: Color32| {
                            let fill = if (hovered && enabled) || active_btn {
                                theme::ELEVATED
                            } else {
                                Color32::TRANSPARENT
                            };
                            if fill != Color32::TRANSPARENT {
                                tp.rect_filled(rect, Rounding::same(6.0), fill);
                                tp.rect_stroke(
                                    rect,
                                    Rounding::same(6.0),
                                    Stroke::new(1.0, theme::BORDER_STRONG),
                                );
                            }
                            let color = if enabled { theme::TEXT } else { theme::TEXT_DIM };
                            // Colored indicator badge on the left of every action.
                            let badge_color = if enabled {
                                badge
                            } else {
                                Color32::from_rgb(0x4A, 0x52, 0x66)
                            };
                            tp.circle_filled(
                                Pos2::new(rect.left() + 12.0, rect.center().y),
                                3.2,
                                badge_color,
                            );
                            tp.text(
                                Pos2::new(rect.left() + 21.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                label,
                                FontId::proportional(12.5),
                                color,
                            );
                        };
                        draw_action(
                            split_rect,
                            "Split",
                            split_resp.hovered(),
                            false,
                            false,
                            Color32::from_rgb(0xA7, 0x7B, 0xFF),
                        );
                        draw_action(
                            settings_rect,
                            "Settings",
                            settings_resp.hovered(),
                            settings_open,
                            true,
                            theme::ACCENT_CYAN,
                        );
                        draw_action(
                            copy_rect,
                            "Copy",
                            copy_resp.hovered(),
                            false,
                            true,
                            theme::ACCENT_BLUE,
                        );
                        draw_action(
                            paste_rect,
                            "Paste",
                            paste_resp.hovered(),
                            false,
                            true,
                            Color32::from_rgb(0x4A, 0xDE, 0x80),
                        );

                        if copy_resp.clicked() {
                            copied = true;
                        }
                        if paste_resp.clicked() {
                            pasted = true;
                        }
                        if settings_resp.clicked() {
                            toggle_settings = true;
                        }
                        if split_resp.clicked() {
                            new_tab = true;
                        }

                        // ----- Terminal body -----
                        let body_h = (height - HEADER_H - TOOLBAR_H).max(60.0);
                        let (body_rect, _) =
                            ui.allocate_exact_size(Vec2::new(width, body_h), egui::Sense::hover());
                        let bp = ui.painter().clone();
                        bp.rect_filled(body_rect, Rounding::ZERO, theme::SURFACE);
                        let viewport_rect = body_rect.shrink2(Vec2::new(12.0, 10.0));
                        bp.rect_filled(viewport_rect, Rounding::same(8.0), viewport_bg);
                        bp.rect_stroke(
                            viewport_rect,
                            Rounding::same(8.0),
                            Stroke::new(1.0, theme::BORDER),
                        );

                        let mut inner_rect = viewport_rect.shrink(12.0);
                        if settings_open {
                            // Inset text so long lines wrap before the
                            // Settings popover instead of running under it;
                            // egui_term resizes the PTY from this size.
                            inner_rect.max.x = (viewport_rect.right() - (SETTINGS_PANEL_W + 14.0) - 12.0)
                                .max(inner_rect.min.x + 160.0)
                                .min(inner_rect.max.x);
                        }
                        let has_backend = tabs
                            .get(active)
                            .and_then(|tab| tab.backend.as_ref())
                            .is_some();
                        if has_backend {
                            let mut child = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(inner_rect)
                                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
                            );
                            if let Some(tab) = tabs.get_mut(active) {
                                if let Some(backend) = tab.backend.as_mut() {
                                    let font = TerminalFont::new(FontSettings {
                                        font_type: FontId::monospace(self_font_size),
                                    });
                                    let view = TerminalView::new(&mut child, backend)
                                        .set_focus(focus && !search_open)
                                        .set_theme(terminal_theme(&self_fg, &self_bg))
                                        .set_font(font)
                                        .set_size(inner_rect.size());
                                    let response = child.add(view);
                                    let mut cm_copy = false;
                                    let mut cm_paste = false;
                                    let mut cm_copy_all = false;
                                    let mut cm_clear = false;
                                    let mut cm_new_tab = false;
                                    response.context_menu(|ui| {
                                        if ui
                                            .add(egui::Button::new("Copy").shortcut_text("Ctrl+Shift+C"))
                                            .clicked()
                                        {
                                            cm_copy = true;
                                            ui.close_menu();
                                        }
                                        if ui
                                            .add(egui::Button::new("Paste").shortcut_text("Ctrl+Shift+V"))
                                            .clicked()
                                        {
                                            cm_paste = true;
                                            ui.close_menu();
                                        }
                                        if ui.button("Copy All Output").clicked() {
                                            cm_copy_all = true;
                                            ui.close_menu();
                                        }
                                        if ui.button("Clear Scrollback").clicked() {
                                            cm_clear = true;
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        if ui.button("New Tab").clicked() {
                                            cm_new_tab = true;
                                            ui.close_menu();
                                        }
                                    });
                                    if cm_copy {
                                        copied = true;
                                    }
                                    if cm_paste {
                                        pasted = true;
                                    }
                                    if cm_copy_all {
                                        copied_all = true;
                                    }
                                    if cm_clear {
                                        clear_scrollback = true;
                                    }
                                    if cm_new_tab {
                                        new_tab = true;
                                    }
                                }
                            }
                        } else {
                            let msg = tabs
                                .get(active)
                                .map(|tab| {
                                    if tab.backend.is_none() {
                                        "Could not start the shell. Click + to try a new tab."
                                    } else {
                                        "No active terminal. Click + to open a tab."
                                    }
                                })
                                .unwrap_or("No active terminal. Click + to open a tab.");
                            bp.text(
                                inner_rect.center(),
                                Align2::CENTER_CENTER,
                                msg,
                                FontId::proportional(13.0),
                                theme::TEXT_DIM,
                            );
                        }

                        // Settings popover inside the terminal window.
                        if settings_open {
                            let panel = Rect::from_min_size(
                                Pos2::new(
                                    viewport_rect.right() - (SETTINGS_PANEL_W + 14.0),
                                    viewport_rect.top() + 12.0,
                                ),
                                Vec2::new(SETTINGS_PANEL_W, 292.0),
                            );
                            let panel_rounding = Rounding::same(16.0);
                            let panel_fill = if theme_light {
                                Color32::from_rgba_unmultiplied(0xF4, 0xF6, 0xFB, 242)
                            } else {
                                Color32::from_rgba_unmultiplied(0x24, 0x2A, 0x3A, 242)
                            };
                            let panel_border = if theme_light {
                                Color32::from_black_alpha(30)
                            } else {
                                Color32::from_white_alpha(40)
                            };
                            let text_primary = if theme_light {
                                Color32::from_rgb(0x18, 0x1E, 0x2C)
                            } else {
                                theme::TEXT
                            };
                            let text_secondary = if theme_light {
                                Color32::from_rgb(0x47, 0x52, 0x68)
                            } else {
                                theme::TEXT_DIM
                            };

                            bp.add(
                                egui::epaint::Shadow {
                                    offset: Vec2::new(0.0, 6.0),
                                    blur: 18.0,
                                    spread: 0.0,
                                    color: Color32::from_black_alpha(120),
                                }
                                .as_shape(panel, panel_rounding),
                            );
                            bp.rect_filled(panel, panel_rounding, panel_fill);
                            bp.rect_stroke(panel, panel_rounding, Stroke::new(1.0, panel_border));
                            bp.hline(
                                (panel.left() + 16.0)..=(panel.right() - 16.0),
                                panel.top() + 1.0,
                                Stroke::new(1.0, Color32::from_white_alpha(36)),
                            );

                            let mut popup = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(panel.shrink(16.0))
                                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
                            );
                            popup.visuals_mut().widgets.noninteractive.fg_stroke.color = text_secondary;
                            popup.visuals_mut().widgets.inactive.fg_stroke.color = text_primary;
                            popup.visuals_mut().widgets.hovered.fg_stroke.color = text_primary;
                            popup.visuals_mut().widgets.active.fg_stroke.color = text_primary;

                            popup.label(
                                egui::RichText::new("Infinity Terminal")
                                    .size(13.5)
                                    .color(text_primary),
                            );
                            popup.label(
                                egui::RichText::new("Saved in ~/.config/infinity-desktop/settings.conf")
                                    .size(10.5)
                                    .color(text_secondary),
                            );
                            popup.add_space(6.0);
                            let slider = popup.add(
                                egui::Slider::new(&mut new_prefs.font_size, 9.0..=32.0)
                                    .step_by(1.0)
                                    .text(egui::RichText::new("Font size").color(text_primary)),
                            );
                            if slider.changed() || slider.drag_stopped() {
                                save_prefs = true;
                            }
                            popup.add_space(6.0);
                            popup.label(
                                egui::RichText::new("Text colour")
                                    .size(11.5)
                                    .color(text_secondary),
                            );
                            popup.horizontal_wrapped(|ui| {
                                for (name, hex) in TEXT_COLORS {
                                    let selected = new_prefs.fg.eq_ignore_ascii_case(hex);
                                    let swatch = parse_hex_color(hex).unwrap_or(text_primary);
                                    let swatch_fill = if theme_light {
                                        if selected {
                                            Color32::from_rgb(0xDC, 0xE3, 0xF0)
                                        } else {
                                            Color32::from_rgb(0xEA, 0xEE, 0xF5)
                                        }
                                    } else if selected {
                                        theme::ACTIVE
                                    } else {
                                        theme::SURFACE
                                    };
                                    let button = ui.add(
                                        egui::Button::new(
                                            egui::RichText::new(name).size(11.5).color(text_primary),
                                        )
                                        .rounding(10.0)
                                        .min_size(Vec2::new(0.0, 26.0))
                                        .fill(swatch_fill)
                                        .stroke(Stroke::new(
                                            if selected { 2.0 } else { 1.0 },
                                            if selected { swatch } else { panel_border },
                                        )),
                                    );
                                    if button.clicked() && !selected {
                                        new_prefs.fg = hex.to_string();
                                        save_prefs = true;
                                    }
                                }
                            });
                            popup.add_space(6.0);
                            popup.label(
                                egui::RichText::new("Background colour")
                                    .size(11.5)
                                    .color(text_secondary),
                            );
                            popup.horizontal_wrapped(|ui| {
                                for (name, hex) in BG_COLORS {
                                    let selected = new_prefs.bg.eq_ignore_ascii_case(hex);
                                    let swatch = parse_hex_color(hex).unwrap_or(theme::CANVAS);
                                    let button = ui.add(
                                        egui::Button::new(
                                            egui::RichText::new(name)
                                                .size(11.5)
                                                .color(Color32::from_rgb(0xEE, 0xF2, 0xF8)),
                                        )
                                        .rounding(10.0)
                                        .min_size(Vec2::new(0.0, 26.0))
                                        .fill(swatch)
                                        .stroke(Stroke::new(
                                            if selected { 2.0 } else { 1.0 },
                                            if selected { theme::ACCENT_CYAN } else { panel_border },
                                        )),
                                    );
                                    if button.clicked() && !selected {
                                        new_prefs.bg = hex.to_string();
                                        save_prefs = true;
                                    }
                                }
                            });
                            popup.add_space(8.0);
                            if popup
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("Reset to default")
                                            .size(11.5)
                                            .color(text_primary),
                                    )
                                    .rounding(10.0)
                                    .min_size(Vec2::new(0.0, 26.0)),
                                )
                                .clicked()
                            {
                                new_prefs = TerminalPrefs::default();
                                save_prefs = true;
                            }
                            popup.add_space(6.0);
                            popup.label(
                                egui::RichText::new(
                                    "New tab: Ctrl+Shift+T  |  Close: Ctrl+Shift+W\nCopy: Ctrl+Shift+C  |  Paste: Ctrl+Shift+V\nSearch: Ctrl+Shift+F  |  Clear scrollback: Ctrl+Shift+K\nScroll: Shift+PageUp / Shift+PageDown",
                                )
                                .size(10.5)
                                .color(text_secondary),
                            );
                        }
                    });
            });

        // Apply queued UI actions.
        if save_prefs {
            self.prefs = new_prefs;
            save_terminal_prefs(&self.prefs);
        }
        if let Some(index) = switch_tab {
            self.active = index;
        }
        if let Some(index) = close_tab {
            self.close_tab(index, true);
        } else if new_tab {
            self.add_tab(ctx);
        }
        if copied {
            if let Some(tab) = self.tabs.get_mut(self.active) {
                if let Some(backend) = tab.backend.as_ref() {
                    let text = backend.selectable_content();
                    if !text.is_empty() {
                        write_clipboard(&text);
                    }
                }
            }
        }
        self.search_query = search_query;
        if let Some(q) = search_requested {
            let count = if let Some(tab) = self.tabs.get_mut(self.active) {
                if let Some(backend) = tab.backend.as_mut() {
                    backend.search_scrollback(&q)
                } else {
                    0
                }
            } else {
                0
            };
            self.search_status = if q.is_empty() {
                String::new()
            } else if count == 0 {
                "No matches".to_string()
            } else {
                format!("{count} matching line(s)")
            };
        }
        if copied_all {
            if let Some(tab) = self.tabs.get_mut(self.active) {
                if let Some(backend) = tab.backend.as_ref() {
                    let text = backend.scrollback_content();
                    if !text.is_empty() {
                        write_clipboard(&text);
                    }
                }
            }
        }
        if clear_scrollback {
            if let Some(tab) = self.tabs.get_mut(self.active) {
                if let Some(backend) = tab.backend.as_mut() {
                    backend.process_command(BackendCommand::ClearScrollback);
                }
            }
        }
        if pasted {
            if let Some(text) = read_clipboard() {
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    if let Some(backend) = tab.backend.as_mut() {
                        backend.process_command(BackendCommand::Write(bracketed_paste(&text)));
                    }
                }
            }
        }
        if toggle_settings {
            self.settings_open = !self.settings_open;
        }
        if maximize_clicked {
            self.maximized = !self.maximized;
            restore_from_max = !self.maximized;
        }
        if minimize_clicked {
            self.minimized = true;
        }
        if close_clicked {
            for tab in &mut self.tabs {
                if let Some(backend) = tab.backend.as_mut() {
                    backend.process_command(BackendCommand::Write(b"exit\n".to_vec()));
                }
            }
            self.tabs.clear();
            self.active = 0;
            self.open = false;
            self.minimized = false;
            self.settings_open = false;
        }
        if drag_delta != Vec2::ZERO && !self.maximized {
            self.rect = self.rect.translate(drag_delta);
            self.rect = clamp_rect(self.rect, work);
        }
        if restore_from_max {
            // Keep the restored window inside the work area.
            self.rect = clamp_rect(self.rect, work);
        }
        if native && self.tabs.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn pending_cleanup(&mut self) {
        // Nothing to clean up; PTY events are polled in `poll`.
    }
}

fn clamp_rect(rect: Rect, bounds: Rect) -> Rect {
    let mut size = rect.size();
    size.x = size.x.min(bounds.width()).max(360.0);
    size.y = size.y.min(bounds.height()).max(220.0);
    let min_x = rect.min.x.clamp(bounds.left(), (bounds.right() - size.x).max(bounds.left()));
    let min_y = rect.min.y.clamp(bounds.top(), (bounds.bottom() - size.y).max(bounds.top()));
    Rect::from_min_size(Pos2::new(min_x, min_y), size)
}

/// Open Terminal here.
fn terminal_cwd() -> Option<std::path::PathBuf> {
    let cwd = std::env::var("INFINITY_TERMINAL_CWD").ok()?;
    if !cwd.is_empty() && std::path::Path::new(&cwd).is_dir() {
        Some(std::path::PathBuf::from(cwd))
    } else {
        None
    }
}

fn terminal_argv() -> Vec<String> {
    std::env::var("INFINITY_TERMINAL_ARGV")
        .ok()
        .map(|v| {
            v.split('\u{1f}')
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn default_shell() -> String {
    // The installer starts Infinity Terminal with INFINITY_TERMINAL_SHELL so
    // the first tab runs the installer instead of a login shell.
    if let Ok(custom) = env::var("INFINITY_TERMINAL_SHELL") {
        if !custom.is_empty() && Path::new(&custom).is_file() {
            return custom;
        }
    }
    if let Ok(shell) = env::var("SHELL") {
        if Path::new(&shell).is_file() {
            return shell;
        }
    }
    for candidate in ["/bin/bash", "/bin/sh"] {
        if Path::new(candidate).is_file() {
            return candidate.to_string();
        }
    }
    "/bin/sh".to_string()
}

fn pread_clipboard_command(cmd: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(cmd).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn read_clipboard() -> Option<String> {
    // timeout: a hung selection owner must not freeze the UI.
    pread_clipboard_command("timeout", &["2", "wl-paste", "--no-newline"])
        .or_else(|| {
            pread_clipboard_command(
                "timeout",
                &["2", "xclip", "-selection", "clipboard", "-o"],
            )
        })
        .filter(|text| !text.is_empty())
}

fn write_clipboard(text: &str) {
    // wl-copy forks and persists after the terminal closes; also set
    // primary so middle-click paste works in GTK/Qt/X11 apps. XWayland
    // bridges Wayland->X11, so no competing xclip owner.
    for primary in [false, true] {
        let mut c = Command::new("wl-copy");
        c.arg("--type").arg("text/plain;charset=utf-8");
        if primary {
            c.arg("--primary");
        }
        if let Ok(mut child) = c
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                use std::io::Write;
                let _ = stdin.write_all(text.as_bytes());
            }
            let _ = child.wait();
        }
    }
}

/// Wrap pasted text in bracketed-paste markers so multiline paste is
/// inserted, never executed line-by-line. Embedded end-marker stripped.
fn bracketed_paste(text: &str) -> Vec<u8> {
    let clean = text.replace("\x1b[201~", "");
    let mut bytes = b"\x1b[200~".to_vec();
    bytes.extend_from_slice(clean.as_bytes());
    bytes.extend_from_slice(b"\x1b[201~");
    bytes
}

fn terminal_theme(fg: &str, bg: &str) -> TerminalTheme {
    // Infinity Terminal "pro Linux" look: dark background and a green
    // foreground, so every plain command output is green. The foreground and
    // background can be changed in the Settings popover / settings.conf.
    let fg = if parse_hex_color(fg).is_some() { fg } else { DEFAULT_FG };
    let bg = if parse_hex_color(bg).is_some() { bg } else { DEFAULT_BG };
    let palette = ColorPalette {
        foreground: fg.to_string(),
        background: bg.to_string(),
        black: String::from("#0A1F12"),
        red: String::from("#FF4D4D"),
        green: String::from("#4DFF7C"),
        yellow: String::from("#FFE066"),
        blue: String::from("#6BCBFF"),
        magenta: String::from("#C59BFF"),
        cyan: String::from("#5CF2D6"),
        white: String::from("#9BFFB8"),
        bright_black: String::from("#2E7D4F"),
        bright_red: String::from("#FF8080"),
        bright_green: String::from("#7CFF9E"),
        bright_yellow: String::from("#FFF29B"),
        bright_blue: String::from("#9ADDFF"),
        bright_magenta: String::from("#DCC0FF"),
        bright_cyan: String::from("#9BFFEE"),
        bright_white: String::from("#D2FFE0"),
        bright_foreground: Some(fg.to_string()),
        dim_foreground: String::from("#3FAF63"),
        dim_black: String::from("#0A1F12"),
        dim_red: String::from("#A33C3C"),
        dim_green: String::from("#3FAF63"),
        dim_yellow: String::from("#9E8A3A"),
        dim_blue: String::from("#3F7F9E"),
        dim_magenta: String::from("#7A5F9E"),
        dim_cyan: String::from("#3F9E8E"),
        dim_white: String::from("#6FAF84"),
    };
    TerminalTheme::new(Box::new(palette))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_user_host_project_dir() {
        assert_eq!(
            sanitize_tab_title("user@host: ~/projects"),
            Some(String::from("projects"))
        );
    }

    #[test]
    fn sanitize_user_host_root_dir() {
        assert_eq!(
            sanitize_tab_title("user@host: /"),
            Some(String::from("Terminal"))
        );
    }

    #[test]
    fn sanitize_strips_control_chars() {
        assert_eq!(
            sanitize_tab_title("\x1b[31m\x07hello\x00  \n\tworld\x1b[0m"),
            Some(String::from("hello world"))
        );
    }

    #[test]
    fn sanitize_symbols_only_returns_none() {
        assert_eq!(sanitize_tab_title("•• /"), None);
    }

    #[test]
    fn sanitize_preserves_command_title() {
        assert_eq!(
            sanitize_tab_title("vim main.rs"),
            Some(String::from("vim main.rs"))
        );
    }
}
