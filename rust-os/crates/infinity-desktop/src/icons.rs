// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Infinity OS Contributors
//! App icon and wallpaper loading for the Infinity desktop shell.
//!
//! Icons come from the original PNG artwork installed on the system (Brave,
//! GNOME Software, Infinity File Manager, Infinity Task Manager, ...) and fall
//! back to the icons bundled in this crate. Every icon is resized with Lanczos3
//! to the exact pixel size it is drawn at before it becomes a texture. A plain
//! bilinear downscale of a 256-512 px texture looks blurred on the software
//! renderer; pre-sized textures stay sharp on the desktop, taskbar and menus.

use std::collections::HashMap;
use std::path::Path;

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconKind {
    Terminal,
    Files,
    Notepad,
    Brave,
    ThisPc,
    Network,
    Monitor,
    Software,
    Settings,
    Installer,
    Screenshot,
    Clipboard,
    Passwords,
    Trash,
    Generic,
}

const ICON_ROOTS: &[&str] = &[
    "/usr/share/icons/hicolor",
    "/usr/share/icons/Zorin",
    "/usr/share/icons/ZorinBlue-Dark",
    "/usr/share/icons/Adwaita",
    "/usr/share/icons/gnome",
];

const ICON_SIZES: &[&str] = &[
    "512x512", "256x256", "192x192", "128x128", "96x96", "64x64", "48x48", "32x32",
];

impl IconKind {
    pub fn slug(self) -> &'static str {
        match self {
            IconKind::Terminal => "terminal",
            IconKind::Files => "files",
            IconKind::Notepad => "notepad",
            IconKind::Brave => "brave",
            IconKind::ThisPc => "thispc",
            IconKind::Network => "network",
            IconKind::Monitor => "monitor",
            IconKind::Software => "software",
            IconKind::Settings => "settings",
            IconKind::Installer => "installer",
            IconKind::Screenshot => "screenshot",
            IconKind::Clipboard => "clipboard",
            IconKind::Passwords => "passwords",
            IconKind::Trash => "trash",
            IconKind::Generic => "generic",
        }
    }

    /// Icon names used by the system icon themes and `.desktop` entries.
    fn names(self) -> &'static [&'static str] {
        match self {
            IconKind::Terminal => &["infinity-terminal", "utilities-terminal"],
            IconKind::Files => &["infinity-file-manager", "system-file-manager", "org.gnome.Nautilus"],
            IconKind::Notepad => &["infinity-notepad"],
            IconKind::Brave => &["brave-browser", "brave"],
            IconKind::ThisPc => &["infinity-thispc", "computer"],
            IconKind::Network => &["infinity-network", "network-wireless"],
            IconKind::Monitor => &["infinity-task-manager", "utilities-system-monitor"],
            IconKind::Software => &["org.gnome.Software", "gnome-software", "software-store"],
            IconKind::Settings => &["infinity-settings", "org.gnome.Settings", "preferences-system"],
            IconKind::Screenshot => &["infinity-screenshot", "applets-screenshots", "org.gnome.Screenshot", "gnome-screenshot"],
            IconKind::Clipboard => &["infinity-clipboard", "edit-paste"],
            IconKind::Passwords => &["infinity-passwords", "dialog-password", "seahorse"],
            IconKind::Trash => &["infinity-trash", "user-trash-full", "user-trash"],
            IconKind::Installer | IconKind::Generic => &[],
        }
    }

    /// Icons compiled into the binary (used when no system icon exists).
    fn bundled(self) -> Option<&'static [u8]> {
        match self {
            IconKind::Terminal => Some(include_bytes!(concat!(env!("OUT_DIR"), "/infinity-terminal.png"))),
            IconKind::Files => Some(include_bytes!(concat!(env!("OUT_DIR"), "/files.png"))),
            IconKind::Notepad => Some(include_bytes!("../assets/notepad.png")),
            IconKind::Brave => Some(include_bytes!("../assets/brave.png")),
            IconKind::ThisPc => Some(include_bytes!("../assets/thispc.png")),
            IconKind::Network => Some(include_bytes!("../assets/network.png")),
            IconKind::Monitor => Some(include_bytes!("../assets/monitor.png")),
            IconKind::Software => Some(include_bytes!("../assets/software.png")),
            IconKind::Settings => Some(include_bytes!("../assets/settings.png")),
            IconKind::Screenshot => Some(include_bytes!("../assets/screenshot.png")),
            IconKind::Trash => Some(include_bytes!("../assets/trash.png")),
            IconKind::Installer | IconKind::Clipboard | IconKind::Passwords | IconKind::Generic => None,
        }
    }

    /// Keep our own bundled artwork for these instead of a system icon.
    // NOTE: Never install bundled PNGs under system icon names.
    fn prefers_bundled(self) -> bool {
        matches!(
            self,
            IconKind::Terminal
                | IconKind::Notepad
                | IconKind::ThisPc
                | IconKind::Network
                | IconKind::Screenshot
                | IconKind::Trash
                | IconKind::Files
        )
    }
}

