use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui::{self, Color32, ColorImage, Frame, ProgressBar, RichText, ScrollArea, TextureHandle};
use infinity_desktop::clipboard::{self, ClipEntry, ClipKind, CopyProgress};
use infinity_desktop::system;

const BG_COLOR: Color32 = Color32::from_rgb(18, 18, 22);
const CARD_BG: Color32 = Color32::from_rgb(28, 28, 36);
const CARD_BG_HOVER: Color32 = Color32::from_rgb(36, 36, 48);
const CARD_BORDER: Color32 = Color32::from_rgb(45, 45, 58);
const TEXT_MAIN: Color32 = Color32::from_rgb(240, 240, 245);
const TEXT_MUTED: Color32 = Color32::from_rgb(140, 140, 155);

struct ActiveCopy {
    progress: Arc<Mutex<CopyProgress>>,
    cancel: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
    op_name: String,
}

struct ClipboardApp {
    entries: Vec<ClipEntry>,
    search_query: String,
    textures: HashMap<String, TextureHandle>,
    last_reload: Instant,
    active_copy: Option<ActiveCopy>,
    status_msg: Option<(String, Instant)>,
    accent_color: Color32,
}

impl ClipboardApp {
    fn new(ctx: &egui::Context) -> Self {
        let accent_color = system::load_prefs().accent;

        let mut app = Self {
            entries: Vec::new(),
            search_query: String::new(),
            textures: HashMap::new(),
            last_reload: Instant::now(),
            active_copy: None,
            status_msg: None,
            accent_color,
        };
        app.reload(ctx);
        app
    }

    fn reload(&mut self, ctx: &egui::Context) {
        self.entries = clipboard::load();
        self.last_reload = Instant::now();
        self.preload_textures(ctx);
    }

    fn preload_textures(&mut self, ctx: &egui::Context) {
        for entry in &self.entries {
            if entry.kind == ClipKind::Image && !self.textures.contains_key(&entry.id) {
                if let Ok(bytes) = clipboard::read_blob(entry) {
                    if let Some(color_image) = load_image_bytes(&bytes) {
                        let handle = ctx.load_texture(
                            format!("clip_img_{}", entry.id),
                            color_image,
                            egui::TextureOptions::LINEAR,
                        );
                        self.textures.insert(entry.id.clone(), handle);
                    }
                }
            }
        }
    }

    fn get_downloads_dir() -> PathBuf {
        if let Ok(home) = env::var("HOME") {
            PathBuf::from(home).join("Downloads")
        } else {
            PathBuf::from("./Downloads")
        }
    }

