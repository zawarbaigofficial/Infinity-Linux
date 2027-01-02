use eframe::egui;
use infinity_desktop::clipboard::{fnv1a, mark_skip_hash};
use infinity_desktop::system;
use infinity_desktop::vault::{self, Entry, Vault, VaultError};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

const BG_COLOR: egui::Color32 = egui::Color32::from_rgb(18, 18, 20);
const PANEL_COLOR: egui::Color32 = egui::Color32::from_rgb(26, 26, 30);
const CARD_COLOR: egui::Color32 = egui::Color32::from_rgb(35, 35, 40);
const TEXT_COLOR: egui::Color32 = egui::Color32::from_rgb(240, 240, 245);
const MUTED_COLOR: egui::Color32 = egui::Color32::from_rgb(140, 140, 150);
const ERROR_COLOR: egui::Color32 = egui::Color32::from_rgb(235, 87, 87);
const SUCCESS_COLOR: egui::Color32 = egui::Color32::from_rgb(47, 191, 113);

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppState {
    CreateVault,
    Locked,
    Unlocked,
}

struct PasswordApp {
    state: AppState,
    accent: egui::Color32,
    vault: Option<Vault>,
    master_password: String,
    confirm_password: String,
    lock_error: Option<String>,
    search_query: String,
    selected_entry_id: Option<String>,
    editing_entry: Option<Entry>,
    show_password: bool,
    show_master: bool,
    status_msg: Option<(String, Instant)>,
    last_interaction: Instant,
    gen_len: usize,
    gen_lower: bool,
    gen_upper: bool,
    gen_digits: bool,
    gen_symbols: bool,
    gen_passphrase: bool,
    gen_preview: String,
    show_generator: bool,
    csv_confirm_plain: bool,
    import_csv_path: String,
    import_enc_path: String,
    import_enc_pw: String,
    totp_ticker: Instant,
    _clip_tx: Sender<Vec<u8>>,
    clip_rx: Receiver<Vec<u8>>,
}

fn secure_clear(s: &mut String) {
    unsafe {
        let vec = s.as_mut_vec();
        for b in vec.iter_mut() {
            *b = 0;
        }
    }
    s.clear();
}

fn copy_to_clipboard_secure(secret: &[u8], tx: &Sender<Vec<u8>>) {
    let hash = fnv1a(secret);
    mark_skip_hash(hash);

    if let Ok(mut child) = Command::new("wl-copy")
        .arg("--sensitive")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(secret);
        }
    }

    let _ = tx.send(secret.to_vec());
}

impl Default for PasswordApp {
    fn default() -> Self {
        let prefs = system::load_prefs();
        let accent = prefs.accent;
        let state = if vault::vault_exists() {
            AppState::Locked
        } else {
            AppState::CreateVault
        };

        let (clip_tx, clip_rx) = mpsc::channel();

        let mut app = Self {
            state,
            accent,
            vault: None,
            master_password: String::new(),
            confirm_password: String::new(),
            lock_error: None,
            search_query: String::new(),
            selected_entry_id: None,
            editing_entry: None,
            show_password: false,
            show_master: false,
            status_msg: None,
            last_interaction: Instant::now(),
            gen_len: 16,
            gen_lower: true,
            gen_upper: true,
            gen_digits: true,
            gen_symbols: true,
            gen_passphrase: false,
            gen_preview: String::new(),
            show_generator: false,
            csv_confirm_plain: false,
            import_csv_path: PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join("Downloads")
                .join("infinity-passwords.csv")
                .to_string_lossy()
                .to_string(),
            import_enc_path: String::new(),
            import_enc_pw: String::new(),
            totp_ticker: Instant::now(),
            _clip_tx: clip_tx,
            clip_rx,
        };
        app.regenerate_preview();
        app
    }
}

impl PasswordApp {
    fn set_status(&mut self, msg: impl Into<String>) {
        self.status_msg = Some((msg.into(), Instant::now()));
    }

    fn regenerate_preview(&mut self) {
        if self.gen_passphrase {
            self.gen_preview = vault::generate_passphrase(4);
        } else {
            self.gen_preview = vault::generate_password(
                self.gen_len,
                self.gen_lower,
                self.gen_upper,
                self.gen_digits,
                self.gen_symbols,
            );
        }
    }

    fn lock_vault(&mut self) {
        if let Some(mut v) = self.vault.take() {
            v.entries.clear();
        }
        secure_clear(&mut self.master_password);
        secure_clear(&mut self.confirm_password);
        self.selected_entry_id = None;
        self.editing_entry = None;
        self.state = AppState::Locked;
        self.set_status("Vault locked securely.");
    }
}