fn icon_roots() -> Vec<String> {
    let home = crate::system::home_dir();
    let mut roots = Vec::new();

    // Hicolor and standard user/system theme directories
    let mut explicit_bases = vec![
        format!("{home}/.local/share/icons"),
        format!("{home}/.icons"),
        "/usr/share/icons".to_string(),
        "/usr/local/share/icons".to_string(),
        format!("{home}/.local/share/flatpak/exports/share/icons"),
        "/var/lib/flatpak/exports/share/icons".to_string(),
    ];

    if let Ok(xdg_data) = std::env::var("XDG_DATA_DIRS") {
        for d in xdg_data.split(':') {
            if d.starts_with('/') {
                explicit_bases.push(format!("{d}/icons"));
            }
        }
    }

    for base in explicit_bases {
        if !roots.contains(&format!("{base}/hicolor")) {
            roots.push(format!("{base}/hicolor"));
        }
        if let Ok(entries) = std::fs::read_dir(&base) {
            let mut sub_themes: Vec<String> = entries
                .flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.path().to_string_lossy().into_owned())
                .filter(|path| path != &format!("{base}/hicolor"))
                .collect();
            sub_themes.sort();
            for sub in sub_themes {
                if !roots.contains(&sub) {
                    roots.push(sub);
                }
            }
        }
    }

    for root in ICON_ROOTS {
        let s = root.to_string();
        if !roots.contains(&s) {
            roots.push(s);
        }
    }

    roots
}