    fn start_copy_or_move(&mut self, entry: &ClipEntry, move_files: bool) {
        let dest = Self::get_downloads_dir();
        if let Err(e) = fs::create_dir_all(&dest) {
            self.status_msg = Some((format!("Failed to create Downloads dir: {}", e), Instant::now()));
            return;
        }

        let progress = Arc::new(Mutex::new(CopyProgress::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let files = entry.files.clone();

        let progress_clone = Arc::clone(&progress);
        let cancel_clone = Arc::clone(&cancel);
        let dest_clone = dest.clone();

        let handle = std::thread::spawn(move || {
            let _ = clipboard::copy_files_async(
                files,
                dest_clone,
                move_files,
                progress_clone,
                cancel_clone,
            );
        });

        let op_name = if move_files {
            "Moving to Downloads..."
        } else {
            "Copying to Downloads..."
        };

        self.active_copy = Some(ActiveCopy {
            progress,
            cancel,
            handle: Some(handle),
            op_name: op_name.to_string(),
        });
    }

    fn check_copy_progress(&mut self, ctx: &egui::Context) {
        if let Some(ref mut copy) = self.active_copy {
            let finished = if let Some(ref handle) = copy.handle {
                handle.is_finished()
            } else {
                true
            };

            if finished {
                if let Some(handle) = copy.handle.take() {
                    let _ = handle.join();
                }
                let is_canceled = copy.cancel.load(Ordering::SeqCst);
                if is_canceled {
                    self.status_msg = Some(("Operation canceled".to_string(), Instant::now()));
                } else {
                    self.status_msg = Some(("Operation completed successfully".to_string(), Instant::now()));
                }
                self.active_copy = None;
                self.reload(ctx);
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }

    fn filtered_entries(&self) -> Vec<&ClipEntry> {
        let q = self.search_query.trim().to_lowercase();
        let mut pinned = Vec::new();
        let mut unpinned = Vec::new();

        for entry in &self.entries {
            let matches = if q.is_empty() {
                true
            } else {
                entry.preview.to_lowercase().contains(&q)
                    || entry.files.iter().any(|f| f.to_lowercase().contains(&q))
            };

            if matches {
                if entry.pinned {
                    pinned.push(entry);
                } else {
                    unpinned.push(entry);
                }
            }
        }

        pinned.sort_by(|a, b| b.created.cmp(&a.created));
        unpinned.sort_by(|a, b| b.created.cmp(&a.created));

        pinned.into_iter().chain(unpinned).collect()
    }
}

impl eframe::App for ClipboardApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }

        if self.active_copy.is_none() && self.last_reload.elapsed() > Duration::from_secs(1) {
            self.reload(ctx);
        }

        self.check_copy_progress(ctx);

        let mut style = (*ctx.style()).clone();
        for w in [
            &mut style.visuals.widgets.noninteractive,
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
            &mut style.visuals.widgets.open,
        ] {
            w.rounding = egui::Rounding::same(12.0);
        }
        style.visuals.window_rounding = egui::Rounding::same(18.0);
        style.visuals.menu_rounding = egui::Rounding::same(18.0);
        ctx.set_style(style);

        let custom_frame = Frame::none()
            .fill(BG_COLOR)
            .inner_margin(egui::Margin::same(12.0));

        egui::CentralPanel::default().frame(custom_frame).show(ctx, |ui| {
            Frame::none()
                .fill(Color32::from_rgba_unmultiplied(28, 32, 44, 242))
                .rounding(egui::Rounding::same(20.0))
                .stroke(egui::Stroke::new(1.0_f32, Color32::from_white_alpha(42)))
                .shadow(egui::Shadow {
                    offset: egui::Vec2::new(0.0, 6.0),
                    blur: 18.0,
                    spread: 0.0,
                    color: Color32::from_black_alpha(90),
                })
                .inner_margin(egui::Margin::same(14.0))
                .show(ui, |ui| {
            render_header(ui, self, ctx);
            ui.add_space(8.0);

            if let Some(ref copy) = self.active_copy {
                render_copy_progress(ui, copy, &self.accent_color);
                ui.add_space(8.0);
            }

            if let Some((msg, created)) = &self.status_msg {
                if created.elapsed() < Duration::from_secs(4) {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(msg).color(self.accent_color).size(13.0));
                    });
                    ui.add_space(4.0);
                }
            }

            ui.separator();
            ui.add_space(4.0);

            render_content_list(ui, self, ctx);

            ui.add_space(4.0);
            ui.separator();
            render_footer(ui);
            });
        });
    }
}

fn render_header(ui: &mut egui::Ui, app: &mut ClipboardApp, ctx: &egui::Context) {
    ui.horizontal(|ui| {
        ui.heading(RichText::new("Clipboard").color(TEXT_MAIN).strong());
        ui.add_space(6.0);
        ui.label(
            RichText::new("Win+V")
                .size(11.0)
                .color(TEXT_MUTED)
                .background_color(Color32::from_rgb(38, 38, 50)),
        );
    });

    ui.add_space(6.0);

    ui.horizontal(|ui| {
        let search_box = egui::TextEdit::singleline(&mut app.search_query)
            .hint_text("Search history...")
            .desired_width(260.0);
        ui.add(search_box);

        if ui.button(RichText::new("Clear Unpinned").color(TEXT_MAIN)).clicked() {
            clipboard::clear_unpinned();
            app.reload(ctx);
        }

        if ui.button(RichText::new("Refresh").color(TEXT_MAIN)).clicked() {
            app.reload(ctx);
        }
    });
}