impl eframe::App for PasswordApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {

        if ctx.input(|i| !i.keys_down.is_empty() || !i.pointer.any_click() == false) {
            self.last_interaction = Instant::now();
        }

        if self.state == AppState::Unlocked {
            if self.last_interaction.elapsed() > Duration::from_secs(300) {
                self.lock_vault();
            }
        }

        while let Ok(secret_bytes) = self.clip_rx.try_recv() {
            let tx_clone = self._clip_tx.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(30));
                if let Ok(output) = Command::new("wl-paste").arg("--no-newline").output() {
                    let current_hash = fnv1a(&output.stdout);
                    let target_hash = fnv1a(&secret_bytes);
                    if current_hash == target_hash {
                        let _ = Command::new("wl-copy").arg("--clear").status();
                    }
                }
                let _ = tx_clone;
            });
        }

        if self.totp_ticker.elapsed() > Duration::from_secs(1) {
            self.totp_ticker = Instant::now();
            ctx.request_repaint();
        }

        if let Some((_, time)) = &self.status_msg {
            if time.elapsed() > Duration::from_secs(5) {
                self.status_msg = None;
            } else {
                ctx.request_repaint();
            }
        }

        let mut visuals = egui::Visuals::dark();
        visuals.dark_mode = true;
        visuals.override_text_color = Some(TEXT_COLOR);
        visuals.window_fill = BG_COLOR;
        visuals.panel_fill = egui::Color32::from_rgba_unmultiplied(PANEL_COLOR.r(), PANEL_COLOR.g(), PANEL_COLOR.b(), 242);
        visuals.window_rounding = egui::Rounding::same(18.0);
        visuals.menu_rounding = egui::Rounding::same(18.0);
        visuals.widgets.noninteractive.bg_fill = CARD_COLOR;
        visuals.widgets.inactive.bg_fill = CARD_COLOR;
        visuals.widgets.hovered.bg_fill =
            egui::Color32::from_rgb(45, 45, 55);
        visuals.widgets.active.bg_fill = self.accent;
        visuals.widgets.noninteractive.rounding = egui::Rounding::same(12.0);
        visuals.widgets.inactive.rounding = egui::Rounding::same(12.0);
        visuals.widgets.hovered.rounding = egui::Rounding::same(12.0);
        visuals.widgets.active.rounding = egui::Rounding::same(12.0);
        visuals.widgets.open.rounding = egui::Rounding::same(12.0);
        visuals.selection.bg_fill = egui::Color32::from_rgba_unmultiplied(
            self.accent.r(),
            self.accent.g(),
            self.accent.b(),
            90,
        );
        visuals.selection.stroke = egui::Stroke::new(
            1.0_f32,
            egui::Color32::from_rgba_unmultiplied(
                self.accent.r(),
                self.accent.g(),
                self.accent.b(),
                150,
            ),
        );
        ctx.set_visuals(visuals);

        egui::CentralPanel::default().show(ctx, |ui| {
            match self.state {
                AppState::CreateVault => {
                    ui.centered_and_justified(|ui| {
                        ui.vertical(|ui| {
                            ui.set_max_width(380.0);
                            ui.heading("Create Password Vault");
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new(
                                    "Warning: There is NO recovery option if you forget your master password.",
                                )
                                .color(ERROR_COLOR)
                                .size(13.0),
                            );
                            ui.add_space(16.0);

                            ui.label("Master Password");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.master_password)
                                    .password(!self.show_master),
                            );

                            ui.label("Confirm Password");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.confirm_password)
                                    .password(!self.show_master),
                            );

                            ui.checkbox(&mut self.show_master, "Show password");

                            if !self.master_password.is_empty() {
                                let (score, desc) = vault::strength(&self.master_password);
                                let color = match score {
                                    0..=1 => ERROR_COLOR,
                                    2..=3 => egui::Color32::YELLOW,
                                    _ => SUCCESS_COLOR,
                                };
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.label("Strength:");
                                    ui.label(egui::RichText::new(desc).color(color));
                                });
                            }

                            if let Some(err) = &self.lock_error {
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new(err).color(ERROR_COLOR));
                            }

                            ui.add_space(16.0);
                            if ui
                                .add_sized(
                                    [380.0, 32.0],
                                    egui::Button::new("Create Vault"),
                                )
                                .clicked()
                            {
                                if self.master_password != self.confirm_password {
                                    self.lock_error = Some("Passwords do not match".into());
                                } else if self.master_password.is_empty() {
                                    self.lock_error = Some("Password cannot be empty".into());
                                } else {
                                    match vault::create(&self.master_password) {
                                        Ok(v) => {
                                            self.vault = Some(v);
                                            self.state = AppState::Unlocked;
                                            self.lock_error = None;
                                            self.set_status("Vault created successfully.");
                                        }
                                        Err(e) => {
                                            self.lock_error = Some(format!("{:?}", e));
                                        }
                                    }
                                }
                            }
                        });
                    });
                }
                AppState::Locked => {
                    ui.centered_and_justified(|ui| {
                        ui.vertical(|ui| {
                            ui.set_max_width(320.0);
                            ui.heading("Unlock Vault");
                            ui.add_space(16.0);

                            ui.label("Master Password");
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.master_password)
                                    .password(!self.show_master),
                            );
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                if let Ok(v) = vault::unlock(&self.master_password) {
                                    self.vault = Some(v);
                                    self.state = AppState::Unlocked;
                                    self.lock_error = None;
                                    self.set_status("Vault unlocked.");
                                } else {
                                    self.lock_error = Some("Incorrect master password".into());
                                }
                            }

                            ui.checkbox(&mut self.show_master, "Show password");

                            if let Some(err) = &self.lock_error {
                                ui.add_space(4.0);
                                ui.label(egui::RichText::new(err).color(ERROR_COLOR));
                            }

                            ui.add_space(16.0);
                            if ui
                                .add_sized([320.0, 32.0], egui::Button::new("Unlock"))
                                .clicked()
                            {
                                match vault::unlock(&self.master_password) {
                                    Ok(v) => {
                                        self.vault = Some(v);
                                        self.state = AppState::Unlocked;
                                        self.lock_error = None;
                                        self.set_status("Vault unlocked.");
                                    }
                                    Err(_) => {
                                        self.lock_error = Some("Incorrect master password".into());
                                    }
                                }
                            }

                            ui.add_space(16.0);
                            ui.separator();
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new("Import Existing Backup").size(12.0).color(MUTED_COLOR));
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut self.import_enc_path).hint_text("Backup path"));
                            });
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut self.import_enc_pw).password(true).hint_text("Backup password"));
                            });
                            if ui.button("Unlock from Backup").clicked() {
                                match vault::unlock_from(std::path::Path::new(&self.import_enc_path), &self.import_enc_pw) {
                                    Ok(v) => {
                                        self.vault = Some(v);
                                        self.master_password = self.import_enc_pw.clone();
                                        self.state = AppState::Unlocked;
                                        self.lock_error = None;
                                        self.set_status("Vault unlocked from backup.");
                                    }
                                    Err(e) => {
                                        self.lock_error = Some(format!("Import error: {:?}", e));
                                    }
                                }
                            }
                        });
                    });
                }
                AppState::Unlocked => {
                    let mut do_lock = false;
                    let mut do_save = false;
                    let mut do_export_backup = false;
                    let mut do_export_csv = false;
                    let mut do_import_csv = false;

                    egui::TopBottomPanel::top("top_bar")
                        .frame(
                            egui::Frame::none()
                                .fill(egui::Color32::from_rgba_unmultiplied(30, 34, 48, 242))
                                .rounding(egui::Rounding::same(16.0))
                                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(36)))
                                .inner_margin(egui::Margin::symmetric(12.0, 8.0)),
                        )
                        .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            if ui.button("Lock now").clicked() {
                                do_lock = true;
                            }
                            if ui.button("Export Backup").clicked() {
                                do_export_backup = true;
                            }
                            ui.separator();
                            if ui.button("Export CSV").clicked() {
                                do_export_csv = true;
                            }
                            ui.checkbox(&mut self.csv_confirm_plain, "I understand plain text");
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.add(egui::TextEdit::singleline(&mut self.import_csv_path).desired_width(180.0));
                                if ui.button("Import CSV").clicked() {
                                    do_import_csv = true;
                                }
                            });

                            if let Some((msg, _)) = &self.status_msg {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(egui::RichText::new(msg).color(SUCCESS_COLOR));
                                });
                            }
                        });
                    });

                    if do_lock {
                        self.lock_vault();
                        return;
                    }

                    if do_export_backup {
                        if let Some(v) = &self.vault {
                            let path = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join("Downloads")
                                .join("infinity-vault-backup.enc");
                            match v.save_to(&path, &self.master_password) {
                                Ok(_) => self.set_status(format!("Backup saved to {:?}", path)),
                                Err(e) => self.set_status(format!("Export error: {:?}", e)),
                            }
                        }
                    }

                    if do_export_csv {
                        if !self.csv_confirm_plain {
                            self.set_status("Check 'I understand plain text' to export CSV.");
                        } else if let Some(v) = &self.vault {
                            let csv_data = v.export_csv();
                            let path = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join("Downloads")
                                .join("infinity-passwords.csv");
                            if std::fs::write(&path, csv_data).is_ok() {
                                #[cfg(unix)]
                                {
                                    use std::os::unix::fs::PermissionsExt;
                                    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
                                }
                                self.set_status(format!("CSV exported to {:?}", path));
                            } else {
                                self.set_status("Failed to write CSV file.");
                            }
                        }
                    }

                    if do_import_csv {
                        if let Some(v) = &mut self.vault {
                            if let Ok(contents) = std::fs::read_to_string(&self.import_csv_path) {
                                let count = v.import_csv(&contents);
                                do_save = true;
                                self.set_status(format!("Imported {} entries from CSV.", count));
                            } else {
                                self.set_status("Failed to read CSV import file.");
                            }
                        }
                    }

                    if do_save {
                        if let Some(v) = &self.vault {
                            let _ = v.save(&self.master_password);
                        }
                    }

                    egui::SidePanel::left("entries_list_panel")
                        .resizable(false)
                        .exact_width(300.0)
                        .frame(
                            egui::Frame::none()
                                .fill(egui::Color32::from_rgba_unmultiplied(30, 34, 48, 242))
                                .rounding(egui::Rounding::same(16.0))
                                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(36)))
                                .inner_margin(egui::Margin::same(10.0)),
                        )
                        .show(ctx, |ui| {
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.search_query)
                                        .hint_text("Search entries...")
                                        .desired_width(ui.available_width() - 50.0),
                                );
                                if ui.button("+ Add").clicked() {
                                    let now = std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .unwrap_or_default()
                                        .as_secs();
                                    let new_entry = Entry {
                                        id: format!("entry-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)),
                                        title: "New Entry".into(),
                                        username: "".into(),
                                        password: "".into(),
                                        url: "".into(),
                                        notes: "".into(),
                                        tags: String::new(),
                                        totp_secret: String::new(),
                                        created: now,
                                        modified: now,
                                    };
                                    self.selected_entry_id = Some(new_entry.id.clone());
                                    self.editing_entry = Some(new_entry);
                                }
                            });
                            ui.add_space(4.0);
                            ui.separator();

                            egui::ScrollArea::vertical().show(ui, |ui| {
                                if let Some(v) = &self.vault {
                                    let query = self.search_query.to_lowercase();
                                    let entries: Vec<Entry> = v.entries
                                        .iter()
                                        .filter(|e| {
                                            query.is_empty()
                                                || e.title.to_lowercase().contains(&query)
                                                || e.username.to_lowercase().contains(&query)
                                        })
                                        .cloned()
                                        .collect();

                                    for entry in entries {
                                        let is_selected = self.selected_entry_id.as_deref() == Some(&entry.id);
                                        let resp = ui.selectable_label(
                                            is_selected,
                                            format!("{}\n{}", entry.title, entry.username),
                                        );
                                        if resp.clicked() {
                                            self.selected_entry_id = Some(entry.id.clone());
                                            self.editing_entry = Some(entry.clone());
                                            self.show_generator = false;
                                        }
                                        ui.add_space(2.0);
                                    }
                                }
                            });
                        });

                    egui::CentralPanel::default().show(ctx, |ui| {
                        if let Some(mut entry) = self.editing_entry.take() {
                            let tx_clip = self._clip_tx.clone();

                            egui::ScrollArea::vertical().show(ui, |ui| {
                                ui.heading("Entry Details");
                                ui.add_space(8.0);

                                ui.label("Title");
                                ui.text_edit_singleline(&mut entry.title);

                                ui.label("Username");
                                ui.text_edit_singleline(&mut entry.username);

                                ui.label("Password");
                                ui.horizontal(|ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut entry.password)
                                            .password(!self.show_password)
                                            .desired_width(ui.available_width() - 150.0),
                                    );
                                    if ui.button(if self.show_password { "Hide" } else { "Show" }).clicked() {
                                        self.show_password = !self.show_password;
                                    }
                                    if ui.button("Generate").clicked() {
                                        self.show_generator = !self.show_generator;
                                    }
                                });

                                if self.show_generator {
                                    ui.group(|ui| {
                                        ui.label(egui::RichText::new("Password Generator").strong());
                                        ui.horizontal(|ui| {
                                            ui.label(format!("Length: {}", self.gen_len));
                                            if ui.add(egui::Slider::new(&mut self.gen_len, 8..=64)).changed() {
                                                self.regenerate_preview();
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            if ui.checkbox(&mut self.gen_lower, "a-z").changed() { self.regenerate_preview(); }
                                            if ui.checkbox(&mut self.gen_upper, "A-Z").changed() { self.regenerate_preview(); }
                                            if ui.checkbox(&mut self.gen_digits, "0-9").changed() { self.regenerate_preview(); }
                                            if ui.checkbox(&mut self.gen_symbols, "!@#").changed() { self.regenerate_preview(); }
                                        });
                                        if ui.checkbox(&mut self.gen_passphrase, "Passphrase Mode").changed() {
                                            self.regenerate_preview();
                                        }
                                        ui.horizontal(|ui| {
                                            ui.label(egui::RichText::new(&self.gen_preview).monospace());
                                            if ui.button("Use").clicked() {
                                                entry.password = self.gen_preview.clone();
                                                self.show_generator = false;
                                            }
                                            if ui.button("Refresh").clicked() {
                                                self.regenerate_preview();
                                            }
                                        });
                                    });
                                }

                                ui.label("URL");
                                ui.text_edit_singleline(&mut entry.url);

                                ui.label("Notes");
                                ui.add(egui::TextEdit::multiline(&mut entry.notes).desired_rows(3));

                                let mut tags_str = entry.tags.clone();
                                ui.label("Tags (comma separated)");
                                if ui.text_edit_singleline(&mut tags_str).changed() {
                                    entry.tags = tags_str.clone();
                                }

                                ui.label("TOTP Secret");
                                let mut totp_sec_str = entry.totp_secret.clone();
                                if ui.text_edit_singleline(&mut totp_sec_str).changed() {
                                    entry.totp_secret = totp_sec_str.clone();
                                }

                                if !entry.totp_secret.is_empty() { let secret = &entry.totp_secret;
                                    let now_unix = std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .unwrap_or_default()
                                        .as_secs();
                                    if let Some((code, rem)) = vault::totp_code(secret, now_unix) {
                                        ui.horizontal(|ui| {
                                            ui.label(format!("TOTP Code: {}", code));
                                            ui.label(egui::RichText::new(format!("({}s)", rem)).color(MUTED_COLOR));
                                        });
                                    } else {
                                        ui.label(egui::RichText::new("Invalid TOTP secret").color(ERROR_COLOR));
                                    }
                                }

                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Save Entry").clicked() {
                                        if let Some(v) = &mut self.vault {
                                            let now = std::time::SystemTime::now()
                                                .duration_since(std::time::UNIX_EPOCH)
                                                .unwrap_or_default()
                                                .as_secs();
                                            entry.modified = now;

                                            if let Some(pos) = v.entries.iter().position(|e| e.id == entry.id) {
                                                v.entries[pos] = entry.clone();
                                            } else {
                                                v.entries.push(entry.clone());
                                            }
                                            let _ = v.save(&self.master_password);
                                            self.set_status("Entry saved.");
                                        }
                                    }

                                    if ui.button("Delete").clicked() {
                                        if let Some(v) = &mut self.vault {
                                            v.entries.retain(|e| e.id != entry.id);
                                            let _ = v.save(&self.master_password);
                                            self.set_status("Entry deleted.");
                                            self.selected_entry_id = None;
                                            self.editing_entry = None;
                                        }
                                    }
                                });

                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    if ui.button("Copy Username").clicked() {
                                        copy_to_clipboard_secure(entry.username.as_bytes(), &tx_clip);
                                        self.set_status("Username copied (auto-clears in 30s).");
                                    }
                                    if ui.button("Copy Password").clicked() {
                                        copy_to_clipboard_secure(entry.password.as_bytes(), &tx_clip);
                                        self.set_status("Password copied (auto-clears in 30s).");
                                    }
                                    if ui.button("Copy for autofill (Ctrl+V)").clicked() {
                                        copy_to_clipboard_secure(entry.password.as_bytes(), &tx_clip);
                                        self.set_status("Password copied. Press Ctrl+V in target app.");
                                    }
                                });
                            });
                            if self.selected_entry_id.is_some() && self.editing_entry.is_none() {
                                self.editing_entry = Some(entry);
                            }
                        } else {
                            ui.centered_and_justified(|ui| {
                                ui.label(egui::RichText::new("Select or create an entry").color(MUTED_COLOR));
                            });
                        }
                    });
                }
            }
        });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.lock_vault();
    }
}

fn main() -> Result<(), eframe::Error> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 640.0])
            .with_title("Passwords")
            .with_app_id("infinity-passwords"),
        ..Default::default()
    };
    eframe::run_native(
        "Passwords",
        options,
        Box::new(|_| Ok(Box::<PasswordApp>::default() as Box<dyn eframe::App>)),
    )
}