fn find_icon_file(name: &str) -> Option<Vec<u8>> {
    let name = name.trim();
    if name.is_empty() {
        return None;
    }

    // Handle direct paths
    if name.contains('/') {
        if name.starts_with('/') {
            if let Ok(bytes) = std::fs::read(name) {
                if !bytes.is_empty() {
                    return Some(bytes);
                }
            }
        } else {
            let home = crate::system::home_dir();
            for base in [
                "/usr/share",
                "/usr/local/share",
                &format!("{home}/.local/share"),
                &home,
            ] {
                let path = format!("{base}/{name}");
                if let Ok(bytes) = std::fs::read(&path) {
                    if !bytes.is_empty() {
                        return Some(bytes);
                    }
                }
            }
        }
        return None;
    }

    // Build variants
    let mut variants = Vec::new();
    let mut add_variant = |v: String| {
        let v_clean = v.trim().to_string();
        if !v_clean.is_empty() && !variants.contains(&v_clean) {
            variants.push(v_clean.clone());
            let lower = v_clean.to_lowercase();
            if !variants.contains(&lower) {
                variants.push(lower.clone());
            }
            let normalized = lower.replace(['_', ' '], "-");
            if !variants.contains(&normalized) {
                variants.push(normalized);
            }
        }
    };

    let base_name = name
        .strip_suffix(".png")
        .or_else(|| name.strip_suffix(".svg"))
        .or_else(|| name.strip_suffix(".xpm"))
        .or_else(|| name.strip_suffix(".jpg"))
        .or_else(|| name.strip_suffix(".jpeg"))
        .unwrap_or(name);

    add_variant(name.to_string());
    if base_name != name {
        add_variant(base_name.to_string());
    }

    // Reverse-DNS progressive suffixes (org.mozilla.firefox -> mozilla.firefox -> firefox)
    let parts: Vec<&str> = base_name.split('.').collect();
    if parts.len() > 1 {
        for i in 1..parts.len() {
            add_variant(parts[i..].join("."));
        }
    }

    let roots = icon_roots();
    let subdirs = ["apps", "places", "devices", "categories", "status", "mimetypes"];
    let scalable_subdirs = ["apps", "places", "devices", "categories", "mimetypes"];

    // Search theme roots for each variant
    for v in &variants {
        for root in &roots {
            // Flatpak / direct root files
            for path in [
                format!("{root}/{v}.png"),
                format!("{root}/{v}.svg"),
                format!("{root}/hicolor/256x256/apps/{v}.png"),
                format!("{root}/hicolor/128x128/apps/{v}.png"),
                format!("{root}/hicolor/64x64/apps/{v}.png"),
                format!("{root}/hicolor/48x48/apps/{v}.png"),
                format!("{root}/hicolor/scalable/apps/{v}.svg"),
            ] {
                if let Ok(bytes) = std::fs::read(&path) {
                    if !bytes.is_empty() {
                        return Some(bytes);
                    }
                }
            }

            // Standard sizes
            for size in ICON_SIZES {
                for sub in subdirs {
                    let path = format!("{root}/{size}/{sub}/{v}.png");
                    if let Ok(bytes) = std::fs::read(&path) {
                        if !bytes.is_empty() {
                            return Some(bytes);
                        }
                    }
                }
            }

            // Scalable SVGs
            for sub in scalable_subdirs {
                let path = format!("{root}/scalable/{sub}/{v}.svg");
                if let Ok(bytes) = std::fs::read(&path) {
                    if !bytes.is_empty() {
                        return Some(bytes);
                    }
                }
            }
        }
    }

    // Pixmaps, Snap paths
    for v in &variants {
        for path in [
            format!("/usr/share/pixmaps/{v}.png"),
            format!("/usr/share/pixmaps/{v}.svg"),
            format!("/usr/share/pixmaps/{v}.xpm"),
            format!("/usr/share/pixmaps/{v}.jpg"),
            format!("/usr/share/icons/{v}.png"),
            format!("/snap/{v}/current/meta/gui/icon.png"),
            format!("/var/lib/snapd/desktop/icons/{v}.png"),
        ] {
            if let Ok(bytes) = std::fs::read(&path) {
                if !bytes.is_empty() {
                    return Some(bytes);
                }
            }
        }
    }

    None
}