fn render_copy_progress(ui: &mut egui::Ui, copy: &ActiveCopy, accent: &Color32) {
    Frame::none()
        .fill(CARD_BG)
        .rounding(14.0)
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&copy.op_name).color(TEXT_MAIN).strong());
                if ui.button(RichText::new("Cancel").color(Color32::from_rgb(230, 80, 80))).clicked() {
                    copy.cancel.store(true, Ordering::SeqCst);
                }
            });

            if let Ok(prog) = copy.progress.lock() {
                let frac = if prog.total > 0 {
                    prog.done as f32 / prog.total as f32
                } else {
                    0.0
                };

                let copied_mb = prog.done as f64 / 1_048_576.0;
                let total_mb = prog.total as f64 / 1_048_576.0;
                let text = format!("{:.1} / {:.1} MB", copied_mb, total_mb);

                ui.add(ProgressBar::new(frac).text(text).fill(*accent));
            }
        });
}

fn render_content_list(ui: &mut egui::Ui, app: &mut ClipboardApp, ctx: &egui::Context) {
    let filtered: Vec<ClipEntry> = app.filtered_entries().into_iter().cloned().collect();

    if filtered.is_empty() {
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            ui.label(RichText::new("No clipboard items found").color(TEXT_MUTED).size(15.0));
        });
        return;
    }

    ScrollArea::vertical()
        .auto_shrink([false; 2])
        .show(ui, |ui| {
            let mut action_toggle_pin = None;
            let mut action_remove = None;
            let mut action_copy_entry = None;
            let mut action_copy_to_dl = None;
            let mut action_move_to_dl = None;

            for entry in &filtered {
                let card_frame = Frame::none()
                    .fill(Color32::from_rgba_unmultiplied(34, 38, 52, 235))
                    .rounding(14.0)
                    .stroke(egui::Stroke::new(1.0, CARD_BORDER))
                    .inner_margin(10.0);

                let res = card_frame.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let kind_str = match entry.kind {
                            ClipKind::Text => "Text",
                            ClipKind::Image => "Image",
                            ClipKind::Files => "Files",
                        };
                        ui.label(
                            RichText::new(kind_str)
                                .size(11.0)
                                .color(app.accent_color)
                                .strong(),
                        );

                        if entry.pinned {
                            ui.label(RichText::new("📌 Pinned").size(11.0).color(Color32::from_rgb(240, 200, 80)));
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let time_str = format_relative_time(entry.created);
                            ui.label(RichText::new(time_str).size(11.0).color(TEXT_MUTED));
                        });
                    });

                    ui.add_space(4.0);

                    match entry.kind {
                        ClipKind::Text => {
                            let mut preview = entry.preview.as_str();
                            let lines: Vec<&str> = preview.lines().take(4).collect();
                            let truncated = lines.join("\n");
                            ui.label(RichText::new(&truncated).color(TEXT_MAIN).size(13.0));
                        }
                        ClipKind::Image => {
                            if let Some(tex) = app.textures.get(&entry.id) {
                                let max_size = egui::vec2(200.0, 120.0);
                                let tex_size = tex.size_vec2();
                                let scale = (max_size.x / tex_size.x).min(max_size.y / tex_size.y).min(1.0);
                                ui.image((tex.id(), tex_size * scale));
                            } else {
                                ui.label(RichText::new("[Image Preview]").color(TEXT_MUTED));
                            }
                        }
                        ClipKind::Files => {
                            let file_count = entry.files.len();
                            let max_show = 5;
                            for file in entry.files.iter().take(max_show) {
                                ui.label(
                                    RichText::new(format!("📄 {}", file))
                                        .color(TEXT_MAIN)
                                        .size(12.0),
                                );
                            }
                            if file_count > max_show {
                                ui.label(
                                    RichText::new(format!("...and {} more files", file_count - max_show))
                                        .color(TEXT_MUTED)
                                        .size(11.0),
                                );
                            }
                            let mb = entry.size as f64 / 1_048_576.0;
                            ui.label(RichText::new(format!("Total Size: {:.2} MB", mb)).color(TEXT_MUTED).size(11.0));
                        }
                    }

                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        match entry.kind {
                            ClipKind::Text | ClipKind::Image => {
                                if ui.button(RichText::new("Copy").color(TEXT_MAIN)).clicked() {
                                    action_copy_entry = Some(entry.clone());
                                }
                            }
                            ClipKind::Files => {
                                if ui.button(RichText::new("Copy Files").color(TEXT_MAIN)).clicked() {
                                    action_copy_entry = Some(entry.clone());
                                }
                                if ui.button(RichText::new("Copy to Downloads").color(TEXT_MAIN)).clicked() {
                                    action_copy_to_dl = Some(entry.clone());
                                }
                                if ui.button(RichText::new("Move to Downloads").color(TEXT_MAIN)).clicked() {
                                    action_move_to_dl = Some(entry.clone());
                                }
                            }
                        }

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(RichText::new("Delete").color(Color32::from_rgb(220, 70, 70))).clicked() {
                                action_remove = Some(entry.id.clone());
                            }
                            let pin_label = if entry.pinned { "Unpin" } else { "Pin" };
                            if ui.button(RichText::new(pin_label).color(TEXT_MAIN)).clicked() {
                                action_toggle_pin = Some(entry.id.clone());
                            }
                        });
                    });
                });

                if matches!(entry.kind, ClipKind::Text | ClipKind::Image) {
                    if res.response.interact(egui::Sense::click()).clicked() {
                        action_copy_entry = Some(entry.clone());
                    }
                }

                ui.add_space(6.0);
            }

            if let Some(entry) = action_copy_entry {
                clipboard::copy_entry_to_clipboard(&entry);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if let Some(entry) = action_copy_to_dl {
                app.start_copy_or_move(&entry, false);
            }
            if let Some(entry) = action_move_to_dl {
                app.start_copy_or_move(&entry, true);
            }
            if let Some(id) = action_toggle_pin {
                let _ = clipboard::toggle_pin(&id);
                app.reload(ctx);
            }
            if let Some(id) = action_remove {
                clipboard::remove(&id);
                app.reload(ctx);
            }
        });
}

fn render_footer(ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("History stored locally • Secrets from password manager skipped")
                .size(10.5)
                .color(TEXT_MUTED),
        );
    });
}

fn format_relative_time(created_unix: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if created_unix == 0 || now < created_unix {
        return "just now".to_string();
    }
    let diff = now - created_unix;
    if diff < 60 {
        "just now".to_string()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86400)
    }
}

fn load_image_bytes(bytes: &[u8]) -> Option<ColorImage> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let pixels = img.into_raw();
    Some(ColorImage::from_rgba_unmultiplied(size, &pixels))
}

fn main() -> Result<(), eframe::Error> {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|arg| arg == "--capture-once") {
        clipboard::capture_once();
        return Ok(());
    }
    if args.iter().any(|arg| arg == "--daemon") {
        clipboard::daemon();
        return Ok(());
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Clipboard")
            .with_app_id("infinity-clipboard")
            .with_inner_size([520.0, 640.0])
            .with_resizable(true),
        ..Default::default()
    };

    eframe::run_native(
        "Clipboard",
        options,
        Box::new(|cc| Ok(Box::new(ClipboardApp::new(&cc.egui_ctx)))),
    )
}