fn desktop_icon_name(app_id: &str, title: &str) -> Option<String> {
    let id = app_id.trim().to_lowercase();
    let title_clean = title.trim().to_lowercase();

    let home = crate::system::home_dir();
    let mut dirs = vec![
        format!("{home}/.local/share/applications"),
        "/usr/share/applications".to_string(),
        "/usr/local/share/applications".to_string(),
        "/var/lib/flatpak/exports/share/applications".to_string(),
        format!("{home}/.local/share/flatpak/exports/share/applications"),
        "/var/lib/snapd/desktop/applications".to_string(),
    ];

    if let Ok(xdg_data_home) = std::env::var("XDG_DATA_HOME") {
        dirs.push(format!("{xdg_data_home}/applications"));
    }
    if let Ok(xdg_data_dirs) = std::env::var("XDG_DATA_DIRS") {
        for d in xdg_data_dirs.split(':') {
            if d.starts_with('/') {
                dirs.push(format!("{d}/applications"));
            }
        }
    }

    let mut best_icon: Option<String> = None;
    let mut best_priority = 0; // 4: exact stem, 3: exact wmclass, 2: exact title, 1: partial stem

    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().map(|e| e != "desktop").unwrap_or(true) {
                continue;
            }

            let stem = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();

            // Quick check if file is worth reading completely based on stem
            let is_stem_match = !id.is_empty() && stem == id;
            let is_partial_match = !id.is_empty()
                && stem.len() >= 4
                && id.len() >= 4
                && (stem.contains(&id) || id.contains(&stem));

            if !is_stem_match && !is_partial_match && id.is_empty() && title_clean.is_empty() {
                continue;
            }

            if let Ok(text) = std::fs::read_to_string(&path) {
                let mut in_desktop_entry = false;
                let mut icon_val = None;
                let mut wmclass_val = None;
                let mut name_val = None;

                for line in text.lines() {
                    let line = line.trim();
                    if line.starts_with('[') && line.ends_with(']') {
                        in_desktop_entry = line.eq_ignore_ascii_case("[Desktop Entry]");
                        continue;
                    }
                    if !in_desktop_entry {
                        continue;
                    }

                    if let Some(v) = line.strip_prefix("Icon=") {
                        let v = v.trim();
                        if !v.is_empty() {
                            icon_val = Some(v.to_string());
                        }
                    } else if let Some(v) = line.strip_prefix("StartupWMClass=") {
                        let v = v.trim().to_lowercase();
                        if !v.is_empty() {
                            wmclass_val = Some(v);
                        }
                    } else if let Some(v) = line.strip_prefix("Name=") {
                        let v = v.trim().to_lowercase();
                        if !v.is_empty() {
                            name_val = Some(v);
                        }
                    }
                }

                if let Some(icon) = icon_val {
                    let mut priority = 0;
                    if is_stem_match {
                        priority = 4;
                    } else if let Some(ref wc) = wmclass_val {
                        if !id.is_empty() && wc == &id {
                            priority = 3;
                        }
                    }
                    if priority == 0 {
                        if !title_clean.is_empty() {
                            if let Some(ref name) = name_val {
                                if name == &title_clean {
                                    priority = 2;
                                }
                            }
                        }
                    }
                    if priority == 0 && is_partial_match {
                        priority = 1;
                    }

                    if priority > best_priority {
                        best_priority = priority;
                        best_icon = Some(icon);
                        if best_priority == 4 {
                            return best_icon; // Max possible priority
                        }
                    }
                }
            }
        }
    }

    best_icon
}

fn decode_resized(bytes: &[u8], w: u32, h: u32) -> Option<ColorImage> {
    use image::GenericImageView;
    let image = image::load_from_memory(bytes).ok()?;
    let (src_w, src_h) = image.dimensions();
    if src_w == 0 || src_h == 0 || w == 0 || h == 0 {
        return None;
    }

    // Premultiply alpha on the un-resized source image to avoid white/light halos
    let mut rgba_src = image.to_rgba8();
    for pixel in rgba_src.pixels_mut() {
        let a = pixel[3] as u32;
        if a == 0 {
            pixel[0] = 0;
            pixel[1] = 0;
            pixel[2] = 0;
        } else if a < 255 {
            pixel[0] = ((pixel[0] as u32 * a + 127) / 255) as u8;
            pixel[1] = ((pixel[1] as u32 * a + 127) / 255) as u8;
            pixel[2] = ((pixel[2] as u32 * a + 127) / 255) as u8;
        }
    }
    let dyn_src = image::DynamicImage::ImageRgba8(rgba_src);

    // Preserve aspect ratio: fit inside w x h, then center on transparent target w x h canvas
    let resized = dyn_src.resize(w, h, image::imageops::FilterType::Lanczos3);
    let mut final_img = image::RgbaImage::new(w, h);
    let rw = resized.width();
    let rh = resized.height();
    let off_x = (w.saturating_sub(rw)) / 2;
    let off_y = (h.saturating_sub(rh)) / 2;
    let resized_rgba = resized.to_rgba8();
    image::imageops::overlay(&mut final_img, &resized_rgba, off_x.into(), off_y.into());

    let pixels = final_img.as_raw();

    let total_pixels = (w * h) as usize;
    if total_pixels > 0 {
        let mut opaque_count = 0usize;
        let mut alpha_visible = 0usize;
        let mut near_white_count = 0usize;
        let mut i = 0;
        while i < pixels.len() {
            let r = pixels[i];
            let g = pixels[i + 1];
            let b = pixels[i + 2];
            let a = pixels[i + 3];
            if a > 16 {
                alpha_visible += 1;
                opaque_count += 1;
                if r > 245 && g > 245 && b > 245 {
                    near_white_count += 1;
                }
            }
            i += 4;
        }
        if opaque_count == 0 || (alpha_visible as f32 / total_pixels as f32) < 0.02 {
            return None;
        }
        // Near-white opaque icons are kept: a white glyph is correct on the
        // dark glass taskbar (previously rejected, showing a black tile).
        let _ = near_white_count;
    }

    Some(ColorImage::from_rgba_premultiplied(
        [w as usize, h as usize],
        pixels,
    ))
}

/// Cached, pre-sized icon and wallpaper textures.
pub struct IconSet {
    cache: HashMap<(String, u32), TextureHandle>,
    desktop_names: HashMap<String, Vec<String>>,
    wallpaper: Option<(String, u32, u32, TextureHandle)>,
}

impl Default for IconSet {
    fn default() -> Self {
        Self::new()
    }
}

impl IconSet {
    pub fn new() -> Self {
        Self {
            cache: HashMap::new(),
            desktop_names: HashMap::new(),
            wallpaper: None,
        }
    }

    fn make_texture(
        &mut self,
        ctx: &egui::Context,
        key: String,
        px: u32,
        bytes: &[u8],
    ) -> Option<TextureHandle> {
        let cache_key = (key, px);
        if let Some(tex) = self.cache.get(&cache_key) {
            return Some(tex.clone());
        }
        let image = decode_resized(bytes, px, px)?;
        let tex = ctx.load_texture(
            format!("icon-{}-{px}", cache_key.0),
            image,
            TextureOptions::LINEAR,
        );
        self.cache.insert(cache_key, tex.clone());
        Some(tex)
    }

    /// Texture for a shell app: the original system icon when one exists,
    /// otherwise the bundled artwork. `Installer` and `Generic` are drawn as
    /// vector glyphs by the caller and return None.
    pub fn texture(&mut self, ctx: &egui::Context, kind: IconKind, size_px: u32) -> Option<TextureHandle> {
        if kind.names().is_empty() && kind.bundled().is_none() {
            return None;
        }
        let px = size_px.clamp(16, 512);
        let key = kind.slug().to_string();
        if let Some(tex) = self.cache.get(&(key.clone(), px)) {
            return Some(tex.clone());
        }
        let mut candidates = Vec::new();
        if !kind.prefers_bundled() {
            for name in kind.names() {
                if let Some(found) = find_icon_file(name) {
                    candidates.push(found);
                }
            }
        }
        if let Some(bundled) = kind.bundled() {
            candidates.push(bundled.to_vec());
        }
        for bytes in candidates {
            if let Some(tex) = self.make_texture(ctx, key.clone(), px, &bytes) {
                return Some(tex);
            }
        }
        None
    }

    /// Texture for an icon name or path from a `.desktop` entry (`Icon=`).
    /// Returns None when the file or theme icon does not exist.
    pub fn texture_for_name(
        &mut self,
        ctx: &egui::Context,
        name: &str,
        size_px: u32,
    ) -> Option<TextureHandle> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let px = size_px.clamp(16, 512);
        let key = format!("name:{name}");
        if self.cache.contains_key(&(key.clone(), px)) {
            return self.make_texture(ctx, key, px, &[]);
        }
        let bytes = if name.starts_with('/') {
            std::fs::read(name).ok().filter(|b| !b.is_empty())
        } else {
            let base = name
                .strip_suffix(".png")
                .or_else(|| name.strip_suffix(".svg"))
                .or_else(|| name.strip_suffix(".xpm"))
                .unwrap_or(name);
            find_icon_file(name).or_else(|| find_icon_file(base))
        }?;
        let bytes = rasterize_svg_if_needed(&bytes, px)?;
        self.make_texture(ctx, key, px, &bytes)
    }

    /// Texture for any open window: matches shell apps first, then resolves
    /// the `.desktop` icon of the window's app id. Returns None when no icon is
    /// found (the caller draws a generic window glyph).
    pub fn texture_for_window(
        &mut self,
        ctx: &egui::Context,
        app_id: &str,
        title: &str,
        size_px: u32,
    ) -> Option<TextureHandle> {
        let app = app_id.to_lowercase();
        let title = title.to_lowercase();
        let known = [
            (IconKind::Files, app.contains("file") || app.contains("slint") || title.contains("file manager")),
            (IconKind::Notepad, app.contains("notepad") || title.contains("notepad")),
            (IconKind::Brave, app.contains("brave") || app.contains("chrom") || title.contains("brave")),
            (IconKind::Terminal, app.contains("terminal") || app.contains("foot") || title.contains("terminal")),
            (IconKind::Software, app.contains("gnome-software") || title.contains("software")),
            (IconKind::Settings, app.contains("settings")),
            (IconKind::Monitor, app.contains("task-manager") || title.contains("task manager")),
            (IconKind::Screenshot, app.contains("screenshot") || title.contains("screenshot")),
            (IconKind::Clipboard, app.contains("clipboard") || title.contains("clipboard")),
            (IconKind::Passwords, app.contains("password") || title.contains("password")),
            (IconKind::Trash, app.contains("trash") || app.contains("recycle") || title.contains("trash") || title.contains("recycle")),
            (IconKind::ThisPc, app.contains("thispc") || app.contains("this-pc") || title.contains("this pc") || title.contains("computer")),
        ];
        for (kind, hit) in known {
            if hit {
                return self.texture(ctx, kind, size_px);
            }
        }
        let px = size_px.clamp(16, 512);
        let key = format!("win:{app}");
        if self.cache.contains_key(&(key.clone(), px)) {
            return self.make_texture(ctx, key, px, &[]);
        }
        let lookup_key = key.clone();
        let names = self.desktop_names.get(&lookup_key).cloned().unwrap_or_else(|| {
            let mut names = Vec::new();
            if !app.is_empty() {
                if let Some(icon) = desktop_icon_name(&app, &title) {
                    names.push(icon);
                }
                names.push(app.clone());
            }
            names
        });
        self.desktop_names.insert(lookup_key, names.clone());
        let mut bytes = None;
        for name in &names {
            let found = if name.starts_with('/') {
                std::fs::read(name).ok().filter(|b| !b.is_empty())
            } else {
                find_icon_file(name)
            };
            if let Some(found) = found {
                bytes = Some(found);
                break;
            }
        }
        let bytes = rasterize_svg_if_needed(&bytes?, px)?;
        self.make_texture(ctx, key, px, &bytes)
    }

    /// Drop cached icon textures and desktop-name lookups (app set changed).
    pub fn invalidate(&mut self) {
        self.cache.clear();
        self.desktop_names.clear();
    }

    /// Load a wallpaper image honouring the fit mode. Returns the texture
    /// plus its pixel size (paint-rect math for fit/center/tile). The last
    /// wallpaper texture is cached; mtime+len in the key means overwriting
    /// the same path reloads instead of serving the stale texture.
    pub fn wallpaper(
        &mut self,
        ctx: &egui::Context,
        path: &str,
        w_px: u32,
        h_px: u32,
        fit: &str,
    ) -> Option<(TextureHandle, u32, u32)> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let w = w_px.clamp(1, 4096);
        let h = h_px.clamp(1, 4096);
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let key = format!("{path}:{}:{mtime}:{fit}:{w}x{h}", meta.len());
        if let Some((cached, tw, th, tex)) = &self.wallpaper {
            if *cached == key {
                return Some((tex.clone(), *tw, *th));
            }
        }
        let bytes = std::fs::read(path).ok()?;
        let image = image::load_from_memory(&bytes).ok()?;
        use image::GenericImageView;
        // Triangle, not Lanczos3: invisible difference at wallpaper scale,
        // several times faster on the UI thread.
        let scaled = match fit {
            "stretch" => image.resize_exact(w, h, image::imageops::FilterType::Triangle),
            "fit" => image.resize(w, h, image::imageops::FilterType::Triangle),
            "center" | "tile" => image.thumbnail(w.max(1024), h.max(1024)),
            _ => image.resize_to_fill(w, h, image::imageops::FilterType::Triangle),
        };
        let (tw, th) = (scaled.width(), scaled.height());
        let rgba = scaled.to_rgba8();
        let color =
            ColorImage::from_rgba_unmultiplied([tw as usize, th as usize], rgba.as_raw());
        let tex = ctx.load_texture(format!("wallpaper-{tw}x{th}"), color, TextureOptions::LINEAR);
        self.wallpaper = Some((key, tw, th, tex.clone()));
        Some((tex, tw, th))
    }
}


/// Rasterize SVG icon bytes to PNG via rsvg-convert (librsvg2-bin), cached
/// by content hash under ~/.cache/infinity/icons. Non-SVG bytes pass
/// through unchanged.
fn rasterize_svg_if_needed(bytes: &[u8], px: u32) -> Option<Vec<u8>> {
    let is_svg = !bytes.starts_with(&[0x89, b'P', b'N', b'G'])
        && bytes.iter().take(512).any(|b| *b == b'<');
    if !is_svg {
        return Some(bytes.to_vec());
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let dir = format!("{}/.cache/infinity/icons", crate::system::home_dir());
    std::fs::create_dir_all(&dir).ok()?;
    let png = format!("{dir}/{hash:016x}-{px}.png");
    if let Ok(b) = std::fs::read(&png) {
        if !b.is_empty() {
            return Some(b);
        }
    }
    let svg = format!("{dir}/{hash:016x}.svg");
    std::fs::write(&svg, bytes).ok()?;
    let ok = std::process::Command::new("rsvg-convert")
        .args(["-w", &px.to_string(), "-h", &px.to_string(), "-o", &png, &svg])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        std::fs::read(&png).ok()
    } else {
        None
    }
}

/// File name of a built-in wallpaper preset on the installed system.
pub fn wallpaper_file(id: &str) -> Option<String> {
    let path = format!("/usr/share/backgrounds/infinity/{id}.png");
    if Path::new(&path).is_file() {
        Some(path)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decode_resized_halo_and_aspect() {
        // Create a test 64x64 image with a dark circle on a solid white outer frame with transparent/white RGB
        let mut img = image::RgbaImage::new(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                let dx = x as f32 - 32.0;
                let dy = y as f32 - 32.0;
                if dx*dx + dy*dy < 20.0*20.0 {
                    // Inner dark circle
                    img.put_pixel(x, y, image::Rgba([18, 21, 26, 255]));
                } else {
                    // Outer frame with alpha 0 but white RGB (simulating the bug in infinity-terminal.png)
                    img.put_pixel(x, y, image::Rgba([254, 255, 254, 0]));
                }
            }
        }
        let mut buf = Vec::new();
        let dyn_img = image::DynamicImage::ImageRgba8(img);
        dyn_img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png).unwrap();

        // Decode and resize to 32x32
        let color_img = decode_resized(&buf, 32, 32).expect("should decode successfully");
        assert_eq!(color_img.size, [32, 32]);

        // Check edge/transparent pixels: premultiplying should eliminate white RGB bleed,
        // so low-alpha RGB stays near 0, not pure white (254,255,254).
        for p in &color_img.pixels {
            if p.a() < 10 {
                assert!(p.r() < 10 && p.g() < 10 && p.b() < 10, "found white halo RGB bleed: {:?}", p);
            }
        }
    }
}
